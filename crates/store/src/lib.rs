//! Persistence layer. Queries are written in the SQL subset shared by SQLite and
//! Postgres (`$N` placeholders, BIGINT for timestamps and flags, TEXT ids) and run
//! through sqlx's `Any` driver, so the backend is chosen by the database URL.

mod acp_agents;
mod auth_sessions;
mod branch_watch;
mod command_authors;
mod commands;
mod emails;
mod flow_runs;
mod harness_learned;
mod held_stops;
mod holds;
mod imports;
mod library;
mod notifications;
mod outputs;
mod page_sites;
mod places;
mod plugin_collections;
mod plugin_data;
mod plugin_deliveries;
mod plugin_dev;
pub mod plugin_sql;
mod plugin_steps;
mod plugins;
mod pr_checks;
mod pr_comments;
mod prefs;
mod profiles;
mod projects;
mod push;
mod reviews;
mod rounds;
mod runners;
mod sessions;
mod snapshots;
mod tasks;
mod templates;
mod terminals;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod timed_fires;
mod uploads;
mod usage;
mod user_groups;
mod users;
mod waiting_needs;
mod workflows;

use std::str::FromStr;

use sqlx::any::{AnyConnectOptions, AnyPoolOptions};
use sqlx::{AnyPool, Executor};

pub use acp_agents::AcpAgents;
pub use auth_sessions::{AuthSession, AuthSessions};
pub use branch_watch::{BranchSeen, BranchWatch};
pub use command_authors::{CommandAuthor, CommandAuthors};
pub use commands::CommandRuns;
pub use emails::{Emails, QueuedEmail};
pub use flow_runs::{FlowRuns, RUNS_KEPT, StoredStep, TaskRun};
pub use harness_learned::HarnessLearned;
pub use held_stops::HeldStops;
pub use holds::{Hold, HoldAction, Holds};
pub use imports::{Failing, ImportedItem, Imports, Links, SyncedComments};
pub use library::Library;
pub use notifications::{Notifications, StoredNotification};
pub use outputs::Outputs;
pub use page_sites::{PageSite, PageSites};
pub use places::{PlaceEntry, Places};
pub use plugin_collections::PluginCollections;
pub use plugin_data::{MAX_ROWS as PLUGIN_MAX_ROWS, PluginData, PluginTx};
pub use plugin_deliveries::{Delivery, PluginDeliveries};
pub use plugin_dev::{PluginDevs, PluginTrials};
pub use plugin_steps::{PluginSteps, StoredPluginStep};
pub use plugins::{Plugins, Source as PluginSource};
pub use pr_checks::PrChecks;
pub use pr_comments::{PrComments, SyncedPrComments};
pub use prefs::Prefs;
pub use profiles::Profiles;
pub use projects::{Member, Members, Projects, Worktrees};
pub use push::{PushSubscription, PushSubscriptions};
pub use reviews::Reviews;
pub use rounds::Rounds;
pub use runners::{Runners, StoredRunner};
pub use sessions::Sessions;
pub use snapshots::Snapshots;
pub use tasks::{ProjectEvent, Tasks};
pub use templates::{Template, Templates};
pub use terminals::TaskTerminals;
pub use timed_fires::{TimedFires, TimedTask};
pub use uploads::{TaskAttachment, TaskAttachments, Upload, Uploads};
pub use usage::{Usage, UsageBy, UsageFilter, UsageRow, UsageSum};
pub use user_groups::{UserGroup, UserGroups};
pub use users::{UserWithHash, Users};
pub use waiting_needs::{WaitingNeed, WaitingNeeds};
pub use workflows::{StoredWorkflow, Workflows};

/// SQL for the workflow a task is in: its own, else the project's default.
/// `task` and `project` are the placeholders (`$2`) holding their ids.
pub(crate) fn task_workflow_sql(task: &str, project: &str) -> String {
    format!(
        "COALESCE((SELECT t.workflow_id FROM tasks t WHERE t.id = {task}), \
         (SELECT w.id FROM project_workflows w WHERE w.project_id = {project} AND w.is_default = 1))"
    )
}

/// ` AND workflow_id = <placeholder>` when filtering by a workflow.
pub(crate) fn workflow_filter(workflow: Option<stithy_core::WorkflowId>, placeholder: &str) -> String {
    match workflow {
        Some(_) => format!(" AND workflow_id = {placeholder}"),
        None => String::new(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Sqlite,
    Postgres,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("unsupported database url (expected sqlite:// or postgres://)")]
    UnsupportedUrl,
    #[error("record already exists")]
    Conflict,
    #[error("corrupt row: {0}")]
    Corrupt(String),
    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),
    #[error(transparent)]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error(
        "this database was made by a build from before the first release (its migrations were \
         folded into one schema since) and can't be upgraded: start with a new database"
    )]
    BeforeBaseline,
}

pub type Result<T, E = StoreError> = std::result::Result<T, E>;

#[derive(Clone)]
pub struct Store {
    pool: AnyPool,
    backend: Backend,
}

impl Store {
    pub async fn connect(url: &str) -> Result<Self> {
        sqlx::any::install_default_drivers();
        let backend = if url.starts_with("sqlite:") {
            Backend::Sqlite
        } else if url.starts_with("postgres:") || url.starts_with("postgresql:") {
            Backend::Postgres
        } else {
            return Err(StoreError::UnsupportedUrl);
        };

        let options = AnyConnectOptions::from_str(url)?;
        let mut pool_options = AnyPoolOptions::new();
        if backend == Backend::Sqlite {
            // An in-memory database exists per connection, so tests share one.
            if url.contains(":memory:") {
                pool_options = pool_options.max_connections(1);
            }
            pool_options = pool_options.after_connect(|conn, _meta| {
                Box::pin(async move {
                    conn.execute("PRAGMA foreign_keys = ON").await?;
                    conn.execute("PRAGMA busy_timeout = 5000").await?;
                    Ok(())
                })
            });
        }
        let pool = pool_options.connect_with(options).await?;
        if backend == Backend::Sqlite && !url.contains(":memory:") {
            pool.execute("PRAGMA journal_mode = WAL").await?;
        }
        Ok(Self { pool, backend })
    }

    /// A transaction that will write: see [`writing`].
    pub async fn writing(&self) -> Result<sqlx::Transaction<'static, sqlx::Any>> {
        writing(&self.pool).await
    }

    pub async fn migrate(&self) -> Result<()> {
        if self.made_before_baseline().await? {
            return Err(StoreError::BeforeBaseline);
        }
        match self.backend {
            Backend::Sqlite => sqlx::migrate!("./migrations/sqlite").run(&self.pool).await?,
            Backend::Postgres => sqlx::migrate!("./migrations/postgres").run(&self.pool).await?,
        }
        Ok(())
    }

    /// Whether sqlx recorded a first migration other than `0001_schema`: the
    /// database was made by a chain the schema replaced before the first
    /// release (`0001_auth` .., then `0001_baseline` ..), which sqlx would
    /// only report as "migration 2 was previously applied but is missing".
    async fn made_before_baseline(&self) -> Result<bool> {
        use sqlx::Row;
        let exists = match self.backend {
            Backend::Sqlite => {
                "SELECT COUNT(*) AS n FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations'"
            }
            Backend::Postgres => {
                "SELECT COUNT(*) AS n FROM pg_catalog.pg_tables \
                 WHERE schemaname = current_schema() AND tablename = '_sqlx_migrations'"
            }
        };
        if sqlx::query(exists)
            .fetch_one(&self.pool)
            .await?
            .try_get::<i64, _>("n")?
            == 0
        {
            return Ok(false);
        }
        let first: Option<String> = sqlx::query("SELECT description FROM _sqlx_migrations WHERE version = 1")
            .fetch_optional(&self.pool)
            .await?
            .map(|row| row.try_get("description"))
            .transpose()?;
        Ok(first.is_some_and(|d| d != "schema"))
    }

    pub fn backend(&self) -> Backend {
        self.backend
    }

    /// When the store last saw something happen (unix seconds): a sign-in in
    /// use, a session or task changed, a task event. `None` while empty. Never
    /// a future time a row merely holds, like a session's expiry.
    pub async fn newest_activity(&self) -> Result<Option<i64>> {
        use sqlx::Row;
        Ok(sqlx::query(
            "SELECT MAX(t) AS t FROM (\
               SELECT MAX(last_seen_at) AS t FROM auth_sessions \
               UNION ALL SELECT MAX(updated_at) AS t FROM agent_sessions \
               UNION ALL SELECT MAX(updated_at) AS t FROM tasks \
               UNION ALL SELECT MAX(created_at) AS t FROM task_events\
             ) AS activity",
        )
        .fetch_one(&self.pool)
        .await?
        .try_get::<Option<i64>, _>("t")?)
    }

    pub fn command_runs(&self) -> CommandRuns<'_> {
        CommandRuns::new(&self.pool)
    }

    pub fn task_terminals(&self) -> TaskTerminals<'_> {
        TaskTerminals::new(&self.pool)
    }

    pub fn flow_runs(&self) -> FlowRuns<'_> {
        FlowRuns::new(&self.pool)
    }

    pub fn command_authors(&self) -> CommandAuthors<'_> {
        CommandAuthors::new(&self.pool)
    }

    pub fn branch_watch(&self) -> BranchWatch<'_> {
        BranchWatch::new(&self.pool)
    }

    pub fn runners(&self) -> Runners<'_> {
        Runners::new(&self.pool)
    }

    pub fn acp_agents(&self) -> AcpAgents<'_> {
        AcpAgents::new(&self.pool)
    }

    pub fn harness_learned(&self) -> HarnessLearned<'_> {
        HarnessLearned::new(&self.pool)
    }

    pub fn held_stops(&self) -> HeldStops<'_> {
        HeldStops::new(&self.pool)
    }

    pub fn user_groups(&self) -> UserGroups<'_> {
        UserGroups::new(&self.pool)
    }

    pub fn notifications(&self) -> Notifications<'_> {
        Notifications::new(&self.pool)
    }

    pub fn waiting_needs(&self) -> WaitingNeeds<'_> {
        WaitingNeeds::new(&self.pool)
    }

    pub fn pr_checks(&self) -> PrChecks<'_> {
        PrChecks::new(&self.pool)
    }

    pub fn timed_fires(&self) -> TimedFires<'_> {
        TimedFires::new(&self.pool)
    }

    pub fn page_sites(&self) -> PageSites<'_> {
        PageSites::new(&self.pool)
    }

    pub fn plugins(&self) -> Plugins<'_> {
        Plugins::new(&self.pool)
    }

    pub fn places(&self) -> Places<'_> {
        Places::new(&self.pool)
    }

    pub fn outputs(&self) -> Outputs<'_> {
        Outputs::new(&self.pool)
    }

    pub fn workflows(&self) -> Workflows<'_> {
        Workflows::new(&self.pool)
    }

    pub fn snapshots(&self) -> Snapshots<'_> {
        Snapshots::new(&self.pool)
    }

    pub fn holds(&self) -> Holds<'_> {
        Holds::new(&self.pool)
    }

    pub fn usage(&self) -> Usage<'_> {
        Usage::new(&self.pool)
    }

    pub fn users(&self) -> Users<'_> {
        Users::new(&self.pool)
    }

    pub fn auth_sessions(&self) -> AuthSessions<'_> {
        AuthSessions::new(&self.pool)
    }

    pub fn projects(&self) -> Projects<'_> {
        Projects::new(&self.pool)
    }

    pub fn members(&self) -> Members<'_> {
        Members::new(&self.pool)
    }

    pub fn worktrees(&self) -> Worktrees<'_> {
        Worktrees::new(&self.pool)
    }

    pub fn sessions(&self) -> Sessions<'_> {
        Sessions::new(&self.pool)
    }

    pub fn tasks(&self) -> Tasks<'_> {
        Tasks::new(&self.pool)
    }

    pub fn emails(&self) -> Emails<'_> {
        Emails::new(&self.pool)
    }

    pub fn prefs(&self) -> Prefs<'_> {
        Prefs::new(&self.pool)
    }

    pub fn library(&self) -> Library<'_> {
        Library::new(&self.pool)
    }

    pub fn plugin_collections(&self) -> PluginCollections<'_> {
        PluginCollections::new(&self.pool)
    }

    pub fn plugin_devs(&self) -> PluginDevs<'_> {
        PluginDevs::new(&self.pool)
    }

    pub fn plugin_trials(&self) -> PluginTrials<'_> {
        PluginTrials::new(&self.pool)
    }

    pub fn templates(&self) -> Templates<'_> {
        Templates::new(&self.pool)
    }

    pub fn profiles(&self) -> Profiles<'_> {
        Profiles::new(&self.pool)
    }

    pub fn reviews(&self) -> Reviews<'_> {
        Reviews::new(&self.pool)
    }

    pub fn rounds(&self) -> Rounds<'_> {
        Rounds::new(&self.pool)
    }

    pub fn imports(&self) -> Imports<'_> {
        Imports::new(&self.pool)
    }

    pub fn pr_comments(&self) -> PrComments<'_> {
        PrComments::new(&self.pool)
    }

    pub fn links(&self) -> Links<'_> {
        Links::new(&self.pool)
    }

    pub fn push_subscriptions(&self) -> PushSubscriptions<'_> {
        PushSubscriptions::new(&self.pool)
    }

    pub fn uploads(&self) -> Uploads<'_> {
        Uploads::new(&self.pool)
    }

    pub fn task_attachments(&self) -> TaskAttachments<'_> {
        TaskAttachments::new(&self.pool)
    }

    pub async fn close(&self) {
        self.pool.close().await;
    }

    /// Rewrites every text value containing `needle`, in every table
    /// (Stithy's and plugins'), with what `rewrite` makes of it (`None`
    /// leaves it); all of it or nothing, in one transaction. How many
    /// values changed.
    pub async fn rewrite_texts(&self, needle: &str, mut rewrite: impl FnMut(&str) -> Option<String>) -> Result<usize> {
        use sqlx::Row;
        let columns = match self.backend {
            Backend::Sqlite => {
                "SELECT m.name AS t, p.name AS c FROM sqlite_master m, pragma_table_info(m.name) p \
                 WHERE m.type = 'table' AND m.name NOT LIKE 'sqlite_%' AND m.name <> '_sqlx_migrations' \
                 AND m.sql NOT LIKE 'CREATE VIRTUAL%' \
                 AND NOT EXISTS (SELECT 1 FROM sqlite_master v WHERE v.sql LIKE 'CREATE VIRTUAL%' \
                 AND substr(m.name, 1, length(v.name) + 1) = v.name || '_') \
                 AND (upper(p.type) LIKE '%TEXT%' OR upper(p.type) LIKE '%CHAR%' OR upper(p.type) LIKE '%CLOB%' \
                 OR upper(p.type) LIKE '%JSON%' OR p.type = '')"
            }
            Backend::Postgres => {
                "SELECT table_name::text AS t, column_name::text AS c FROM information_schema.columns \
                 WHERE table_schema = current_schema() AND table_name <> '_sqlx_migrations' \
                 AND table_name IN (SELECT table_name FROM information_schema.tables \
                 WHERE table_schema = current_schema() AND table_type = 'BASE TABLE') \
                 AND data_type IN ('text', 'character varying')"
            }
        };
        let mut tx = crate::writing(&self.pool).await?;
        let columns: Vec<(String, String)> = sqlx::query(columns)
            .fetch_all(&mut *tx)
            .await?
            .iter()
            .map(|r| Ok((r.try_get("t")?, r.try_get("c")?)))
            .collect::<Result<_>>()?;
        let pattern = format!(
            "%{}%",
            needle.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
        );
        let quote = |name: &str| format!("\"{}\"", name.replace('"', "\"\""));
        let mut changed = 0;
        for (table, column) in columns {
            let (t, c) = (quote(&table), quote(&column));
            // The names come from the database's own catalog, quoted.
            let texts: Vec<String> = sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT DISTINCT CAST({c} AS TEXT) AS v FROM {t} WHERE CAST({c} AS TEXT) LIKE $1 ESCAPE '\\'"
            )))
            .bind(&pattern)
            .fetch_all(&mut *tx)
            .await?
            .iter()
            .map(|r| r.try_get("v"))
            .collect::<std::result::Result<_, _>>()?;
            for old in texts {
                if let Some(new) = rewrite(&old) {
                    let done = sqlx::query(sqlx::AssertSqlSafe(format!("UPDATE {t} SET {c} = $1 WHERE {c} = $2")))
                        .bind(&new)
                        .bind(&old)
                        .execute(&mut *tx)
                        .await?;
                    changed += done.rows_affected() as usize;
                }
            }
        }
        tx.commit().await?;
        Ok(changed)
    }
}

pub(crate) fn map_unique(err: sqlx::Error) -> StoreError {
    match &err {
        sqlx::Error::Database(db) if db.is_unique_violation() => StoreError::Conflict,
        _ => StoreError::Sqlx(err),
    }
}

/// Runs an insert that numbers its row `MAX(..) + 1` and ends in `ON CONFLICT DO NOTHING`
/// on that unique key. Concurrent inserts on Postgres can pick the same number; the
/// loser inserts nothing and tries again with the next one.
pub(crate) async fn insert_numbered<F, Fut>(mut insert: F) -> Result<()>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<sqlx::any::AnyQueryResult, sqlx::Error>>,
{
    for _ in 0..50 {
        if insert().await?.rows_affected() > 0 {
            return Ok(());
        }
    }
    Err(StoreError::Conflict)
}

pub(crate) fn parse_uuid(raw: &str) -> Result<uuid::Uuid> {
    uuid::Uuid::parse_str(raw).map_err(|e| StoreError::Corrupt(format!("bad uuid {raw:?}: {e}")))
}

/// A transaction that will write. On SQLite it takes the write lock at
/// once, waiting out another writer within the busy timeout; begun the
/// usual way, one that reads first can't become a writer once another wrote
/// meanwhile, and fails at once with "database is locked".
pub(crate) async fn writing(pool: &AnyPool) -> Result<sqlx::Transaction<'static, sqlx::Any>> {
    let tx = if pool.connect_options().database_url.scheme() == "sqlite" {
        pool.begin_with("BEGIN IMMEDIATE").await?
    } else {
        pool.begin().await?
    };
    Ok(tx)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use sqlx::Row;

    use crate::{Store, testing};

    fn migration_names(backend: &str) -> BTreeSet<String> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("migrations")
            .join(backend);
        std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }

    #[tokio::test]
    async fn newest_activity_is_the_latest_thing_that_happened() {
        for store in testing::stores().await {
            assert_eq!(store.newest_activity().await.unwrap(), None);
            testing::task(&store).await;
            assert!(store.newest_activity().await.unwrap().is_some());

            // A sign-in seen later counts; its expiry, far ahead, doesn't.
            let user = store.users().list().await.unwrap().remove(0);
            let seen = stithy_core::now_unix() + 3_600;
            store
                .auth_sessions()
                .create(
                    &crate::AuthSession {
                        token_hash: "h".into(),
                        user_id: user.id,
                        csrf_token: "c".into(),
                        created_at: seen,
                        last_seen_at: seen,
                        expires_at: seen + 30 * 86_400,
                        remember: true,
                    },
                    None,
                )
                .await
                .unwrap();
            assert_eq!(store.newest_activity().await.unwrap(), Some(seen));
        }
    }

    #[test]
    fn every_migration_exists_for_both_backends() {
        assert_eq!(migration_names("sqlite"), migration_names("postgres"));
    }

    /// (table, column) pairs and index names a baseline's `CREATE TABLE` and
    /// `CREATE [UNIQUE] INDEX` statements declare, read from the SQL text.
    fn declared(backend: &str) -> (BTreeSet<(String, String)>, BTreeSet<String>) {
        // The whole chain, in order.
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("migrations")
            .join(backend);
        let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
        files.sort();
        let sql: String = files
            .iter()
            .map(|f| std::fs::read_to_string(f).unwrap())
            .collect::<Vec<_>>()
            .join("\n")
            .lines()
            .map(|line| line.split_once("--").map_or(line, |(code, _)| code))
            .collect::<Vec<_>>()
            .join("\n");
        let (mut columns, mut indexes) = (BTreeSet::new(), BTreeSet::new());
        for statement in sql.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let words: Vec<&str> = statement.split_whitespace().collect();
            // Full-text search differs by backend on purpose: an FTS5 table
            // in SQLite, a GIN index in Postgres.
            if statement.contains("USING GIN") || statement.starts_with("CREATE VIRTUAL TABLE") {
                continue;
            }
            match words.as_slice() {
                ["CREATE", "TABLE", table, ..] => {
                    let table = table.trim_end_matches('(');
                    let body = &statement[statement.find('(').unwrap() + 1..statement.rfind(')').unwrap()];
                    // Split on the commas outside parentheses: one column or constraint each.
                    let (mut depth, mut start) = (0, 0);
                    let mut items = Vec::new();
                    for (i, c) in body.char_indices() {
                        match c {
                            '(' => depth += 1,
                            ')' => depth -= 1,
                            ',' if depth == 0 => {
                                items.push(&body[start..i]);
                                start = i + 1;
                            }
                            _ => {}
                        }
                    }
                    items.push(&body[start..]);
                    for item in items {
                        let name = item.split_whitespace().next().unwrap();
                        if !["PRIMARY", "UNIQUE", "FOREIGN", "CHECK", "CONSTRAINT"].contains(&name) {
                            columns.insert((table.to_owned(), name.to_owned()));
                        }
                    }
                }
                ["ALTER", "TABLE", table, "ADD", "COLUMN", column, ..] => {
                    columns.insert(((*table).to_owned(), (*column).to_owned()));
                }
                ["ALTER", "TABLE", from, "RENAME", "TO", to] => {
                    let moved: Vec<_> = columns.iter().filter(|(t, _)| t == from).cloned().collect();
                    for (t, c) in moved {
                        columns.remove(&(t, c.clone()));
                        columns.insert(((*to).to_owned(), c));
                    }
                }
                ["ALTER", "TABLE", table, "DROP", "COLUMN", column] => {
                    columns.remove(&((*table).to_owned(), (*column).to_owned()));
                }
                ["CREATE", "INDEX", name, ..] | ["CREATE", "UNIQUE", "INDEX", name, ..] => {
                    indexes.insert((*name).to_owned());
                }
                ["DROP", "INDEX", name] => {
                    indexes.remove(*name);
                }
                ["DROP", "TABLE", table] => {
                    columns.retain(|(t, _)| t != table);
                }
                // Data moved between tables, or rewritten in place.
                ["INSERT", "INTO", ..] | ["UPDATE", ..] | ["DELETE", "FROM", ..] => {}
                other => panic!("{backend} baseline: unexpected statement {:?}", other.join(" ")),
            }
        }
        (columns, indexes)
    }

    #[tokio::test]
    async fn texts_are_rewritten_in_every_table_or_none() {
        for store in testing::stores().await {
            for sql in [
                "CREATE TABLE p_test__notes (id BIGINT PRIMARY KEY, body TEXT, n BIGINT)",
                "INSERT INTO p_test__notes VALUES (1, 'has SEAL.a', 1), (2, 'has SEAL.a', 2), (3, 'nothing', 3), (4, '50%_SEAL', 4)",
                "INSERT INTO acp_agents (slug, name, command, args, files, created_at) \
                 VALUES ('a', 'A', 'SEAL.b', '[]', '[]', 0)",
            ] {
                sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
                    .execute(&store.pool)
                    .await
                    .unwrap();
            }
            // A plugin's word search: its shadow tables are FTS5's, not to be touched.
            if store.backend == crate::Backend::Sqlite {
                sqlx::raw_sql(
                    "CREATE VIRTUAL TABLE p_test__notes_fts USING fts5(body, content='p_test__notes', content_rowid='id'); \
                     INSERT INTO p_test__notes_fts(p_test__notes_fts) VALUES ('rebuild')",
                )
                .execute(&store.pool)
                .await
                .unwrap();
            }
            let changed = store
                .rewrite_texts("SEAL.", |old| Some(old.replace("SEAL.", "NEW.")))
                .await
                .unwrap();
            assert_eq!(changed, 3, "{:?}", store.backend);
            let texts = |sql: &'static str| {
                let pool = store.pool.clone();
                async move {
                    use sqlx::Row;
                    sqlx::query(sql)
                        .fetch_all(&pool)
                        .await
                        .unwrap()
                        .iter()
                        .map(|r| r.get::<String, _>(0))
                        .collect::<Vec<_>>()
                }
            };
            assert_eq!(
                texts("SELECT body FROM p_test__notes ORDER BY id").await,
                ["has NEW.a", "has NEW.a", "nothing", "50%_SEAL"]
            );
            assert_eq!(texts("SELECT command FROM acp_agents").await, ["NEW.b"]);
            // A needle with LIKE's wildcards is taken as it is.
            assert_eq!(store.rewrite_texts("0%_", |_| Some("x".into())).await.unwrap(), 1);
        }
    }

    #[tokio::test]
    async fn baselines_have_the_same_tables_and_columns() {
        let (lite_columns, lite_indexes) = declared("sqlite");
        let (pg_columns, pg_indexes) = declared("postgres");
        assert_eq!(lite_columns, pg_columns);
        assert_eq!(lite_indexes, pg_indexes);

        // The reading of the SQL is what SQLite makes of it.
        let sqlite = testing::sqlite().await;
        let made = columns(
            &sqlite,
            "SELECT m.name AS t, p.name AS c FROM sqlite_master m JOIN pragma_table_info(m.name) p \
             WHERE m.type = 'table' AND m.name NOT LIKE 'sqlite_%' AND m.name NOT LIKE '_sqlx%'",
        )
        .await;
        assert_eq!(made, lite_columns);
        let made_indexes: BTreeSet<String> =
            sqlx::query("SELECT name FROM sqlite_master WHERE type = 'index' AND name NOT LIKE 'sqlite_%'")
                .fetch_all(&sqlite.pool)
                .await
                .unwrap()
                .iter()
                .map(|r| r.get("name"))
                .collect();
        assert_eq!(made_indexes, lite_indexes);
    }

    #[tokio::test]
    async fn a_database_from_before_the_baseline_is_refused() {
        for store in testing::stores().await {
            // Migrating again is a no-op.
            store.migrate().await.unwrap();
            // What a folded chain left in sqlx's table: its first migration was `0001_baseline`.
            sqlx::query("UPDATE _sqlx_migrations SET description = 'baseline' WHERE version = 1")
                .execute(&store.pool)
                .await
                .unwrap();
            let err = store.migrate().await.unwrap_err();
            assert!(matches!(err, crate::StoreError::BeforeBaseline), "{err}");
        }
    }

    /// (table, column) pairs after all migrations.
    async fn columns(store: &Store, sql: &'static str) -> BTreeSet<(String, String)> {
        sqlx::query(sql)
            .fetch_all(&store.pool)
            .await
            .unwrap()
            .iter()
            .map(|r| (r.get("t"), r.get("c")))
            .collect()
    }

    #[tokio::test]
    async fn backends_end_up_with_the_same_schema() {
        let Some(pg) = testing::postgres().await else { return };
        let sqlite = testing::sqlite().await;
        let lite = columns(
            &sqlite,
            "SELECT m.name AS t, p.name AS c FROM sqlite_master m JOIN pragma_table_info(m.name) p \
             WHERE m.type = 'table' AND m.name NOT LIKE 'sqlite_%' AND m.name NOT LIKE '_sqlx%'",
        )
        .await;
        let pg = columns(
            &pg,
            "SELECT table_name::text AS t, column_name::text AS c FROM information_schema.columns \
             WHERE table_schema = 'public' AND table_name NOT LIKE '_sqlx%'",
        )
        .await;
        assert!(!lite.is_empty());
        assert_eq!(lite, pg);
    }
}
