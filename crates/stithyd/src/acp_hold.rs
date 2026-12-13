//! `stithyd acp-hold`: keeps an ACP agent alive across daemon
//! restarts. It starts the agent, owns its stdio and lets one client at a
//! time (the daemon, or a runner relaying for it) talk to the agent over a
//! Unix socket. Messages pass through, one JSON-RPC message per line, with
//! these changes so a client that connects later picks up where the last one
//! left off:
//!
//! - the client's requests get ids of the holder's own towards the agent, so
//!   a new client's ids can't collide with an old one's; an answer to a
//!   request whose client is gone goes to the next client as
//!   [`acp::ORPHAN`];
//! - while no client is connected the agent's messages wait in a bounded
//!   buffer; when it overflows the oldest notifications go (never the
//!   agent's requests), and the next client is told how many
//!   ([`acp::DROPPED`]);
//! - a newly connected client is sent the agent's requests nobody answered
//!   yet (a permission request the previous client never answered);
//! - the agent is initialized once: a later client's `initialize` is answered
//!   with the agent's first answer.
//!
//! It ends when the agent does, with the agent's exit status.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use stithy_core::acp::{self, Message};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::unix::OwnedWriteHalf;
use tokio::net::{UnixListener, UnixStream};
use tokio::process::{ChildStdin, Command};

/// What waits for a client by default: 16 MiB of the agent's messages.
pub const DEFAULT_BUFFER: usize = 16 << 20;

/// The command line: `--socket PATH [--buffer BYTES] -- PROGRAM ARGS…`.
#[derive(Debug, PartialEq, Eq)]
pub struct Args {
    pub socket: PathBuf,
    pub buffer: usize,
    pub argv: Vec<String>,
}

impl Args {
    pub fn parse(args: &[String]) -> Result<Self, String> {
        let mut socket = None;
        let mut buffer = DEFAULT_BUFFER;
        let mut it = args.iter();
        while let Some(arg) = it.next() {
            match arg.as_str() {
                "--socket" => socket = it.next().map(PathBuf::from),
                "--buffer" => {
                    buffer = it
                        .next()
                        .and_then(|b| b.parse().ok())
                        .ok_or("--buffer takes a number of bytes")?;
                }
                "--" => break,
                other => return Err(format!("unknown argument {other:?}")),
            }
        }
        let argv: Vec<String> = it.cloned().collect();
        if argv.is_empty() {
            return Err("the agent's command line goes after --".into());
        }
        Ok(Self {
            socket: socket.ok_or("--socket is missing")?,
            buffer,
            argv,
        })
    }
}

/// The holder's command line for an agent's.
pub fn command_line(stithy_exe: &str, socket: &Path, agent: &[String]) -> Vec<String> {
    let mut argv = vec![
        stithy_exe.to_owned(),
        "acp-hold".to_owned(),
        "--socket".to_owned(),
        socket.to_string_lossy().into_owned(),
        "--".to_owned(),
    ];
    argv.extend(agent.iter().cloned());
    argv
}

pub async fn run(args: Vec<String>) -> i32 {
    let args = match Args::parse(&args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("stithyd acp-hold: {e}");
            return 2;
        }
    };
    match hold(args).await {
        Ok(code) => code,
        Err(e) => {
            eprintln!("stithyd acp-hold: {e:#}");
            1
        }
    }
}

async fn hold(args: Args) -> anyhow::Result<i32> {
    use std::os::unix::fs::PermissionsExt;

    if let Some(dir) = args.socket.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let _ = std::fs::remove_file(&args.socket);
    let listener = UnixListener::bind(&args.socket)?;
    std::fs::set_permissions(&args.socket, std::fs::Permissions::from_mode(0o600))?;
    let _socket = RemoveOnDrop(args.socket.clone());

    let mut child = Command::new(&args.argv[0])
        .args(&args.argv[1..])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| anyhow::anyhow!("starting {}: {e}", args.argv[0]))?;
    let stdin = child.stdin.take().expect("piped");
    let mut agent_out = BufReader::new(child.stdout.take().expect("piped")).lines();

    let mut state = Hold::new(stdin, args.buffer);
    let mut client_in: Option<tokio::io::Lines<BufReader<tokio::net::unix::OwnedReadHalf>>> = None;
    loop {
        tokio::select! {
            line = agent_out.next_line() => match line? {
                Some(line) => state.agent_said(&line).await,
                None => break,
            },
            accepted = listener.accept() => {
                let (stream, _) = accepted?;
                client_in = Some(state.connect(stream).await);
            }
            line = next_line(&mut client_in) => match line {
                Some(line) => state.client_said(&line).await?,
                None => {
                    client_in = None;
                    state.client = None;
                }
            },
        }
    }
    // The agent closed its output: it is done, even if it lingers.
    let status = match tokio::time::timeout(std::time::Duration::from_secs(5), child.wait()).await {
        Ok(status) => status?,
        Err(_) => {
            let _ = child.kill().await;
            child.wait().await?
        }
    };
    Ok(status.code().unwrap_or(1))
}

async fn next_line(lines: &mut Option<tokio::io::Lines<BufReader<tokio::net::unix::OwnedReadHalf>>>) -> Option<String> {
    match lines {
        Some(lines) => lines.next_line().await.ok().flatten(),
        None => std::future::pending().await,
    }
}

struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        // Its folder too, once empty (the session's own).
        if let Some(dir) = self.0.parent() {
            let _ = std::fs::remove_dir(dir);
        }
    }
}

/// A client's request on its way to the agent.
struct Sent {
    /// Which connection sent it.
    generation: u64,
    id: Value,
    method: String,
}

/// An agent's request nobody answered yet.
struct Asked {
    id: Value,
    line: String,
    /// Still in the buffer: the next client gets it from there.
    buffered: bool,
}

struct Hold {
    agent: ChildStdin,
    client: Option<OwnedWriteHalf>,
    generation: u64,
    next_id: u64,
    sent: HashMap<u64, Sent>,
    asked: Vec<Asked>,
    initialized: Option<Value>,
    buffer: VecDeque<String>,
    buffered: usize,
    limit: usize,
    dropped: u64,
}

impl Hold {
    fn new(agent: ChildStdin, limit: usize) -> Self {
        Self {
            agent,
            client: None,
            generation: 0,
            next_id: 1,
            sent: HashMap::new(),
            asked: Vec::new(),
            initialized: None,
            buffer: VecDeque::new(),
            buffered: 0,
            limit,
            dropped: 0,
        }
    }

    /// A new client takes over from the one before: it gets what waited.
    async fn connect(&mut self, stream: UnixStream) -> tokio::io::Lines<BufReader<tokio::net::unix::OwnedReadHalf>> {
        let (read, write) = stream.into_split();
        self.generation += 1;
        self.client = Some(write);
        if self.dropped > 0 {
            let note = Message::Notification {
                method: acp::DROPPED.into(),
                params: json!({"count": self.dropped}),
            };
            self.dropped = 0;
            self.send(note.to_line()).await;
        }
        let again: Vec<String> = self
            .asked
            .iter()
            .filter(|a| !a.buffered)
            .map(|a| a.line.clone())
            .collect();
        for line in again {
            self.send(line).await;
        }
        while let Some(line) = self.buffer.pop_front() {
            self.buffered -= line.len();
            self.unbuffer(&line);
            if !self.send(line).await {
                break;
            }
        }
        BufReader::new(read).lines()
    }

    fn unbuffer(&mut self, line: &str) {
        if let Some(Message::Request { id, .. }) = Message::parse(line)
            && let Some(asked) = self.asked.iter_mut().find(|a| a.id == id)
        {
            asked.buffered = false;
        }
    }

    async fn agent_said(&mut self, line: &str) {
        let Some(message) = Message::parse(line) else {
            // Not ours to read: the agent's own output.
            if !line.trim().is_empty() {
                eprintln!("{line}");
            }
            return;
        };
        match message {
            Message::Response { id, result } => {
                let Some(sent) = id.as_u64().and_then(|n| self.sent.remove(&n)) else {
                    return;
                };
                if sent.method == acp::method::INITIALIZE
                    && let Ok(answer) = &result
                {
                    self.initialized = Some(answer.clone());
                }
                let out = if sent.generation == self.generation && self.client.is_some() {
                    Message::Response { id: sent.id, result }
                } else {
                    let (result, error) = match result {
                        Ok(v) => (Some(v), None),
                        Err(e) => (None, Some(e)),
                    };
                    Message::Notification {
                        method: acp::ORPHAN.into(),
                        params: serde_json::to_value(acp::Orphan {
                            method: sent.method,
                            result,
                            error,
                        })
                        .unwrap_or_default(),
                    }
                };
                self.deliver(out.to_line()).await;
            }
            Message::Request { id, .. } => {
                let buffered = self.client.is_none();
                self.asked.push(Asked {
                    id,
                    line: line.to_owned(),
                    buffered,
                });
                self.deliver(line.to_owned()).await;
            }
            Message::Notification { .. } => self.deliver(line.to_owned()).await,
        }
    }

    async fn client_said(&mut self, line: &str) -> anyhow::Result<()> {
        let Some(message) = Message::parse(line) else {
            return Ok(());
        };
        match message {
            Message::Request { id, method, params } => {
                if method == acp::method::INITIALIZE
                    && let Some(answer) = self.initialized.clone()
                {
                    let reply = Message::Response { id, result: Ok(answer) };
                    self.send(reply.to_line()).await;
                    return Ok(());
                }
                let own = self.next_id;
                self.next_id += 1;
                self.sent.insert(
                    own,
                    Sent {
                        generation: self.generation,
                        id,
                        method: method.clone(),
                    },
                );
                let out = Message::Request {
                    id: own.into(),
                    method,
                    params,
                };
                self.tell_agent(&out.to_line()).await?;
            }
            Message::Response { ref id, .. } => {
                self.asked.retain(|a| a.id != *id);
                self.tell_agent(line).await?;
            }
            Message::Notification { .. } => self.tell_agent(line).await?,
        }
        Ok(())
    }

    async fn tell_agent(&mut self, line: &str) -> anyhow::Result<()> {
        self.agent.write_all(line.as_bytes()).await?;
        self.agent.write_all(b"\n").await?;
        self.agent.flush().await?;
        Ok(())
    }

    /// To the client, or into the buffer while there is none.
    async fn deliver(&mut self, line: String) {
        if self.client.is_some() {
            self.send(line).await;
        } else {
            self.keep(line);
        }
    }

    /// Writes to the client; when that fails the client is gone and the
    /// line is kept for the next one. Whether it was written.
    async fn send(&mut self, line: String) -> bool {
        let Some(client) = &mut self.client else {
            self.keep(line);
            return false;
        };
        let written = async {
            client.write_all(line.as_bytes()).await?;
            client.write_all(b"\n").await?;
            client.flush().await
        }
        .await;
        if written.is_err() {
            self.client = None;
            self.keep(line);
            return false;
        }
        true
    }

    fn keep(&mut self, line: String) {
        if let Some(Message::Request { id, .. }) = Message::parse(&line)
            && let Some(asked) = self.asked.iter_mut().find(|a| a.id == id)
        {
            asked.buffered = true;
        }
        self.buffered += line.len();
        self.buffer.push_back(line);
        while self.buffered > self.limit {
            // The oldest notification goes; the agent's requests stay.
            let Some(at) = self
                .buffer
                .iter()
                .position(|l| !matches!(Message::parse(l), Some(Message::Request { .. })))
            else {
                break;
            };
            if let Some(gone) = self.buffer.remove(at) {
                self.buffered -= gone.len();
                self.dropped += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncBufReadExt;

    #[test]
    fn the_command_line_is_read() {
        let args: Vec<String> = ["--socket", "/run/s.sock", "--buffer", "10", "--", "copilot", "--acp"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(
            Args::parse(&args).unwrap(),
            Args {
                socket: "/run/s.sock".into(),
                buffer: 10,
                argv: vec!["copilot".into(), "--acp".into()],
            }
        );
        assert!(Args::parse(&["--socket".into(), "/s".into()]).is_err());
        let line = command_line("/bin/stithyd", Path::new("/s"), &["a".into()]);
        assert_eq!(Args::parse(&line[2..]).unwrap().argv, vec!["a".to_string()]);
    }

    /// An agent that answers every request with its id and method, and asks
    /// the client something when told `ask`.
    const ECHO: &str = r#"
while IFS= read -r line; do
  case "$line" in
    *'"method":"ask"'*) printf '%s\n' '{"jsonrpc":"2.0","id":"q1","method":"session/request_permission","params":{}}' ;;
    *'"method":"session/prompt"'*)
      sleep 0.3
      id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id" ;;
    *'"id":'*'"method"'*)
      id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
      m=$(printf '%s' "$line" | sed 's/.*"method":"\([^"]*\)".*/\1/')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"method":"%s","n":%s}}\n' "$id" "$m" "$id" ;;
    *) printf '%s\n' "$line" >&2 ;;
  esac
done
"#;

    struct Client {
        lines: tokio::io::Lines<BufReader<tokio::net::unix::OwnedReadHalf>>,
        write: OwnedWriteHalf,
    }

    impl Client {
        async fn connect(socket: &Path) -> Self {
            for _ in 0..100 {
                if let Ok(s) = UnixStream::connect(socket).await {
                    let (r, w) = s.into_split();
                    return Self {
                        lines: BufReader::new(r).lines(),
                        write: w,
                    };
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            panic!("the holder never listened");
        }

        async fn send(&mut self, v: Value) {
            self.write.write_all(format!("{v}\n").as_bytes()).await.unwrap();
        }

        async fn recv(&mut self) -> Value {
            let line = tokio::time::timeout(std::time::Duration::from_secs(5), self.lines.next_line())
                .await
                .expect("in time")
                .unwrap()
                .expect("a line");
            serde_json::from_str(&line).unwrap()
        }
    }

    #[tokio::test]
    async fn a_later_client_picks_up_where_the_last_left_off() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("a.sock");
        let args = Args {
            socket: socket.clone(),
            buffer: DEFAULT_BUFFER,
            argv: vec!["sh".into(), "-c".into(), ECHO.into()],
        };
        let holder = tokio::spawn(hold(args));

        let mut first = Client::connect(&socket).await;
        first
            .send(json!({"jsonrpc":"2.0","id":7,"method":"initialize","params":{}}))
            .await;
        let answer = first.recv().await;
        assert_eq!(answer["id"], 7, "the client's own id comes back");
        assert_eq!(answer["result"]["method"], "initialize");
        // The agent asks; the first client goes before it answers.
        first.send(json!({"jsonrpc":"2.0","method":"ask","params":{}})).await;
        assert_eq!(first.recv().await["id"], "q1");
        drop(first);
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;

        let mut second = Client::connect(&socket).await;
        assert_eq!(second.recv().await["id"], "q1", "the unanswered request comes again");
        second
            .send(json!({"jsonrpc":"2.0","id":7,"method":"initialize","params":{}}))
            .await;
        let again = second.recv().await;
        assert_eq!(again["id"], 7);
        assert_eq!(
            again["result"]["n"], 1,
            "the agent's first answer, not a second initialize"
        );
        second
            .send(json!({"jsonrpc":"2.0","id":1,"method":"session/new","params":{}}))
            .await;
        let new = second.recv().await;
        assert_eq!(new["id"], 1);
        assert_eq!(new["result"]["n"], 2, "the agent saw the holder's id");
        second.send(json!({"jsonrpc":"2.0","id":"q1","result":{}})).await;

        // An answer for a client that went away comes as an orphan.
        second
            .send(json!({"jsonrpc":"2.0","id":2,"method":"session/prompt","params":{}}))
            .await;
        drop(second);
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let mut third = Client::connect(&socket).await;
        let orphan = third.recv().await;
        assert_eq!(orphan["method"], acp::ORPHAN);
        assert_eq!(orphan["params"]["method"], "session/prompt");
        drop(third);
        holder.abort();
    }

    #[tokio::test]
    async fn an_overflowing_buffer_keeps_the_agents_requests() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("b.sock");
        // Before anyone connects: a request, then more notifications than fit.
        let script = r#"
printf '%s\n' '{"jsonrpc":"2.0","id":"q1","method":"session/request_permission","params":{}}'
for i in 1 2 3 4 5 6 7 8; do printf '{"jsonrpc":"2.0","method":"session/update","params":{"n":%s}}\n' "$i"; done
exec sleep 600
"#;
        let args = Args {
            socket: socket.clone(),
            buffer: 300,
            argv: vec!["sh".into(), "-c".into(), script.into()],
        };
        let holder = tokio::spawn(hold(args));
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let mut client = Client::connect(&socket).await;
        let mut seen = Vec::new();
        while let Ok(Ok(Some(line))) =
            tokio::time::timeout(std::time::Duration::from_millis(300), client.lines.next_line()).await
        {
            seen.push(serde_json::from_str::<Value>(&line).unwrap());
        }
        assert_eq!(seen[0]["method"], acp::DROPPED, "{seen:?}");
        assert!(seen.iter().any(|m| m["id"] == "q1"), "the request stayed: {seen:?}");
        assert_eq!(seen.last().unwrap()["params"]["n"], 8, "the newest stayed: {seen:?}");
        assert!(seen.len() < 10, "the oldest notifications went: {seen:?}");
        holder.abort();
    }
}
