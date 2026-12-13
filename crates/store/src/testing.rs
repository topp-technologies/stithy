//! Fresh, migrated stores for tests. SQLite runs in memory; Postgres is used when
//! `STITHY_TEST_DATABASE_URL` points at a server, with a new database per store.

use sqlx::{AssertSqlSafe, Connection};

use crate::Store;

/// Server URL (e.g. `postgres://postgres@127.0.0.1:5432/postgres`) to also test against.
pub const DATABASE_URL_ENV: &str = "STITHY_TEST_DATABASE_URL";

pub async fn sqlite() -> Store {
    let store = Store::connect("sqlite::memory:").await.unwrap();
    store.migrate().await.unwrap();
    store
}

/// A store in a new, empty Postgres database, or None without the env var.
pub async fn postgres() -> Option<Store> {
    let store = empty_postgres().await?;
    store.migrate().await.unwrap();
    Some(store)
}

async fn empty_postgres() -> Option<Store> {
    let url = std::env::var(DATABASE_URL_ENV).ok().filter(|u| !u.is_empty())?;
    let name = format!("stithy_test_{}", uuid::Uuid::new_v4().simple());
    let mut admin = sqlx::PgConnection::connect(&url)
        .await
        .unwrap_or_else(|e| panic!("{DATABASE_URL_ENV}: {e}"));
    sqlx::raw_sql(AssertSqlSafe(format!("CREATE DATABASE {name}")))
        .execute(&mut admin)
        .await
        .unwrap();
    admin.close().await.unwrap();
    Some(Store::connect(&with_database(&url, &name)).await.unwrap())
}

/// Postgres when configured, SQLite otherwise.
pub async fn store() -> Store {
    match postgres().await {
        Some(store) => store,
        None => sqlite().await,
    }
}

/// SQLite, plus Postgres when configured: tests run their body against each.
pub async fn stores() -> Vec<Store> {
    let mut stores = vec![sqlite().await];
    stores.extend(postgres().await);
    stores
}

/// Swaps the database name in a `postgres://user@host/db?params` URL.
fn with_database(url: &str, name: &str) -> String {
    let (base, query) = url.split_once('?').map_or((url, None), |(b, q)| (b, Some(q)));
    let authority_start = base.find("://").map_or(0, |i| i + 3);
    let base = match base[authority_start..].find('/') {
        Some(i) => &base[..authority_start + i],
        None => base,
    };
    match query {
        Some(q) => format!("{base}/{name}?{q}"),
        None => format!("{base}/{name}"),
    }
}

/// A user, a project and a task in it, for tests that need a task to hang things on.
pub async fn task(store: &Store) -> (stithy_core::ProjectId, stithy_core::TaskId) {
    use stithy_core::{Project, ProjectId, Task, TaskId, Username};

    let user = store
        .users()
        .create(
            &Username::parse(&format!("u{}", ProjectId::new().0.simple())).unwrap(),
            "h",
            false,
        )
        .await
        .unwrap();
    let project = Project {
        id: ProjectId::new(),
        owner_id: user.id,
        name: "p".into(),
        path: std::path::PathBuf::from("/p"),
        git_dir: std::path::PathBuf::from("/p/.git"),
        bare: false,
        default_branch: "main".into(),
        created_at: 0,
    };
    store.projects().create(&project).await.unwrap();
    let task = store
        .tasks()
        .create(&Task {
            id: TaskId::new(),
            project_id: project.id,
            workflow_id: None,
            assignee_id: None,
            number: 0,
            title: "t".into(),
            description: String::new(),
            labels: vec![],
            state: "backlog".into(),
            state_entered_at: 0,
            stage: None,
            position: 0.0,
            worktree_id: None,
            branch: None,
            source: "manual".into(),
            external_ref: None,
            links: vec![],
            question: None,
            parent_id: None,
            created_at: 0,
            updated_at: 0,
        })
        .await
        .unwrap();
    (project.id, task.id)
}

#[cfg(test)]
mod tests {
    use super::with_database;

    #[test]
    fn swaps_database_name() {
        assert_eq!(with_database("postgres://u@h:5/db", "x"), "postgres://u@h:5/x");
        assert_eq!(with_database("postgres://u@h", "x"), "postgres://u@h/x");
        assert_eq!(
            with_database("postgres://u:p@h/db?sslmode=disable", "x"),
            "postgres://u:p@h/x?sslmode=disable"
        );
    }
}
