//! `stithyd acp-bridge`: puts a harness's chat translator in front
//! of an agent that speaks a protocol of its own, so the holder sees an agent
//! that speaks ACP. It starts the agent, reads ACP from its standard input
//! and the agent's lines from the agent's output, and passes each through the
//! translator (the harness plugin's component, run with wasmtime, reaching
//! nothing). It ends when the agent does, with the agent's exit status; a
//! translator that fails ends it too, and the agent with it.

use std::path::PathBuf;
use std::process::Stdio;

use stithy_plugin_host::bridge::{Bridge, Said};
use tokio::io::{AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::Command;

/// Beside a harness's component: its compiled code, by the component's hash.
pub const COMPILED: &str = "compiled";

struct Args {
    component: PathBuf,
    config: String,
    argv: Vec<String>,
}

impl Args {
    fn parse(args: &[String]) -> Result<Self, String> {
        let (mut component, mut config) = (None, String::new());
        let mut it = args.iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "--component" => component = it.next().map(PathBuf::from),
                "--config" => config = it.next().cloned().unwrap_or_default(),
                "--" => break,
                other => return Err(format!("unknown argument {other}")),
            }
        }
        let argv: Vec<String> = it.cloned().collect();
        if argv.is_empty() {
            return Err("no agent to start: --component PATH --config JSON -- AGENT ARGS…".into());
        }
        Ok(Self {
            component: component.ok_or("--component is missing")?,
            config,
            argv,
        })
    }
}

pub async fn run(args: Vec<String>) -> i32 {
    match bridge(args).await {
        Ok(code) => code,
        Err(e) => {
            eprintln!("stithyd acp-bridge: {e}");
            1
        }
    }
}

async fn bridge(args: Vec<String>) -> Result<i32, String> {
    relay(Args::parse(&args)?, tokio::io::stdin(), tokio::io::stdout()).await
}

/// Between the client (`client_in`, `client_out`) and the agent.
async fn relay(
    args: Args,
    client_in: impl tokio::io::AsyncRead + Unpin,
    mut to_client: impl AsyncWrite + Unpin,
) -> Result<i32, String> {
    let wasm = tokio::fs::read(&args.component)
        .await
        .map_err(|e| format!("reading {}: {e}", args.component.display()))?;
    // Compiled by the runner when it wrote the component (see `bridge::warm`).
    let cache = args.component.parent().map(|dir| dir.join(COMPILED));
    let mut translator = Bridge::open(&wasm, &args.config, cache.as_deref()).await?;
    let mut child = Command::new(&args.argv[0])
        .args(&args.argv[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("starting {}: {e}", args.argv[0]))?;
    // None once the client went: dropped, so the agent's input ends.
    let mut to_agent = child.stdin.take();
    let mut agent_lines = BufReader::new(child.stdout.take().expect("piped")).lines();
    let mut client_lines = BufReader::new(client_in).lines();
    let mut client_open = true;
    loop {
        tokio::select! {
            line = client_lines.next_line(), if client_open => match line {
                Ok(Some(line)) => {
                    let said = translator.client_said(&line).await?;
                    pass(said, &mut to_agent, &mut to_client).await?;
                }
                // The holder went: the agent's input ends, and so it does.
                _ => {
                    client_open = false;
                    to_agent = None;
                }
            },
            line = agent_lines.next_line() => match line {
                Ok(Some(line)) => {
                    let said = translator.agent_said(&line).await?;
                    pass(said, &mut to_agent, &mut to_client).await?;
                }
                _ => break,
            },
        }
    }
    let status = child.wait().await.map_err(|e| e.to_string())?;
    Ok(status.code().unwrap_or(1))
}

async fn pass(
    said: Said,
    agent: &mut Option<tokio::process::ChildStdin>,
    client: &mut (impl AsyncWrite + Unpin),
) -> Result<(), String> {
    if let Some(agent) = agent {
        write_lines(said.to_agent, agent).await?;
    }
    write_lines(said.to_client, client).await
}

async fn write_lines(lines: Vec<String>, out: &mut (impl AsyncWrite + Unpin)) -> Result<(), String> {
    if lines.is_empty() {
        return Ok(());
    }
    for line in lines {
        out.write_all(line.as_bytes()).await.map_err(|e| e.to_string())?;
        out.write_all(b"\n").await.map_err(|e| e.to_string())?;
    }
    out.flush().await.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_its_command_line() {
        let a = |s: &[&str]| Args::parse(&s.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
        let args = a(&[
            "--component",
            "/a/b.wasm",
            "--config",
            "{}",
            "--",
            "pi",
            "--mode",
            "rpc",
        ])
        .unwrap();
        assert_eq!(
            (args.component, args.config.as_str(), args.argv),
            (
                PathBuf::from("/a/b.wasm"),
                "{}",
                vec!["pi".to_owned(), "--mode".into(), "rpc".into()]
            )
        );
        assert!(a(&["--component", "x", "--"]).is_err());
        assert!(a(&["--config", "{}", "--", "pi"]).is_err());
    }

    #[tokio::test]
    async fn the_translator_stands_between_the_client_and_the_agent() {
        let dir = tempfile::tempdir().unwrap();
        let component = dir.path().join("chat-bridge.wasm");
        std::fs::write(
            &component,
            stithy_plugin_dist::fixture("fixture_harness").expect("plugins/fixtures/harness is built"),
        )
        .unwrap();
        // The fixture's translator passes the client's lines on and counts the
        // agent's; `cat` says back what it hears.
        let args = Args {
            component,
            config: "{}".into(),
            argv: vec!["cat".into()],
        };
        let (client, bridge_end) = tokio::io::duplex(4096);
        let (bridge_in, bridge_out) = tokio::io::split(bridge_end);
        let relay = tokio::spawn(relay(args, bridge_in, bridge_out));
        let (client_in, mut client_out) = tokio::io::split(client);
        let mut heard = BufReader::new(client_in).lines();
        client_out.write_all(b"hello\nagain\n").await.unwrap();
        assert_eq!(heard.next_line().await.unwrap().unwrap(), r#"{"line":"hello","n":1}"#);
        assert_eq!(heard.next_line().await.unwrap().unwrap(), r#"{"line":"again","n":2}"#);
        // The client goes: the agent's input ends, it exits, and so does the bridge.
        drop(client_out);
        drop(heard);
        assert_eq!(relay.await.unwrap(), Ok(0));
    }
}
