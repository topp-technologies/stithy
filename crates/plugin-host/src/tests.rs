#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;

use wasmtime::component::HasSelf;

use super::*;

#[allow(unsafe_code)]
mod bindings {
    wasmtime::component::bindgen!({
        path: "wit",
        world: "fixture",
        exports: { default: async },
    });
}

use bindings::stithy::plugin::{log, probe};

/// The test plugin's host data: the lines it logged.
#[derive(Default, Clone)]
struct Data {
    logged: Arc<Mutex<Vec<String>>>,
}

impl log::Host for Data {
    fn log(&mut self, _level: log::Level, message: String) {
        self.logged.lock().unwrap().push(message);
    }
}

impl probe::Host for Data {
    fn poke(&mut self, panic: bool) -> String {
        if panic {
            panic!("poked too hard");
        }
        "poked".to_owned()
    }
}

fn fixture() -> &'static [u8] {
    stithy_plugin_dist::fixture("fixture_basic").expect("plugins/fixtures/basic is built")
}

fn host() -> PluginHost {
    PluginHost::new(&HostConfig::default()).unwrap()
}

/// A linker with `log`, and `probe` when `probe` is granted.
fn linker(host: &PluginHost, probe: bool) -> Linker<HostState<Data>> {
    let mut linker = host.linker::<Data>().unwrap();
    log::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).unwrap();
    if probe {
        probe::add_to_linker::<_, HasSelf<Data>>(&mut linker, |s| &mut s.data).unwrap();
    }
    linker
}

struct Loaded {
    host: PluginHost,
    pre: bindings::FixturePre<HostState<Data>>,
}

fn load() -> Loaded {
    let host = host();
    let component = host.compile(fixture()).unwrap();
    let pre = host.prepare(&linker(&host, true), &component).unwrap();
    Loaded {
        pre: bindings::FixturePre::new(pre).unwrap(),
        host,
    }
}

impl Loaded {
    async fn run(&self, input: &str, limits: Limits, data: Data) -> Result<Result<String, String>, PluginError> {
        let (mut store, guard) = self.host.store(data, &limits);
        guarded(&guard, limits.call_time + Duration::from_secs(1), async {
            let fixture = self.pre.instantiate_async(&mut store).await?;
            fixture.call_run(&mut store, input).await
        })
        .await
    }
}

fn quick() -> Limits {
    Limits {
        call_time: Duration::from_millis(300),
        ..Limits::default()
    }
}

#[tokio::test]
async fn a_call_returns_and_logs() {
    let loaded = load();
    let data = Data::default();
    let out = loaded.run("hello", quick(), data.clone()).await;
    assert_eq!(out, Ok(Ok("echo: hello".to_owned())));
    assert_eq!(*data.logged.lock().unwrap(), vec!["hello".to_owned()]);
    assert_eq!(
        loaded.run("fail", quick(), Data::default()).await,
        Ok(Err("asked to fail".to_owned()))
    );
}

#[tokio::test]
async fn a_crash_is_an_error_and_the_next_call_works() {
    let loaded = load();
    let out = loaded.run("trap", quick(), Data::default()).await;
    assert!(matches!(out, Err(PluginError::Trap(_))), "{out:?}");
    assert_eq!(
        loaded.run("again", quick(), Data::default()).await,
        Ok(Ok("echo: again".to_owned()))
    );
}

#[tokio::test]
async fn an_endless_loop_is_stopped_and_others_keep_running() {
    let loaded = load();
    let ticks = Arc::new(AtomicUsize::new(0));
    let counting = ticks.clone();
    // The test runtime has one thread: the counter only moves if the plugin yields.
    // It counts its turns rather than sleeping: a single-threaded runtime looks at
    // its timers only now and then while tasks keep waking, so a timer could be
    // late however often the plugin yields (2 ticks on a slow macOS runner).
    let counter = tokio::spawn(async move {
        loop {
            let mut woke = false;
            std::future::poll_fn(|cx| {
                if std::mem::replace(&mut woke, true) {
                    return std::task::Poll::Ready(());
                }
                cx.waker().wake_by_ref();
                std::task::Poll::Pending
            })
            .await;
            counting.fetch_add(1, Ordering::Relaxed);
        }
    });
    let started = Instant::now();
    let out = loaded.run("spin", quick(), Data::default()).await;
    counter.abort();
    assert_eq!(out, Err(PluginError::Timeout));
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "stopped after {:?}",
        started.elapsed()
    );
    assert!(
        ticks.load(Ordering::Relaxed) >= 5,
        "other work ran {} times",
        ticks.load(Ordering::Relaxed)
    );
}

#[tokio::test]
async fn memory_is_capped() {
    let loaded = load();
    let limits = Limits {
        memory_bytes: 32 << 20,
        ..quick()
    };
    assert_eq!(
        loaded.run("alloc", limits, Data::default()).await,
        Err(PluginError::OutOfMemory)
    );
}

#[tokio::test]
async fn a_panicking_host_function_doesnt_take_the_process_down() {
    let loaded = load();
    let out = loaded.run("panic-host", quick(), Data::default()).await;
    match out {
        Err(PluginError::HostPanic(message)) => assert!(message.contains("poked too hard"), "{message}"),
        other => panic!("expected a host panic, got {other:?}"),
    }
    assert_eq!(
        loaded.run("still here", quick(), Data::default()).await,
        Ok(Ok("echo: still here".to_owned()))
    );
}

#[tokio::test]
async fn an_import_that_isnt_granted_fails_to_load() {
    let host = host();
    let component = host.compile(fixture()).unwrap();
    let imports = host.imports(&component);
    assert!(imports.iter().any(|i| i == "stithy:plugin/probe@0.1.0"), "{imports:?}");
    assert!(imports.iter().any(|i| i == "stithy:plugin/log@0.1.0"), "{imports:?}");
    let refused = host.prepare(&linker(&host, false), &component);
    assert!(matches!(refused, Err(LoadError::NotGranted(_))), "{:?}", refused.err());
}

#[tokio::test]
async fn garbage_is_not_a_plugin() {
    assert!(matches!(host().compile(b"not wasm"), Err(LoadError::Compile(_))));
}

/// Prints what loading costs: `cargo test -p stithy-plugin-host measure -- --ignored --nocapture`.
#[tokio::test]
#[ignore = "a measurement, not a test"]
async fn measure() {
    let cache = std::env::temp_dir().join(format!("stithy-wasmtime-measure-{}", std::process::id()));
    for round in ["cold", "warm"] {
        let host = PluginHost::new(&HostConfig {
            cache_dir: Some(cache.clone()),
        })
        .unwrap();
        let t = Instant::now();
        let component = host.compile(fixture()).unwrap();
        let compiled = t.elapsed();
        let pre = bindings::FixturePre::new(host.prepare(&linker(&host, true), &component).unwrap()).unwrap();
        let loaded = Loaded { host, pre };
        let t = Instant::now();
        for _ in 0..100 {
            loaded.run("x", quick(), Data::default()).await.unwrap().unwrap();
        }
        println!(
            "{round}: compile {compiled:?}, a call (instantiate + run) {:?}",
            t.elapsed() / 100
        );
    }
    println!("fixture size: {} bytes", fixture().len());
    let _ = std::fs::remove_dir_all(cache);
}

mod blocks {
    use std::collections::HashMap;

    use super::*;
    use crate::block::{Block, Context, Granted, HttpRequest, HttpResponse, Level, Services, asks};

    #[derive(Default, Clone)]
    struct Fake {
        logged: Arc<Mutex<Vec<String>>>,
        kept: Arc<Mutex<HashMap<String, Vec<u8>>>>,
        fetched: Arc<Mutex<Vec<String>>>,
        /// How long a request takes.
        slow: Duration,
    }

    #[async_trait::async_trait]
    impl Services for Fake {
        async fn log(&self, _level: Level, message: String) {
            self.logged.lock().unwrap().push(message);
        }
        async fn storage_get(&self, key: String) -> Option<Vec<u8>> {
            self.kept.lock().unwrap().get(&key).cloned()
        }
        async fn storage_set(&self, key: String, value: Vec<u8>) -> Result<(), String> {
            self.kept.lock().unwrap().insert(key, value);
            Ok(())
        }
        async fn storage_delete(&self, key: String) {
            self.kept.lock().unwrap().remove(&key);
        }
        async fn fetch(&self, request: HttpRequest) -> Result<HttpResponse, String> {
            self.fetched.lock().unwrap().push(request.url);
            tokio::time::sleep(self.slow).await;
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: b"pong".to_vec(),
            })
        }
    }

    fn context() -> Context {
        Context {
            project: "roomly".into(),
            input: String::new(),
            output: None,
            values: Vec::new(),
        }
    }

    fn component(host: &PluginHost) -> Component {
        host.compile(stithy_plugin_dist::fixture("fixture_block").expect("plugins/fixtures/block is built"))
            .unwrap()
    }

    #[tokio::test]
    async fn a_blocks_steps_and_gates_run_with_what_was_granted() {
        let host = host();
        let component = component(&host);
        let mut asked = asks(&host, &component);
        asked.sort();
        assert_eq!(asked, ["http", "storage"]);

        // Without its grants it doesn't load.
        let refused = Block::load(&host, &component, Granted::default());
        assert!(
            matches!(refused, Err(LoadError::NotGranted(_))),
            "loaded without grants"
        );

        let block = Block::load(
            &host,
            &component,
            Granted {
                storage: true,
                http: true,
            },
        )
        .unwrap();
        let fake = Fake::default();
        let step = |kind: &'static str, config: &'static str| {
            let fake = fake.clone();
            let (host, block) = (&host, &block);
            async move {
                block
                    .run_step(host, Box::new(fake), &quick(), kind, config, &context())
                    .await
            }
        };
        let end = step("echo", r#"{"message":"hi"}"#).await.unwrap().unwrap();
        assert_eq!((end.outcome.as_str(), end.output.as_deref()), ("done", Some("hi")));
        assert_eq!(*fake.logged.lock().unwrap(), ["echo in roomly"]);
        step("count", "{}").await.unwrap().unwrap();
        let end = step("count", "{}").await.unwrap().unwrap();
        assert_eq!(end.output.as_deref(), Some("2"));
        let end = step("fetch", r#"{"url":"https://example.com/ping"}"#)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(end.output.as_deref(), Some("200 pong"));
        assert_eq!(*fake.fetched.lock().unwrap(), ["https://example.com/ping"]);
        assert!(matches!(step("fail", "{}").await, Ok(Err(e)) if e == "asked to fail"));
        assert!(matches!(step("trap", "{}").await, Err(PluginError::Trap(_))));

        let gate = block
            .judge_gate(
                &host,
                Box::new(fake.clone()),
                &quick(),
                "has_text",
                r#"{"text":""}"#,
                &context(),
            )
            .await
            .unwrap()
            .unwrap();
        assert!(!gate.passed);
        assert_eq!(gate.reason.as_deref(), Some("the text is empty"));

        // A request longer than the plugin's own time: waiting isn't the plugin's work.
        let slow = Fake {
            slow: quick().call_time * 2,
            ..Fake::default()
        };
        let end = block
            .run_step(
                &host,
                Box::new(slow),
                &quick(),
                "fetch",
                r#"{"url":"https://example.com/slow"}"#,
                &context(),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(end.output.as_deref(), Some("200 pong"));
    }
}

mod harnesses {
    use std::path::{Path, PathBuf};

    use stithy_core::{
        AccountEnv, AccountIo, AgentSignal, HarnessAdapter, Key, LaunchKit, LaunchMode, LaunchRequest, ProgramOutput,
        ProgramRun, RunnerError, RunnerResult,
    };

    use super::*;
    use crate::harness::{Level, WasmHarness, Watch};

    /// The account: a home with `~/.fixture/flags`, the program `fixture-agent`.
    struct Account {
        /// How long reading a file takes.
        slow: Duration,
    }

    #[async_trait::async_trait]
    impl AccountIo for Account {
        async fn env(&self) -> AccountEnv {
            AccountEnv::from([("HOME".to_owned(), "/home/me".to_owned())])
        }
        async fn find_program(&self, name: &str) -> Option<PathBuf> {
            (name == "fixture-agent").then(|| "/bin/fixture-agent".into())
        }
        async fn run_program(&self, run: &ProgramRun) -> RunnerResult<ProgramOutput> {
            Ok(ProgramOutput {
                code: Some(0),
                stdout: if run.args == ["--models"] {
                    "small\nlarge\n".into()
                } else {
                    String::new()
                },
            })
        }
        async fn read_file(&self, path: &Path, _max_bytes: u64) -> RunnerResult<Option<String>> {
            tokio::time::sleep(self.slow).await;
            match path.to_str() {
                Some("/home/me/.fixture/flags") => Ok(Some("--fast --quiet".into())),
                _ => Err(RunnerError::Invalid(format!(
                    "{} is not a harness's file",
                    path.display()
                ))),
            }
        }
        async fn list_dir(&self, _path: &Path) -> RunnerResult<Vec<String>> {
            Ok(vec!["a1.jsonl".into()])
        }
    }

    #[derive(Default)]
    struct Heard {
        logged: Mutex<Vec<String>>,
        failed: Mutex<Vec<String>>,
    }

    impl Watch for Heard {
        fn log(&self, _level: Level, message: String) {
            self.logged.lock().unwrap().push(message);
        }
        fn failed(&self, call: &str, error: &PluginError) {
            self.failed.lock().unwrap().push(format!("{call}: {}", error.brief()));
        }
    }

    /// What the fixture asks: its folder, sub-agents' folder `/t` and its program.
    fn fixture_fence() -> stithy_core::fence::Fence {
        stithy_core::fence::Fence {
            files: vec!["~/.fixture".into(), "/t".into()],
            programs: vec!["fixture-agent".into()],
        }
    }

    async fn load(limits: Limits) -> (WasmHarness, Arc<Heard>) {
        load_fenced(limits, fixture_fence()).await
    }

    async fn load_fenced(limits: Limits, fence: stithy_core::fence::Fence) -> (WasmHarness, Arc<Heard>) {
        let host = Arc::new(host());
        let component = host
            .compile(stithy_plugin_dist::fixture("fixture_harness").expect("plugins/fixtures/harness is built"))
            .unwrap();
        let heard = Arc::new(Heard::default());
        (
            WasmHarness::load(host, &component, limits, fence, heard.clone())
                .await
                .unwrap(),
            heard,
        )
    }

    fn request() -> LaunchRequest {
        LaunchRequest {
            chat: false,
            program: "/bin/fixture-agent".into(),
            stithy_exe: "/bin/stithyd".into(),
            asset_dir: "/tmp/assets".into(),
            mode: LaunchMode::New { session_id: None },
            cwd: "/home/me/roomly".into(),
            prompt: None,
            model: None,
            hook_command: Vec::new(),
            mcp_command: None,
            system_prompt: None,
            profile: None,
            attachments_dir: None,
            permission_mode: None,
            kit: LaunchKit::default(),
        }
    }

    #[tokio::test]
    async fn a_harness_plugin_answers_as_an_adapter_and_reaches_the_account() {
        let (harness, heard) = load(quick()).await;
        assert_eq!(harness.descriptor().id.as_str(), "fixture");
        assert_eq!(harness.descriptor().program, "fixture-agent");
        assert_eq!(harness.assets()[0].name, "fixture.ts");

        let account = Account { slow: Duration::ZERO };
        let spec = harness.launch(&account, &request()).await;
        assert_eq!(spec.argv, ["/bin/fixture-agent", "--fast", "--quiet"]);
        assert_eq!(spec.env, [("FIXTURE_HOME".to_owned(), "/home/me".to_owned())]);
        assert_eq!(heard.logged.lock().unwrap().as_slice(), ["launching"]);

        let models = harness.models(&account).await;
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["small", "large"]
        );
        // The trait's own info(): the account's program, its version.
        assert!(harness.info(&account).await.installed);

        assert_eq!(
            harness.interpret(&serde_json::json!({ "say": "Done." })).await,
            [AgentSignal::LastMessage { text: "Done.".into() }]
        );
        assert_eq!(
            harness.permission_mode_on_screen("⏸ plan mode on").await.as_deref(),
            Some("plan")
        );
        assert_eq!(harness.trust_answer("trust?").await, Some(vec![Key::Enter]));
        assert_eq!(harness.parse_transcript("one\ntwo").await.len(), 2);
        assert_eq!(harness.transcript_model("m1\nx").await.as_deref(), Some("m1"));
        assert_eq!(
            harness
                .default_transcript(&account, Path::new("/w"), "c1")
                .await
                .unwrap(),
            PathBuf::from("/home/me/.fixture/-w/c1.jsonl")
        );
        assert_eq!(
            harness.subagent_transcripts(&account, Path::new("/t/s.jsonl")).await,
            [PathBuf::from("/t/s/a1.jsonl")]
        );
        let asked = stithy_core::HookContext {
            asked: Some("taken over".into()),
            ..Default::default()
        };
        assert_eq!(
            harness.hook_reply(&asked).await.unwrap()["reason"],
            serde_json::json!("taken over")
        );
        // A hook it has nothing to say about (`null`) goes on.
        assert_eq!(harness.hook_reply(&Default::default()).await, None);
        // It doesn't list `waits`: Stithy doesn't ask, though it would answer.
        assert_eq!(harness.follow_up("a-question", Some("yes")).await, None);
        assert!(heard.failed.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_harness_reaches_only_what_it_was_allowed() {
        let (harness, _) = load_fenced(quick(), stithy_core::fence::Fence::default()).await;
        let account = Account { slow: Duration::ZERO };
        // Its flags file and its program are refused: no flags, no models.
        let spec = harness.launch(&account, &request()).await;
        assert_eq!(spec.argv, ["/bin/fixture-agent"]);
        assert!(harness.models(&account).await.is_empty());
        assert!(
            harness
                .subagent_transcripts(&account, Path::new("/t/s.jsonl"))
                .await
                .is_empty()
        );
        assert!(harness.fence().is_some_and(|f| f.files.is_empty()));
    }

    #[tokio::test]
    async fn a_crashing_harness_answers_nothing_and_is_told() {
        let (harness, heard) = load(quick()).await;
        assert!(
            harness
                .interpret(&serde_json::json!({ "crash": true }))
                .await
                .is_empty()
        );
        let failed = heard.failed.lock().unwrap().clone();
        assert_eq!(failed.len(), 1);
        assert!(failed[0].starts_with("interpret: the plugin crashed"), "{failed:?}");
        // The next call works: every call has an instance of its own.
        assert_eq!(harness.interpret(&serde_json::json!({ "say": "ok" })).await.len(), 1);
    }

    #[tokio::test]
    async fn waiting_on_the_account_isnt_the_plugins_time() {
        let limits = Limits {
            call_time: Duration::from_millis(200),
            ..Limits::default()
        };
        let (harness, heard) = load(limits).await;
        let account = Account {
            slow: Duration::from_millis(400),
        };
        let spec = harness.launch(&account, &request()).await;
        assert_eq!(spec.argv.len(), 3, "{:?}", heard.failed.lock().unwrap());
    }

    /// Prints what a hook costs: `cargo test -p stithy-plugin-host interpret_cost -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore = "a measurement, not a test"]
    async fn interpret_cost() {
        let (harness, _) = load(Limits::default()).await;
        let payload = serde_json::json!({ "say": "Done." });
        harness.interpret(&payload).await;
        let t = Instant::now();
        for _ in 0..200 {
            harness.interpret(&payload).await;
        }
        println!("interpret: {:?} a call", t.elapsed() / 200);
    }

    #[tokio::test]
    async fn a_chat_bridge_keeps_its_state_between_lines_and_reaches_nothing_else() {
        let wasm = stithy_plugin_dist::fixture("fixture_harness").expect("plugins/fixtures/harness is built");
        let mut bridge = crate::bridge::Bridge::open(wasm, "{}", None).await.unwrap();
        let said = bridge.client_said(r#"{"id":1}"#).await.unwrap();
        assert_eq!(
            (said.to_agent.as_slice(), said.to_client.len()),
            (&[r#"{"id":1}"#.to_owned()][..], 0)
        );
        bridge.agent_said("a").await.unwrap();
        let said = bridge.agent_said("b").await.unwrap();
        assert_eq!(said.to_client, [r#"{"line":"b","n":2}"#]);
        // A harness without one says so when it is opened.
        let error = crate::bridge::Bridge::open(wasm, "none", None).await.err().unwrap();
        assert!(error.contains("no bridge"), "{error}");
    }

    #[tokio::test]
    async fn a_warmed_translator_opens_from_its_cache_without_compiling() {
        let wasm = stithy_plugin_dist::fixture("fixture_harness").expect("plugins/fixtures/harness is built");
        let cache = tempfile::tempdir().unwrap();
        let t = Instant::now();
        crate::bridge::warm(wasm, cache.path()).unwrap();
        let compiling = t.elapsed();
        assert!(
            std::fs::read_dir(cache.path()).unwrap().next().is_some(),
            "the cache has it"
        );
        let t = Instant::now();
        let mut bridge = crate::bridge::Bridge::open(wasm, "{}", Some(cache.path()))
            .await
            .unwrap();
        let cached = t.elapsed();
        assert!(cached < compiling, "opened in {cached:?}, compiled in {compiling:?}");
        bridge.agent_said("a").await.unwrap();
        // A cache folder that isn't there only costs the compile.
        let gone = cache.path().join("not-there/nor-here");
        crate::bridge::Bridge::open(wasm, "{}", Some(&gone)).await.unwrap();
    }
}

#[test]
fn the_wit_version_is_the_wit_packages() {
    let wit = include_str!("../wit/plugin.wit");
    assert!(
        wit.lines()
            .find(|l| l.starts_with("package "))
            .unwrap()
            .contains(&format!("stithy:plugin@{};", crate::WIT_VERSION)),
        "WIT_VERSION is the package's version in wit/plugin.wit"
    );
}
