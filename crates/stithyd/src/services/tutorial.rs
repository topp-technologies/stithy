//! The tutorial: an example project (a small to-do web app with a bug, and a
//! board of tasks for the demo agent), and the facts the tour checks to see
//! which of its steps the user has done.

use std::path::{Path, PathBuf};

use serde::Serialize;
use stithy_core::{AgentSpec, HarnessId, Project, ProjectId, SessionId, TaskId, Workflow};
use stithy_store::Store;
use ts_rs::TS;

use super::{LibraryInput, ServiceError, ServiceResult};

/// The example project's files.
pub const TEMPLATE: &[(&str, &str)] = &[
    ("index.html", include_str!("../../tutorial/index.html")),
    ("app.js", include_str!("../../tutorial/app.js")),
    ("todo.js", include_str!("../../tutorial/todo.js")),
    ("style.css", include_str!("../../tutorial/style.css")),
    ("test/todo.test.js", include_str!("../../tutorial/test/todo.test.js")),
    ("package.json", include_str!("../../tutorial/package.json")),
    ("README.md", include_str!("../../tutorial/README.md")),
    ("AGENTS.md", include_str!("../../tutorial/AGENTS.md")),
    ("CLAUDE.md", include_str!("../../tutorial/CLAUDE.md")),
];

/// The example project's tasks, in board order. The demo agent knows them by
/// their titles.
pub const TASKS: &[(&str, &str)] = &[
    (
        "Fix the item counter",
        "The counter under the list says how many items are left, but it counts the items that are done too. \
         It should count only the ones still to do.\n\n`node --test` has a test for it, which fails until it's fixed.",
    ),
    (
        "Add filters: All, Active, Done",
        "Three buttons above the list to show all items, only the ones still to do, or only the done ones.",
    ),
    (
        "Add a Clear done button",
        "A button next to the counter that removes every item that is done.",
    ),
    (
        "Dark mode and print styles",
        "Darker colours when the system is in dark mode (`dark.css`), and a clean printout of the list \
         (`print.css`). `index.html` links both already.",
    ),
];

/// The workflow the tutorial starts with, run by the demo agent.
pub fn workflow() -> Workflow {
    Workflow::plan_build_review().with_harness(HarnessId::DEMO)
}

/// The reviewer the "Build ⇄ Review" preset starts, as the demo agent: in the
/// example project it stands in for a global agent of the same name.
pub fn reviewer() -> LibraryInput {
    let spec = serde_json::json!({
        "description": "Reviews the builder's changes and comments on lines (the tutorial's demo agent).",
        "harness": "demo",
        "access": "read_only",
        "instructions": "Review the changes against the task. Comment on specific lines; approve when it's ready.",
    });
    LibraryInput {
        name: "code-reviewer".into(),
        spec: serde_json::from_value::<AgentSpec>(spec).expect("a valid agent"),
    }
}

/// A free folder for the example project of `username` in `base`: the
/// config's `tutorial_dir`, else `$XDG_DATA_HOME/stithy/tutorial`.
pub fn folder(base: Option<&Path>, username: &str) -> ServiceResult<PathBuf> {
    let base = base.ok_or_else(|| {
        ServiceError::Invalid(
            "there is no folder for the example project: set tutorial_dir in the config, or HOME".into(),
        )
    })?;
    let name: String = username
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' })
        .collect();
    (1..100)
        .map(|n| match n {
            1 => base.join(format!("stithy-tutorial-{name}")),
            n => base.join(format!("stithy-tutorial-{name}-{n}")),
        })
        .find(|p| !p.exists())
        .ok_or_else(|| ServiceError::Conflict("too many example projects; delete some first".into()))
}

/// Writes the example project into `dir` (new) as a git repository with one commit.
pub async fn write_example(dir: &Path) -> ServiceResult<()> {
    for (name, text) in TEMPLATE {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| ServiceError::Invalid(format!("can't create {}: {e}", parent.display())))?;
        }
        tokio::fs::write(&path, text)
            .await
            .map_err(|e| ServiceError::Invalid(format!("can't write {}: {e}", path.display())))?;
    }
    let init = stithy_git::command(dir)
        .args(["init", "-q", "-b", "main"])
        .output()
        .await
        .map_err(|e| ServiceError::Internal(e.into()))?;
    if !init.status.success() {
        return Err(ServiceError::Internal(anyhow::anyhow!(
            "git init: {}",
            String::from_utf8_lossy(&init.stderr)
        )));
    }
    // Without a name and email on the server, the example's commits would fail and the tour's
    // dialogs would warn about it: the example gets its own, for its repository only.
    if !stithy_git::has_identity(dir).await {
        for (key, value) in [
            ("user.name", "Stithy tutorial"),
            ("user.email", "tutorial@stithy.invalid"),
        ] {
            stithy_git::command(dir)
                .args(["config", key, value])
                .output()
                .await
                .map_err(|e| ServiceError::Internal(e.into()))?;
        }
    }
    stithy_git::merge::commit_all(dir, "The example project of Stithy's tutorial").await?;
    Ok(())
}

/// Deletes the example project's folder, which Stithy made. The agents were
/// just stopped: what they ran (the tests) may still be writing there for a
/// moment, so a folder that filled up again is removed again.
pub async fn remove_folder(project: &Project) -> ServiceResult<()> {
    let mut attempt = 0;
    loop {
        match tokio::fs::remove_dir_all(&project.path).await {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::DirectoryNotEmpty && attempt < 10 => {
                attempt += 1;
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            }
            Err(e) => return Err(ServiceError::Internal(e.into())),
        }
    }
}

/// What the user has done in the example project, for the tour's steps.
#[derive(Debug, Default, Serialize, TS)]
pub struct TutorialFacts {
    /// The example tasks by title, with their state.
    pub tasks: Vec<TaskFact>,
    /// Line comments written by the user.
    pub user_comments: u32,
    /// The user's comments sent to an agent, and those whose code changed since.
    pub comments_sent: u32,
    pub comments_changed: u32,
}

#[derive(Debug, Serialize, TS)]
pub struct TaskFact {
    pub id: TaskId,
    pub title: String,
    pub state: String,
    /// Its newest session.
    pub session: Option<SessionId>,
}

pub async fn facts(store: &Store, project: ProjectId) -> ServiceResult<TutorialFacts> {
    let mut facts = TutorialFacts::default();
    let mut sessions = store.sessions().list_for_project(project).await?;
    sessions.sort_by_key(|s| s.created_at);
    for task in store.tasks().list_for_project(project).await? {
        facts.tasks.push(TaskFact {
            id: task.id,
            session: sessions.iter().rev().find(|s| s.task_id == Some(task.id)).map(|s| s.id),
            title: task.title,
            state: task.state,
        });
    }
    for worktree in store.worktrees().list_for_project(project).await? {
        for comment in store.reviews().list_for_worktree(worktree.id).await? {
            if comment.author_session_id.is_none() {
                facts.user_comments += 1;
                facts.comments_sent += u32::from(comment.sent_at.is_some());
                facts.comments_changed += u32::from(comment.code_changed_at.is_some());
            }
        }
    }
    Ok(facts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_a_free_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let first = folder(Some(tmp.path()), "ada lovelace").unwrap();
        assert_eq!(first, tmp.path().join("stithy-tutorial-ada-lovelace"));
        std::fs::create_dir(&first).unwrap();
        assert_eq!(
            folder(Some(tmp.path()), "ada lovelace").unwrap(),
            tmp.path().join("stithy-tutorial-ada-lovelace-2")
        );
        assert!(folder(None, "ada").is_err());
    }

    #[tokio::test]
    async fn the_example_is_a_repository_with_one_commit() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("example");
        write_example(&dir).await.unwrap();
        assert!(dir.join("test/todo.test.js").exists());
        let log = stithy_git::command(&dir)
            .args(["log", "--oneline"])
            .output()
            .await
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&log.stdout).lines().count(), 1);
        let status = stithy_git::status(&dir).await.unwrap();
        assert_eq!((status.changed, status.untracked), (0, 0));
        // Every task's title is one the demo agent knows.
        for (title, _) in TASKS {
            assert!(crate::demo_agent::knows(title), "{title}");
        }
        workflow().validate().unwrap();
        assert_eq!(reviewer().spec.harness, HarnessId::DEMO);
    }
}
