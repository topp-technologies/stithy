//! A person's runner over a real WebSocket: it proves who it is,
//! gets the daemon's worktree in a checkout of its own, works there, and
//! its work comes back into the daemon's worktree.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use stithy_core::{Runner, Username, now_unix};

use crate::runner::config::RunnerConfig;
use crate::runner::hub::Hub;
use crate::runner::serve::{Paired, Serving, session};
use crate::runner::wire::About;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_runner_works_in_its_own_checkout_and_its_work_comes_back() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    // The daemon's project and a task's worktree in it.
    let project = root.join("daemon/todo");
    std::fs::create_dir_all(&project).unwrap();
    git(&project, &["init", "-q", "-b", "main"]);
    std::fs::write(project.join("README.md"), "todo\n").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-qm", "first"]);
    let worktree = project.join(".stithy/worktrees/task-1");
    git(
        &project,
        &["worktree", "add", "-q", "-b", "task-1", worktree.to_str().unwrap()],
    );
    // The daemon's uncommitted work goes along.
    std::fs::write(worktree.join("daemon.txt"), "from the daemon\n").unwrap();
    // Another project, with a remote the person has a bare clone of, in a
    // folder the runner may use (todo has none: the runner clones it).
    let other = root.join("daemon/app");
    std::fs::create_dir_all(&other).unwrap();
    git(&other, &["init", "-q", "-b", "main"]);
    std::fs::write(other.join("README.md"), "app\n").unwrap();
    git(&other, &["add", "."]);
    git(&other, &["commit", "-qm", "first"]);
    let remote = "https://forge.example.com/team/app.git";
    git(&other, &["remote", "add", "origin", remote]);
    let src = root.join("src");
    std::fs::create_dir_all(&src).unwrap();
    git(&src, &["clone", "-q", "--bare", other.to_str().unwrap(), "app.git"]);
    git(&src.join("app.git"), &["remote", "set-url", "origin", remote]);

    // Paired: the store knows the runner's key.
    let store = stithy_store::testing::sqlite().await;
    let user = store
        .users()
        .create(&Username::parse("cee").unwrap(), "h", false)
        .await
        .unwrap();
    let seed = [7u8; 32];
    let key = ed25519_dalek::SigningKey::from_bytes(&seed);
    let b64 = base64::engine::general_purpose::STANDARD;
    let stored = store
        .runners()
        .create(
            user.id,
            "C's laptop",
            &b64.encode(key.verifying_key().as_bytes()),
            now_unix(),
        )
        .await
        .unwrap();
    let hub = Hub::load(
        store.clone(),
        "http://127.0.0.1:9/api".into(),
        &root.join("daemon-data"),
    )
    .await
    .unwrap();
    let app = {
        let hub = hub.clone();
        axum::Router::new().route(
            "/api/runners/connect",
            axum::routing::get(move |ws: axum::extract::ws::WebSocketUpgrade| {
                let hub = hub.clone();
                async move { ws.on_upgrade(move |socket| hub.accept(socket)) }
            }),
        )
    };
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    // A wrong key is refused.
    let identity = crate::runner::local::current_identity().unwrap();
    let config = RunnerConfig {
        data_dir: Some(root.join("runner")),
        folders: vec![src.clone()],
        ..RunnerConfig::default()
    };
    let serving = Arc::new(Serving::new(identity, config, "stithyd".into()).unwrap());
    let current: crate::runner::serve::Current = Arc::new(Mutex::new(None));
    let wrong = Paired {
        url: url.clone(),
        runner: stored.id,
        key: b64.encode([8u8; 32]),
    };
    let wrong_key = ed25519_dalek::SigningKey::from_bytes(&[8u8; 32]);
    assert!(
        !session(&serving, &wrong, &wrong_key, &About::default(), &current)
            .await
            .unwrap(),
        "refused for good"
    );

    let paired = Paired {
        url,
        runner: stored.id,
        key: b64.encode(seed),
    };
    let (paired_again, key_again) = (paired.clone(), key.clone());
    {
        let (serving, current) = (serving.clone(), current.clone());
        tokio::spawn(async move {
            let about = About {
                version: "test".into(),
                host: "laptop".into(),
                user: "cee".into(),
            };
            let _ = session(&serving, &paired, &key, &about, &current).await;
        });
    }
    let runner = hub.get(stored.id).unwrap();
    for _ in 0..100 {
        if runner.online() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(runner.online());
    assert_eq!(hub.list(Some(user.id))[0].host.as_deref(), Some("laptop"));

    // A command on the runner sees the daemon's files, in its own checkout.
    let out = runner
        .run_command(
            &worktree,
            "test -f daemon.txt && pwd && echo runner > runner.txt && \
             git -c user.name=C -c user.email=c@example.com commit -qm 'from the runner' -- daemon.txt 2>&1 || \
             (git add daemon.txt && git -c user.name=C -c user.email=c@example.com commit -qm 'from the runner')",
        )
        .await
        .unwrap();
    assert!(out.success, "{}", out.output);
    let there = out.output.lines().next().unwrap().to_owned();
    assert!(
        there.starts_with(root.join("runner/worktrees").to_str().unwrap()),
        "{there}"
    );
    assert_eq!(runner.local_path(&worktree), Path::new(&there));

    // Its work came back: the commit on the task's branch, the new file beside.
    assert_eq!(git(&worktree, &["log", "-1", "--format=%s"]), "from the runner");
    assert_eq!(
        std::fs::read_to_string(worktree.join("runner.txt")).unwrap(),
        "runner\n"
    );
    assert_eq!(git(&worktree, &["status", "--porcelain"]), "?? runner.txt");

    // The daemon changes the branch; the runner's checkout follows before the next command.
    std::fs::write(worktree.join("README.md"), "todo, changed\n").unwrap();
    git(&worktree, &["commit", "-qam", "daemon change"]);
    let out = runner.run_command(&worktree, "cat README.md").await.unwrap();
    assert_eq!(out.output.trim(), "todo, changed");

    // The project's main checkout works there too, as a worktree of the runner's own clone.
    let out = runner.run_command(&project, "pwd && cat README.md").await.unwrap();
    assert!(out.success, "{}", out.output);
    assert!(
        out.output.starts_with(root.join("runner/worktrees").to_str().unwrap()),
        "{}",
        out.output
    );
    assert_eq!(out.output.lines().nth(1), Some("todo"), "main, not the task's branch");

    // The person's bare repository keeps the worktree beside it, as theirs.
    let out = runner.run_command(&other, "pwd && cat README.md").await.unwrap();
    assert!(out.success, "{}", out.output);
    assert_eq!(
        out.output.lines().collect::<Vec<_>>(),
        [src.join("app/app").to_str().unwrap(), "app"]
    );
    assert!(git(&src.join("app.git"), &["worktree", "list"]).contains("src/app/app"));

    // Offline: what needs the machine says so.
    serving_gone(&current);
    for _ in 0..100 {
        if !runner.online() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let err = runner.run_command(&worktree, "true").await.unwrap_err();
    assert!(err.to_string().contains("C's laptop is offline"), "{err}");

    // Stopped while offline: kept, and sent when it is back.
    let terminal = format!("stithy-{}", "a".repeat(32));
    runner.host().kill(&terminal).await.unwrap();
    assert_eq!(runner.stopping(), vec![terminal]);
    {
        let (serving, current) = (serving.clone(), current.clone());
        tokio::spawn(async move {
            let _ = session(&serving, &paired_again, &key_again, &About::default(), &current).await;
        });
    }
    for _ in 0..100 {
        if runner.online() && runner.stopping().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(runner.stopping().is_empty(), "sent once it was back");
}

/// Ends the runner's connection from its side.
fn serving_gone(current: &crate::runner::serve::Current) {
    if let Some(peer) = current.lock().unwrap().take() {
        peer.shut();
    }
}
