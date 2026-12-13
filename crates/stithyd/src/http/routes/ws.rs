use std::collections::HashSet;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::response::Response;
use serde::Deserialize;
use stithy_core::{
    Event, ProjectId, SessionId, TaskId, TaskTerminalId, TerminalAttachment, TerminalHost, User, now_unix,
};
use tokio::sync::{broadcast, mpsc};

use crate::http::session::CurrentUser;
use crate::http::{ApiError, AppState};

/// Live updates for every project the user can see.
pub(super) async fn events(State(state): State<AppState>, current: CurrentUser, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| stream_events(state, current.user, current.session.token_hash, socket))
}

/// How often open sockets check that their login is still valid, so logging
/// out elsewhere or disabling a user ends them too.
const LIVENESS_INTERVAL: Duration = Duration::from_secs(20);

async fn session_live(state: &AppState, token_hash: &str) -> bool {
    // A database hiccup should not drop every socket.
    state
        .store()
        .auth_sessions()
        .is_live(token_hash, now_unix())
        .await
        .unwrap_or(true)
}

async fn stream_events(state: AppState, mut user: User, token_hash: String, mut socket: WebSocket) {
    let mut rx = state.bus().subscribe();
    let mut visible: HashSet<ProjectId> = state.projects().visible_ids(&user).await.unwrap_or_default();
    let mut liveness = tokio::time::interval(LIVENESS_INTERVAL);
    // Whether this page is in front of its user (it says so), for emails.
    let mut page = state.notify().presence().page(user.id);
    loop {
        tokio::select! {
            _ = liveness.tick() => {
                if !session_live(&state, &token_hash).await {
                    let _ = socket.send(Message::Close(None)).await;
                    return;
                }
            }
            event = rx.recv() => {
                let event = match event {
                    Ok(event) => event,
                    // The client fell behind; tell it to refetch everything.
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        if socket.send(Message::Text(r#"{"type":"resync"}"#.into())).await.is_err() {
                            return;
                        }
                        continue;
                    }
                    Err(broadcast::error::RecvError::Closed) => return,
                };
                if matches!(event, Event::ProjectsChanged) {
                    // Memberships or the user's admin flag may have changed.
                    if let Ok(Some(fresh)) = state.store().users().get(user.id).await {
                        user = fresh;
                    }
                    visible = state.projects().visible_ids(&user).await.unwrap_or_default();
                }
                if event.project_id().is_some_and(|p| !visible.contains(&p)) {
                    continue;
                }
                if let Event::InboxChanged { user_id } = &event
                    && *user_id != user.id
                {
                    continue;
                }
                let Ok(json) = serde_json::to_string(&event) else { continue };
                if socket.send(Message::Text(json.into())).await.is_err() {
                    return;
                }
            }
            msg = socket.recv() => match msg {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return,
                Some(Ok(Message::Text(text))) => {
                    if let Ok(PageMessage::Visible { value }) = serde_json::from_str(&text) {
                        page.set_visible(value);
                    }
                }
                Some(Ok(_)) => {}
            }
        }
    }
}

/// What a page tells the server over the event socket.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum PageMessage {
    Visible { value: bool },
}

#[derive(Deserialize)]
pub(super) struct TerminalQuery {
    #[serde(default = "default_cols")]
    cols: u16,
    #[serde(default = "default_rows")]
    rows: u16,
}

fn default_cols() -> u16 {
    120
}
fn default_rows() -> u16 {
    32
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ControlMessage {
    Resize {
        cols: u16,
        rows: u16,
    },
    Input {
        data: String,
    },
    /// Touch scrolling: `lines` up (positive) or down at a cell (1-based).
    /// `start` marks a swipe's first message.
    Scroll {
        lines: i32,
        col: u16,
        row: u16,
        #[serde(default)]
        start: bool,
    },
}

/// Turns touch scrolling into wheel events for the multiplexer: one Shift+wheel
/// per line where that scrolls a single line, else a plain wheel event per
/// few lines (what full-screen agents scroll per event).
struct TouchScroll {
    by_line: Option<(bool, tokio::time::Instant)>,
    /// Lines not yet sent as a plain wheel event.
    carry: i32,
}

/// Lines a plain wheel event stands for.
const LINES_PER_WHEEL: i32 = 3;

impl TouchScroll {
    async fn input(
        &mut self,
        host: &dyn TerminalHost,
        terminal: &str,
        lines: i32,
        col: u16,
        row: u16,
        start: bool,
    ) -> Vec<u8> {
        // What runs in the terminal changes rarely: ask when a swipe starts,
        // and during a long one at most once a second.
        let by_line = match self.by_line {
            Some((by_line, at)) if !start && at.elapsed() < Duration::from_secs(1) => by_line,
            _ => {
                let by_line = host.scrolls_by_line(terminal).await;
                self.by_line = Some((by_line, tokio::time::Instant::now()));
                by_line
            }
        };
        let (events, button) = if by_line {
            self.carry = 0;
            (lines, 68)
        } else {
            self.carry += lines;
            let events = self.carry / LINES_PER_WHEEL;
            self.carry -= events * LINES_PER_WHEEL;
            (events, 64)
        };
        // Up is button 64 (68 with Shift), down the next one.
        let button = if events > 0 { button } else { button + 1 };
        let wheel = format!("\x1b[<{button};{col};{row}M");
        wheel.repeat(events.unsigned_abs().min(50) as usize).into_bytes()
    }
}

/// Attaches a web terminal (xterm.js) to an agent's terminal.
/// Binary frames carry terminal bytes both ways; text frames carry control messages.
pub(super) async fn terminal(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<SessionId>,
    Query(q): Query<TerminalQuery>,
    // Taken as a Result so access is checked first: outsiders get a 404 either way.
    ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Result<Response, ApiError> {
    let session = state.sessions().get(id).await?;
    state.projects().get_owned(&current.user, session.project_id).await?;
    state.sessions().may_type(&current.user, &session)?;
    let ws = ws.map_err(|e| ApiError::BadRequest(e.body_text()))?;
    if !session.state.is_running() || !state.sessions().terminal_exists(&session).await? {
        return Err(ApiError::Conflict("session is not running".into()));
    }
    let runner = state.sessions().runner(&session);
    // Attaching may wait for a helper process (another account's runner).
    let attachment = tokio::task::block_in_place(|| {
        runner
            .host()
            .attach(&session.terminal, q.cols.clamp(10, 500), q.rows.clamp(5, 300))
    })?;
    let token_hash = current.session.token_hash;
    let host = runner.host().clone();
    Ok(ws.on_upgrade(move |socket| bridge(state, token_hash, attachment, socket, host, session.terminal)))
}

/// Attaches a web terminal to one of a task's terminals, as [`terminal`].
pub(super) async fn task_terminal(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((task, terminal)): Path<(TaskId, TaskTerminalId)>,
    Query(q): Query<TerminalQuery>,
    ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Result<Response, ApiError> {
    let (task, _) = super::tasks::owned_task(&state, &current, task).await?;
    let ws = ws.map_err(|e| ApiError::BadRequest(e.body_text()))?;
    let (attachment, host, name) = state
        .terminals()
        .attach(
            &current.user,
            &task,
            terminal,
            q.cols.clamp(10, 500),
            q.rows.clamp(5, 300),
        )
        .await?;
    let token_hash = current.session.token_hash;
    Ok(ws.on_upgrade(move |socket| bridge(state, token_hash, attachment, socket, host, name)))
}

async fn bridge(
    state: AppState,
    token_hash: String,
    mut attachment: Box<dyn TerminalAttachment>,
    mut socket: WebSocket,
    host: Arc<dyn TerminalHost>,
    terminal: String,
) {
    let (reader, writer) = match (attachment.take_reader(), attachment.take_writer()) {
        (Ok(r), Ok(w)) => (r, w),
        _ => return,
    };
    let (out_tx, mut out_rx) = mpsc::channel::<Vec<u8>>(64);
    std::thread::spawn(move || pump_output(reader, out_tx));
    let (in_tx, in_rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || pump_input(writer, in_rx));
    let attachment = Arc::new(Mutex::new(attachment));
    let mut liveness = tokio::time::interval(LIVENESS_INTERVAL);
    let mut touch = TouchScroll {
        by_line: None,
        carry: 0,
    };

    loop {
        tokio::select! {
            _ = liveness.tick() => {
                if !session_live(&state, &token_hash).await {
                    let _ = socket.send(Message::Close(None)).await;
                    break;
                }
            }
            out = out_rx.recv() => match out {
                Some(bytes) => {
                    if socket.send(Message::Binary(bytes.into())).await.is_err() {
                        break;
                    }
                }
                None => {
                    // tmux let go of us: usually the session ended.
                    let frame = if host.exists(&terminal).await.unwrap_or(false) {
                        CloseFrame { code: 1000, reason: "detached".into() }
                    } else {
                        CloseFrame { code: 4000, reason: "session ended".into() }
                    };
                    let _ = socket.send(Message::Close(Some(frame))).await;
                    break;
                }
            },
            msg = socket.recv() => match msg {
                Some(Ok(Message::Binary(bytes))) => {
                    if in_tx.send(bytes.to_vec()).is_err() {
                        break;
                    }
                }
                Some(Ok(Message::Text(text))) => match serde_json::from_str::<ControlMessage>(&text) {
                    Ok(ControlMessage::Resize { cols, rows }) => {
                        let _ = attachment.lock().unwrap().resize(cols.clamp(10, 500), rows.clamp(5, 300));
                    }
                    Ok(ControlMessage::Input { data }) => {
                        if in_tx.send(data.into_bytes()).is_err() {
                            break;
                        }
                    }
                    Ok(ControlMessage::Scroll { lines, col, row, start }) => {
                        let bytes = touch.input(host.as_ref(), &terminal, lines.clamp(-200, 200), col.max(1), row.max(1), start).await;
                        if !bytes.is_empty() && in_tx.send(bytes).is_err() {
                            break;
                        }
                    }
                    Err(_) => {}
                },
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(_)) => {}
            }
        }
    }
    attachment.lock().unwrap().close();
}

fn pump_output(mut reader: Box<dyn Read + Send>, tx: mpsc::Sender<Vec<u8>>) {
    let mut buf = [0u8; 16 * 1024];
    loop {
        match reader.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                if tx.blocking_send(buf[..n].to_vec()).is_err() {
                    return;
                }
            }
        }
    }
}

fn pump_input(mut writer: Box<dyn Write + Send>, rx: std::sync::mpsc::Receiver<Vec<u8>>) {
    for data in rx {
        if writer.write_all(&data).and_then(|()| writer.flush()).is_err() {
            return;
        }
    }
}
