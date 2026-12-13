//! Automations, the plugin that comes with Stithy (`plugins/automations`), in
//! the daemon: its page's API, Run now, a webhook, a schedule's timer, an
//! issue, steps that go on by how the one before ended, and the assistant's
//! proposals.

use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use stithy_core::ProjectId;
use stithy_store::Store;

use crate::http::AppState;
use crate::testing::*;

struct Fixture {
    app: Router,
    store: Store,
    state: AppState,
    alice: Client,
    project: ProjectId,
}

async fn fixture() -> Fixture {
    let (app, store, state) = app_and_state().await;
    let alice = login_as(&app, "alice", "correct horse battery").await;
    let (status, project) = call(
        &app,
        &alice,
        "POST",
        "/api/projects",
        Some(json!({ "path": git_repo() })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{project}");
    // Alice let it act as her when saving (runs that start by themselves run as their author).
    let user = store.users().list().await.unwrap().into_iter().next().unwrap();
    use stithy_core::plugin::ApiScope::*;
    state
        .plugins()
        .delegate("automations", user.id, &[TasksRead, TasksWrite, AgentsStart, CodeWrite])
        .await
        .unwrap();
    Fixture {
        app,
        store,
        state,
        alice,
        project: serde_json::from_value(project["id"].clone()).unwrap(),
    }
}

/// A flow: the trigger, then each step after the one before when it's done.
fn chain(trigger: Value, steps: &[Value]) -> Value {
    let mut nodes = vec![node("trigger1", 0, trigger)];
    let mut edges = Vec::new();
    for (i, step) in steps.iter().enumerate() {
        let id = format!("step{}", i + 1);
        let from = if i == 0 {
            "trigger1".to_owned()
        } else {
            format!("step{i}")
        };
        nodes.push(node(&id, i + 1, step.clone()));
        edges.push(json!({"from": from, "to": id, "on": "done"}));
    }
    json!({"nodes": nodes, "edges": edges})
}

fn node(id: &str, column: usize, mut fields: Value) -> Value {
    fields["id"] = json!(id);
    fields["state"] = json!("");
    fields["x"] = json!(column * 300);
    fields["y"] = json!(0);
    fields
}

impl Fixture {
    /// A request to the plugin's page API, as Alice looking at it.
    async fn api(&self, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let request = json!({
            "project": self.project, "view": "automations", "name": "api",
            "args": {"method": method, "path": path, "body": body},
        });
        call(
            &self.app,
            &self.alice,
            "POST",
            "/api/plugins/automations/call",
            Some(request),
        )
        .await
    }

    async fn create(&self, name: &str, flow: Value) -> Value {
        let path = format!("/projects/{}/automations", self.project);
        let (status, saved) = self.api("POST", &path, Some(json!({"name": name, "flow": flow}))).await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        saved
    }

    async fn run_now(&self, id: &str, body: Value) -> (StatusCode, Value) {
        self.api("POST", &format!("/automations/{id}/run"), Some(body)).await
    }

    async fn runs(&self, id: &str) -> Vec<Value> {
        let (status, runs) = self.api("GET", &format!("/automations/{id}/runs"), None).await;
        assert_eq!(status, StatusCode::OK, "{runs}");
        runs.as_array().unwrap().clone()
    }

    /// Hands the plugin what is due until the automation's newest run ended, and returns it.
    async fn ended(&self, id: &str) -> Value {
        for _ in 0..500 {
            self.state.plugins().deliver_due().await;
            let runs = self.runs(id).await;
            if let Some(run) = runs.first()
                && runs.iter().all(|r| r["state"] != "running")
            {
                return run.clone();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the run never ended: {:?}", self.runs(id).await);
    }

    async fn tasks(&self) -> Vec<String> {
        let mut titles: Vec<String> = self
            .state
            .tasks()
            .list(self.project)
            .await
            .unwrap()
            .into_iter()
            .map(|t| t.title)
            .collect();
        titles.sort();
        titles
    }
}

#[tokio::test]
async fn run_now_creates_a_task_and_keeps_the_run() {
    let f = fixture().await;
    let flow = chain(
        json!({"type": "manual"}),
        &[json!({"type": "create_task", "title": "Check {{automation.name}}", "description": "", "labels": []})],
    );
    let saved = f.create("the build", flow).await;
    let id = saved["automation"]["id"].as_str().unwrap();
    assert_eq!(saved["automation"]["enabled"], true);
    // What the step would say, filled in as of now.
    assert_eq!(saved["automation"]["examples"]["step1"], "Check the build", "{saved}");

    let (status, run) = f.run_now(id, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{run}");
    assert!(run["cause"].as_str().unwrap().starts_with("Run now by alice"), "{run}");
    let run = f.ended(id).await;
    assert_eq!(run["state"], "succeeded", "{run}");
    assert_eq!(f.tasks().await, ["Check the build"]);
    assert!(run["task_id"].is_string(), "{run}");
    assert_eq!(run["steps"][0]["outcome"], "done", "{run}");

    // The list shows it with its last run.
    let (_, list) = f
        .api("GET", &format!("/projects/{}/automations", f.project), None)
        .await;
    assert_eq!(list[0]["last_run"]["state"], "succeeded", "{list}");
    assert_eq!(list[0]["can_change"], true);
}

#[tokio::test]
async fn a_webhook_starts_it_with_what_was_sent() {
    let f = fixture().await;
    let flow = chain(
        json!({"type": "webhook"}),
        &[json!({"type": "create_task", "title": "CI: {{input}}", "description": "", "labels": []})],
    );
    let saved = f.create("CI", flow).await;
    let id = saved["automation"]["id"].as_str().unwrap();
    let token = saved["token"].as_str().expect("a new webhook's token, shown once");

    let hook = |path: String, body: &str| {
        let req = Request::post(path).body(Body::from(body.to_owned())).unwrap();
        let app = f.app.clone();
        async move { send(&app, req).await }
    };
    let (status, _, _) = hook("/api/plugins/automations/hooks/run/not-the-token".into(), "x").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, body) = hook(format!("/api/plugins/automations/hooks/run/{token}"), "main is red").await;
    assert!(status.is_success(), "{status} {body}");
    let run = f.ended(id).await;
    assert_eq!(run["state"], "succeeded", "{run}");
    assert_eq!(run["input"], "main is red");
    assert_eq!(f.tasks().await, ["CI: main is red"]);

    // A new address: the old one stops working.
    let (status, again) = f.api("POST", &format!("/automations/{id}/token"), None).await;
    assert_eq!(status, StatusCode::OK, "{again}");
    let (status, _, _) = hook(format!("/api/plugins/automations/hooks/run/{token}"), "again").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_schedule_runs_when_its_timer_is_due_and_stops_when_paused() {
    let f = fixture().await;
    let flow = chain(
        json!({"type": "schedule", "cron": "0 3 * * *"}),
        &[json!({"type": "create_task", "title": "Nightly", "description": "", "labels": []})],
    );
    let saved = f.create("Nightly", flow.clone()).await;
    let id = saved["automation"]["id"].as_str().unwrap();
    assert!(saved["automation"]["next_run"].is_i64(), "{saved}");
    assert!(saved["automation"]["zone"].is_string(), "{saved}");

    // Its time came.
    let deliveries = f.store.plugin_deliveries();
    let timer = deliveries
        .timers("automations")
        .await
        .unwrap()
        .into_iter()
        .find(|t| t.name == format!("s.{id}.trigger1"))
        .expect("its schedule is a timer");
    deliveries.again_at(&timer.id, 0).await.unwrap();
    let run = f.ended(id).await;
    assert_eq!(run["cause"], "Schedule", "{run}");
    assert_eq!(f.tasks().await, ["Nightly"]);

    // Paused, its timer goes.
    let (status, body) = f
        .api(
            "PUT",
            &format!("/automations/{id}"),
            Some(json!({"name": "Nightly", "enabled": false, "flow": flow})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["automation"]["next_run"].is_null(), "{body}");
    let timers = deliveries.timers("automations").await.unwrap();
    assert!(!timers.iter().any(|t| t.name.starts_with(&format!("s.{id}."))));
}

#[tokio::test]
async fn a_failed_command_goes_on_by_its_failure_and_an_if_by_yes_or_no() {
    let f = fixture().await;
    let task = |title: &str| json!({"type": "create_task", "title": title, "description": "", "labels": []});
    // A command that fails, with a way on for that.
    let mut flow = chain(
        json!({"type": "manual"}),
        &[json!({"type": "run_command", "command": "echo broken; exit 3"})],
    );
    flow["nodes"]
        .as_array_mut()
        .unwrap()
        .push(node("fixed", 2, task("Fix it")));
    flow["edges"]
        .as_array_mut()
        .unwrap()
        .push(json!({"from": "step1", "to": "fixed", "on": "failed"}));
    let saved = f.create("Check", flow).await;
    let id = saved["automation"]["id"].as_str().unwrap();
    f.run_now(id, json!({})).await;
    let run = f.ended(id).await;
    // Its failure was wired: the run goes on, and succeeds.
    assert_eq!(run["state"], "succeeded", "{run}");
    assert_eq!(run["steps"][0]["outcome"], "failed", "{run}");
    assert!(run["steps"][0]["log"].as_str().unwrap().contains("broken"), "{run}");
    assert_eq!(f.tasks().await, ["Fix it"]);

    // Without a way on for its failure, the run fails with its log.
    let flow = chain(
        json!({"type": "manual"}),
        &[json!({"type": "run_command", "command": "exit 2"}), task("Never")],
    );
    let saved = f.create("Strict", flow).await;
    let id = saved["automation"]["id"].as_str().unwrap();
    f.run_now(id, json!({})).await;
    let run = f.ended(id).await;
    assert_eq!(run["state"], "failed", "{run}");
    assert!(!f.tasks().await.contains(&"Never".to_owned()));

    // An If on what the command printed.
    let mut flow = chain(
        json!({"type": "manual"}),
        &[
            json!({"type": "run_command", "command": "echo all green"}),
            json!({"type": "if", "value": "{{output}}", "test": "contains", "pattern": "green"}),
        ],
    );
    flow["edges"][1]["on"] = json!("done");
    flow["nodes"]
        .as_array_mut()
        .unwrap()
        .push(node("yes", 3, task("Green")));
    flow["nodes"].as_array_mut().unwrap().push(node("no", 3, task("Red")));
    flow["edges"]
        .as_array_mut()
        .unwrap()
        .push(json!({"from": "step2", "to": "yes", "on": "yes"}));
    flow["edges"]
        .as_array_mut()
        .unwrap()
        .push(json!({"from": "step2", "to": "no", "on": "no"}));
    let saved = f.create("Colour", flow).await;
    let id = saved["automation"]["id"].as_str().unwrap();
    f.run_now(id, json!({})).await;
    let run = f.ended(id).await;
    assert_eq!(run["state"], "succeeded", "{run}");
    assert_eq!(run["steps"][1]["outcome"], "yes", "{run}");
    assert_eq!(f.tasks().await, ["Fix it", "Green"]);
}

#[tokio::test]
async fn bad_automations_are_refused() {
    let f = fixture().await;
    let path = format!("/projects/{}/automations", f.project);
    let step = json!({"type": "create_task", "title": "T", "description": "", "labels": []});
    // No trigger; a step nothing reaches; an unknown kind; no name.
    for (name, flow) in [
        (
            "No trigger",
            json!({"nodes": [node("step1", 0, step.clone())], "edges": []}),
        ),
        ("Unreached", {
            let mut f = chain(json!({"type": "manual"}), std::slice::from_ref(&step));
            f["nodes"].as_array_mut().unwrap().push(node("alone", 2, step.clone()));
            f
        }),
        (
            "Unknown",
            chain(json!({"type": "manual"}), &[json!({"type": "launch_rockets"})]),
        ),
        ("", chain(json!({"type": "manual"}), std::slice::from_ref(&step))),
    ] {
        let (status, body) = f.api("POST", &path, Some(json!({"name": name, "flow": flow}))).await;
        assert_ne!(status, StatusCode::OK, "{name}: {body}");
    }
    // Another project's path, or an automation that isn't there.
    let (status, _) = f.api("GET", "/projects/someone-elses/automations", None).await;
    assert_ne!(status, StatusCode::OK);
    let (status, _) = f.run_now("nope", json!({})).await;
    assert_ne!(status, StatusCode::OK);
}

#[tokio::test]
async fn an_imported_issue_starts_it_for_that_issue() {
    let f = fixture().await;
    let flow = chain(
        json!({"type": "issue", "on": ["imported"]}),
        &[json!({"type": "create_task", "title": "Triage #{{task.number}}", "description": "", "labels": []})],
    );
    let saved = f.create("Triage", flow).await;
    let id = saved["automation"]["id"].as_str().unwrap();
    let issue = f
        .state
        .tasks()
        .create(
            &f.state.projects().project(f.project).await.unwrap(),
            "Login breaks",
            "On Safari.",
            &[],
            None,
            "user:alice",
        )
        .await
        .unwrap();
    f.state
        .plugins()
        .emit(
            "issue.imported",
            Some(f.project),
            json!({"task": issue, "text": null, "source": "github"}),
        )
        .await;
    let run = f.ended(id).await;
    assert_eq!(run["state"], "succeeded", "{run}");
    assert_eq!(run["input"], "Login breaks\n\nOn Safari.", "{run}");
    assert!(f.tasks().await.contains(&format!("Triage #{}", issue.number)));
    // A closed issue isn't what it waits for.
    f.state
        .plugins()
        .emit(
            "issue.closed",
            Some(f.project),
            json!({"task": issue, "text": null, "source": "github"}),
        )
        .await;
    f.state.plugins().deliver_due().await;
    assert_eq!(f.runs(id).await.len(), 1);
}

#[tokio::test]
async fn the_assistant_proposes_and_the_page_opens_and_saves_it() {
    let f = fixture().await;
    let plugins = f.state.plugins();
    let user = f.store.users().list().await.unwrap().into_iter().next().unwrap();
    let tools = plugins.tools_for(f.project, &plugins.who(Some(user.id)).await.unwrap());
    let propose = tools
        .iter()
        .find(|t| t.name == "automations_propose")
        .expect("its tools are the assistant's")
        .clone();
    let flow = chain(
        json!({"type": "schedule", "cron": "0 9 * * 1"}),
        &[json!({"type": "ask_assistant", "prompt": "Review last week's tasks."})],
    );
    let context = json!({"project_id": f.project, "session": 1, "person": user.id});
    let answer = plugins
        .call_tool(
            f.project,
            Some(user.id),
            &propose,
            &json!({"name": "Weekly review", "summary": "Every Monday at 9.", "flow": flow}),
            &context,
        )
        .await
        .unwrap();
    assert!(answer.contains("Proposed. The user sees it"), "{answer}");

    // The page shows it; saved from the editor, the proposal goes.
    let base = format!("/projects/{}/automations", f.project);
    let (_, proposal) = f.api("GET", &format!("{base}/proposal"), None).await;
    assert_eq!(proposal["name"], "Weekly review", "{proposal}");
    let saved = f.create("Weekly review", proposal["flow"].clone()).await;
    let (status, body) = f
        .api(
            "POST",
            &format!("{base}/proposal/saved"),
            Some(json!({"automation_id": saved["automation"]["id"]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, proposal) = f.api("GET", &format!("{base}/proposal"), None).await;
    assert!(proposal.is_null(), "{proposal}");

    // Its list tool says what the project has.
    let list = tools.iter().find(|t| t.name == "automations_list").unwrap().clone();
    let said = plugins
        .call_tool(f.project, Some(user.id), &list, &json!({}), &context)
        .await
        .unwrap();
    assert!(said.contains("Weekly review"), "{said}");
}

#[tokio::test]
async fn an_automation_from_a_catalog_is_added_paused_to_the_project_picked() {
    use sha2::Digest as _;
    use stithy_core::catalog::{CatalogEntry, CatalogIndex, CatalogVersion, EntryKind};
    let f = fixture().await;
    let dir = tempfile::tempdir().unwrap();
    let item = include_bytes!("../../../../../catalog/items/automations/automation/weekly-dependencies.json");
    std::fs::write(dir.path().join("weekly.json"), item).unwrap();
    let index = CatalogIndex {
        format: 1,
        id: "extra".into(),
        name: "Extra".into(),
        entries: vec![CatalogEntry {
            id: "weekly".into(),
            kind: EntryKind::Item,
            name: "Weekly dependency check".into(),
            description: String::new(),
            author: None,
            category: Some("automations/automation".into()),
            default: false,
            versions: vec![CatalogVersion {
                version: "1.0.0".into(),
                file: "weekly.json".into(),
                sha256: sha2::Sha256::digest(item).iter().map(|b| format!("{b:02x}")).collect(),
                manifest: None,
                needs: Vec::new(),
                notes: None,
            }],
        }],
    };
    std::fs::write(dir.path().join("index.json"), serde_json::to_vec(&index).unwrap()).unwrap();
    let catalogs = f.state.plugins().catalogs();
    catalogs.add_location(crate::services::catalogs::Location::Dir(dir.path().to_path_buf()));
    catalogs.refresh().await;

    // It goes into a project, so one has to be picked.
    let req = json!({ "catalog": "extra", "kind": "item", "id": "weekly" });
    let (status, body) = call(&f.app, &f.alice, "POST", "/api/marketplace/add", Some(req.clone())).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let mut req = req;
    req["project"] = json!(f.project);
    let (status, body) = call(&f.app, &f.alice, "POST", "/api/marketplace/add", Some(req)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let link = body["link"].as_str().unwrap();
    assert!(
        link.starts_with(&format!("/p/{}/views/automations/automations?at=", f.project)),
        "{body}"
    );

    // Paused: its schedule starts nothing until someone turns it on.
    let (_, list) = f
        .api("GET", &format!("/projects/{}/automations", f.project), None)
        .await;
    let added = list
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "Weekly dependency check")
        .unwrap_or_else(|| panic!("{list}"));
    assert_eq!(added["enabled"], false, "{added}");

    // The others Stithy's catalog offers are valid automations too.
    for file in ["ci-triage", "nightly-summary"] {
        let path = format!(
            "{}/../../catalog/items/automations/automation/{file}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let item: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let path = format!("/projects/{}/automations", f.project);
        let body = json!({"name": item["name"], "enabled": false, "flow": item["flow"]});
        let (status, saved) = f.api("POST", &path, Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{file}: {saved}");
    }
}
