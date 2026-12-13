//! A plugin's data in the server's own database, on SQLite or
//! PostgreSQL alike: the tables its manifest declares (made and grown from
//! the description, found and changed through JSON, searched by words) and
//! the SQL it sends ([`crate::plugin_sql`]). Every one of its tables is
//! `p_<plugin>__<name>`; nothing else is reachable.

use serde_json::{Map, Value};
use sqlx::any::{AnyArguments, AnyRow};
use sqlx::query::Query;
use sqlx::{Any, AnyPool, AssertSqlSafe, Row as _, ValueRef as _};
use stithy_core::plugin::{ColumnType, TableSpec, plugin_table};

use crate::plugin_sql;
use crate::{Backend, Result, Store};

/// The most rows one find or search returns.
pub const MAX_ROWS: i64 = 1000;
const DEFAULT_ROWS: i64 = 100;

pub struct PluginData<'a> {
    store: &'a Store,
}

impl Store {
    pub fn plugin_data(&self) -> PluginData<'_> {
        PluginData { store: self }
    }
}

/// One call's way into the database: a transaction once the plugin began
/// one, else each statement on its own. Dropped without a commit, the
/// transaction is rolled back.
#[derive(Default)]
pub struct PluginTx(Option<sqlx::Transaction<'static, Any>>);

impl PluginTx {
    pub fn open(&self) -> bool {
        self.0.is_some()
    }
}

/// A value bound to a statement.
#[derive(Debug, Clone)]
enum Bind {
    Null(ColumnType),
    Text(String),
    Int(i64),
    Real(f64),
    Bool(bool),
    Bytes(Vec<u8>),
}

type AnyQuery<'q> = Query<'q, Any, AnyArguments>;

impl Bind {
    fn onto(self, q: AnyQuery<'_>) -> AnyQuery<'_> {
        match self {
            Bind::Null(ColumnType::Int | ColumnType::Bool) => q.bind(None::<i64>),
            Bind::Null(ColumnType::Real) => q.bind(None::<f64>),
            Bind::Null(ColumnType::Bytes) => q.bind(None::<Vec<u8>>),
            Bind::Null(ColumnType::Text | ColumnType::Json) => q.bind(None::<String>),
            Bind::Text(s) => q.bind(s),
            Bind::Int(i) => q.bind(i),
            Bind::Real(f) => q.bind(f),
            Bind::Bool(b) => q.bind(b),
            Bind::Bytes(b) => q.bind(b),
        }
    }

    /// A raw SQL parameter, typed by its JSON.
    fn of_json(value: &Value) -> Bind {
        match value {
            Value::Null => Bind::Null(ColumnType::Text),
            Value::Bool(b) => Bind::Bool(*b),
            Value::Number(n) => match n.as_i64() {
                Some(i) => Bind::Int(i),
                None => Bind::Real(n.as_f64().unwrap_or_default()),
            },
            Value::String(s) => Bind::Text(s.clone()),
            other => Bind::Text(other.to_string()),
        }
    }

    /// A value for a column of `ty`.
    fn for_column(column: &str, ty: ColumnType, value: &Value) -> std::result::Result<Bind, String> {
        let wrong = || format!("“{column}” holds {}, not {value}", type_words(ty));
        Ok(match (ty, value) {
            (_, Value::Null) => Bind::Null(ty),
            (ColumnType::Text, Value::String(s)) => Bind::Text(s.clone()),
            (ColumnType::Int, Value::Number(n)) => Bind::Int(n.as_i64().ok_or_else(wrong)?),
            (ColumnType::Real, Value::Number(n)) => Bind::Real(n.as_f64().ok_or_else(wrong)?),
            (ColumnType::Bool, Value::Bool(b)) => Bind::Int(i64::from(*b)),
            (ColumnType::Json, v) => Bind::Text(v.to_string()),
            (ColumnType::Bytes, Value::String(s)) => {
                use base64::Engine as _;
                Bind::Bytes(
                    base64::engine::general_purpose::STANDARD
                        .decode(s)
                        .map_err(|_| format!("“{column}” holds bytes, as base64"))?,
                )
            }
            _ => return Err(wrong()),
        })
    }
}

fn type_words(ty: ColumnType) -> &'static str {
    match ty {
        ColumnType::Text => "text",
        ColumnType::Int => "an integer",
        ColumnType::Real => "a number",
        ColumnType::Bool => "true or false",
        ColumnType::Json => "JSON",
        ColumnType::Bytes => "bytes",
    }
}

fn sql_type(backend: Backend, ty: ColumnType) -> &'static str {
    match (backend, ty) {
        (_, ColumnType::Text | ColumnType::Json) => "TEXT",
        (Backend::Sqlite, ColumnType::Int | ColumnType::Bool) => "INTEGER",
        (Backend::Postgres, ColumnType::Int | ColumnType::Bool) => "BIGINT",
        (Backend::Sqlite, ColumnType::Real) => "REAL",
        (Backend::Postgres, ColumnType::Real) => "DOUBLE PRECISION",
        (Backend::Sqlite, ColumnType::Bytes) => "BLOB",
        (Backend::Postgres, ColumnType::Bytes) => "BYTEA",
    }
}

/// A short stable hash, for index names that fit PostgreSQL's 63 bytes.
fn short_hash(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{:012x}", hash & 0xffff_ffff_ffff)
}

fn index_name(plugin: &str, table: &str, unique: bool, columns: &[String]) -> String {
    let key = format!("{table}|{unique}|{}", columns.join(","));
    plugin_table(plugin, &format!("ix_{}", short_hash(&key)))
}

/// `LIKE` pattern for a plugin's tables, `_` escaped.
fn like_prefix(plugin: &str) -> String {
    format!("{}%", plugin_table(plugin, "").replace('_', "\\_"))
}

/// The words of a search, at most 20, letters and digits only.
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .take(20)
        .collect()
}

/// Builds a statement's text and its values together.
#[derive(Default)]
struct Sql {
    text: String,
    binds: Vec<Bind>,
}

impl Sql {
    fn push(&mut self, s: &str) {
        self.text.push_str(s);
    }

    fn bind(&mut self, b: Bind) {
        self.binds.push(b);
        self.text.push_str(&format!("${}", self.binds.len()));
    }
}

fn column_type(table: &TableSpec, column: &str) -> std::result::Result<ColumnType, String> {
    if column == "id" {
        return Ok(ColumnType::Text);
    }
    table
        .columns
        .get(column)
        .copied()
        .ok_or_else(|| format!("the table “{}” has no column “{column}”", table.name))
}

/// Adds ` WHERE …` for a filter: `{"col": value}` or `{"col": {"<": 3,
/// "in": [..], "like": "a%", "null": true}}`, all of them together.
fn push_where(
    sql: &mut Sql,
    table: &TableSpec,
    filter: Option<&Value>,
    qualify: &str,
    first: bool,
) -> std::result::Result<(), String> {
    let Some(filter) = filter.filter(|f| !f.is_null()) else {
        return Ok(());
    };
    let Value::Object(fields) = filter else {
        return Err("a filter is an object of columns".into());
    };
    let mut joiner = if first { " WHERE " } else { " AND " };
    for (column, test) in fields {
        let ty = column_type(table, column)?;
        let tests: Vec<(String, &Value)> = match test {
            Value::Object(ops) => ops.iter().map(|(op, v)| (op.clone(), v)).collect(),
            v => vec![("=".to_owned(), v)],
        };
        for (op, value) in tests {
            sql.push(joiner);
            joiner = " AND ";
            let col = format!("{qualify}{column}");
            match op.as_str() {
                "null" => {
                    let null = value.as_bool().ok_or("“null” is true or false")?;
                    sql.push(&format!("{col} IS {}NULL", if null { "" } else { "NOT " }));
                }
                "=" | "!=" | "<" | "<=" | ">" | ">=" if value.is_null() => {
                    return Err(format!("compare “{column}” with null by {{\"null\": true}}"));
                }
                "=" | "!=" | "<" | "<=" | ">" | ">=" => {
                    let sql_op = if op == "!=" { "<>" } else { op.as_str() };
                    sql.push(&format!("{col} {sql_op} "));
                    sql.bind(Bind::for_column(column, ty, value)?);
                }
                "like" => {
                    if ty != ColumnType::Text {
                        return Err(format!("only text is matched with like (“{column}”)"));
                    }
                    sql.push(&format!("{col} LIKE "));
                    sql.bind(Bind::for_column(column, ty, value)?);
                }
                "in" | "not_in" => {
                    let list = value.as_array().ok_or_else(|| format!("“{op}” takes a list"))?;
                    if list.is_empty() {
                        sql.push(if op == "in" { "1 = 0" } else { "1 = 1" });
                        continue;
                    }
                    sql.push(&format!("{col} {}IN (", if op == "in" { "" } else { "NOT " }));
                    for (i, v) in list.iter().enumerate() {
                        if i > 0 {
                            sql.push(", ");
                        }
                        sql.bind(Bind::for_column(column, ty, v)?);
                    }
                    sql.push(")");
                }
                other => {
                    return Err(format!(
                        "“{other}” isn't a test (=, !=, <, <=, >, >=, in, not_in, like, null)"
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Adds ` ORDER BY … LIMIT … OFFSET …` from `order` (`["created", "-score"]`),
/// `limit` and `offset`.
fn push_order(
    sql: &mut Sql,
    table: &TableSpec,
    query: &Value,
    qualify: &str,
    ranked: Option<&str>,
) -> std::result::Result<(), String> {
    let mut order = Vec::new();
    if let Some(rank) = ranked {
        order.push(rank.to_owned());
    }
    if let Some(list) = query.get("order") {
        let list = list
            .as_array()
            .ok_or("“order” is a list of columns, “-” first for the highest first")?;
        for item in list {
            let item = item.as_str().ok_or("“order” is a list of column names")?;
            let (column, desc) = item.strip_prefix('-').map_or((item, false), |c| (c, true));
            column_type(table, column)?;
            order.push(format!("{qualify}{column}{}", if desc { " DESC" } else { "" }));
        }
    }
    order.push(format!("{qualify}id"));
    let limit = query.get("limit").and_then(Value::as_i64).unwrap_or(DEFAULT_ROWS);
    let offset = query.get("offset").and_then(Value::as_i64).unwrap_or(0);
    if !(1..=MAX_ROWS).contains(&limit) || offset < 0 {
        return Err(format!("“limit” is 1 to {MAX_ROWS}, “offset” 0 or more"));
    }
    sql.push(&format!(" ORDER BY {} LIMIT {limit} OFFSET {offset}", order.join(", ")));
    Ok(())
}

fn select_list(table: &TableSpec, qualify: &str) -> String {
    std::iter::once("id")
        .chain(table.columns.keys().map(String::as_str))
        .map(|c| format!("{qualify}{c}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A row's value as JSON, as its column holds it (`ty`), or as it comes
/// when the column is the plugin's own SQL's.
fn value_json(row: &AnyRow, index: usize, ty: Option<ColumnType>) -> Value {
    use base64::Engine as _;
    use sqlx::any::AnyTypeInfoKind as K;

    let Ok(raw) = row.try_get_raw(index) else {
        return Value::Null;
    };
    if raw.is_null() {
        return Value::Null;
    }
    let kind = raw.type_info().kind();
    let int = |i: i64| match ty {
        Some(ColumnType::Bool) => Value::Bool(i != 0),
        _ => Value::from(i),
    };
    match kind {
        K::Null => Value::Null,
        K::Bool => row.try_get::<bool, _>(index).map_or(Value::Null, Value::Bool),
        K::SmallInt | K::Integer | K::BigInt => row.try_get::<i64, _>(index).map_or(Value::Null, int),
        K::Real | K::Double => row.try_get::<f64, _>(index).map_or(Value::Null, Value::from),
        K::Text => row
            .try_get::<String, _>(index)
            .map_or(Value::Null, |s| text_json(&s, ty)),
        K::Blob => row.try_get::<Vec<u8>, _>(index).map_or(Value::Null, |b| {
            Value::String(base64::engine::general_purpose::STANDARD.encode(b))
        }),
    }
}

fn text_json(s: &str, ty: Option<ColumnType>) -> Value {
    match ty {
        Some(ColumnType::Json) => serde_json::from_str(s).unwrap_or_else(|_| Value::String(s.to_owned())),
        _ => Value::String(s.to_owned()),
    }
}

fn declared_row(table: &TableSpec, row: &AnyRow) -> Value {
    let mut out = Map::new();
    out.insert("id".into(), value_json(row, 0, Some(ColumnType::Text)));
    for (i, (column, ty)) in table.columns.iter().enumerate() {
        out.insert(column.clone(), value_json(row, i + 1, Some(*ty)));
    }
    Value::Object(out)
}

fn sql_row(row: &AnyRow) -> Value {
    use sqlx::Column as _;

    let mut out = Map::new();
    for (i, column) in row.columns().iter().enumerate() {
        out.insert(column.name().to_owned(), value_json(row, i, None));
    }
    Value::Object(out)
}

/// A database error in words a plugin's author can act on.
fn words_of(error: &sqlx::Error) -> String {
    match error {
        sqlx::Error::Database(e) if e.is_unique_violation() => {
            "a row with the same value in a unique column is already there".to_owned()
        }
        sqlx::Error::Database(e) => e.message().to_owned(),
        other => other.to_string(),
    }
}

impl PluginData<'_> {
    fn pool(&self) -> &AnyPool {
        &self.store.pool
    }

    pub fn backend(&self) -> Backend {
        self.store.backend
    }

    /// A transaction that will write: on SQLite it takes the write lock at
    /// once, waiting out another writer (one that reads first can't become a
    /// writer then: "database is locked", past the busy timeout).
    async fn writing(&self) -> std::result::Result<sqlx::Transaction<'static, sqlx::Any>, String> {
        let tx = match self.backend() {
            Backend::Sqlite => self.pool().begin_with("BEGIN IMMEDIATE").await,
            Backend::Postgres => self.pool().begin().await,
        };
        tx.map_err(|e| words_of(&e))
    }

    async fn rows(&self, tx: &mut PluginTx, sql: Sql) -> std::result::Result<Vec<AnyRow>, sqlx::Error> {
        let mut q = sqlx::query(AssertSqlSafe(sql.text));
        for b in sql.binds {
            q = b.onto(q);
        }
        match &mut tx.0 {
            Some(t) => q.fetch_all(&mut **t).await,
            None => q.fetch_all(self.pool()).await,
        }
    }

    async fn run(&self, tx: &mut PluginTx, sql: Sql) -> std::result::Result<u64, sqlx::Error> {
        let mut q = sqlx::query(AssertSqlSafe(sql.text));
        for b in sql.binds {
            q = b.onto(q);
        }
        let done = match &mut tx.0 {
            Some(t) => q.execute(&mut **t).await?,
            None => q.execute(self.pool()).await?,
        };
        Ok(done.rows_affected())
    }

    /// Begins a transaction for the rest of the call (or until it commits).
    pub async fn begin(&self, tx: &mut PluginTx) -> std::result::Result<(), String> {
        if tx.0.is_some() {
            return Err("a transaction is already open".into());
        }
        tx.0 = Some(self.writing().await?);
        Ok(())
    }

    pub async fn commit(&self, tx: &mut PluginTx) -> std::result::Result<(), String> {
        match tx.0.take() {
            Some(t) => t.commit().await.map_err(|e| words_of(&e)),
            None => Err("no transaction is open".into()),
        }
    }

    pub async fn rollback(&self, tx: &mut PluginTx) {
        if let Some(t) = tx.0.take() {
            let _ = t.rollback().await;
        }
    }

    /// Makes the plugin's declared tables, or brings them to its manifest:
    /// new tables, new columns, its indexes and what is searched. A column
    /// that changes its type is refused; one no longer declared stays.
    pub async fn set_up(&self, plugin: &str, tables: &[TableSpec]) -> std::result::Result<(), String> {
        let backend = self.backend();
        let mut tx = self.writing().await?;
        for table in tables {
            let phys = plugin_table(plugin, &table.name);
            let before: Option<String> =
                sqlx::query_scalar("SELECT spec FROM plugin_tables WHERE plugin = $1 AND name = $2")
                    .bind(plugin)
                    .bind(&table.name)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(|e| words_of(&e))?;
            let before: Option<TableSpec> = before.and_then(|s| serde_json::from_str(&s).ok());
            let mut ddl = Vec::new();
            match &before {
                None => {
                    let columns: Vec<String> = table
                        .columns
                        .iter()
                        .map(|(c, ty)| format!("{c} {}", sql_type(backend, *ty)))
                        .collect();
                    ddl.push(format!(
                        "CREATE TABLE IF NOT EXISTS {phys} (id TEXT NOT NULL PRIMARY KEY, {})",
                        columns.join(", ")
                    ));
                }
                Some(before) => {
                    for (column, ty) in &table.columns {
                        match before.columns.get(column) {
                            Some(was) if was != ty => {
                                return Err(format!(
                                    "the table “{}”'s column “{column}” would change from {} to {}: a column keeps its type",
                                    table.name,
                                    type_words(*was),
                                    type_words(*ty)
                                ));
                            }
                            Some(_) => {}
                            None => ddl.push(format!(
                                "ALTER TABLE {phys} ADD COLUMN {column} {}",
                                sql_type(backend, *ty)
                            )),
                        }
                    }
                }
            }
            // Indexes: those no longer declared go, new ones come.
            let wanted: Vec<(bool, &Vec<String>)> = table
                .indexes
                .iter()
                .map(|c| (false, c))
                .chain(table.unique.iter().map(|c| (true, c)))
                .collect();
            if let Some(before) = &before {
                let had = before
                    .indexes
                    .iter()
                    .map(|c| (false, c))
                    .chain(before.unique.iter().map(|c| (true, c)));
                for (unique, columns) in had {
                    if !wanted.contains(&(unique, columns)) {
                        ddl.push(format!(
                            "DROP INDEX IF EXISTS {}",
                            index_name(plugin, &table.name, unique, columns)
                        ));
                    }
                }
            }
            for (unique, columns) in &wanted {
                ddl.push(format!(
                    "CREATE {}INDEX IF NOT EXISTS {} ON {phys} ({})",
                    if *unique { "UNIQUE " } else { "" },
                    index_name(plugin, &table.name, *unique, columns),
                    columns.join(", ")
                ));
            }
            let searched_before = before.as_ref().map(|b| b.search.clone()).unwrap_or_default();
            if searched_before != table.search {
                ddl.extend(drop_search(backend, &phys));
                ddl.extend(make_search(backend, &phys, &table.search));
            }
            for statement in ddl {
                sqlx::query(AssertSqlSafe(statement))
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| format!("making the table “{}”: {}", table.name, words_of(&e)))?;
            }
            let spec = serde_json::to_string(table).map_err(|e| e.to_string())?;
            sqlx::query(
                "INSERT INTO plugin_tables (plugin, name, spec) VALUES ($1, $2, $3) \
                 ON CONFLICT (plugin, name) DO UPDATE SET spec = excluded.spec",
            )
            .bind(plugin)
            .bind(&table.name)
            .bind(spec)
            .execute(&mut *tx)
            .await
            .map_err(|e| words_of(&e))?;
        }
        tx.commit().await.map_err(|e| words_of(&e))
    }

    /// Runs the plugin's SQL migrations it hasn't run yet, by name, each in
    /// a transaction of its own.
    pub async fn migrate(&self, plugin: &str, migrations: &[(String, String)]) -> std::result::Result<(), String> {
        let ran: Vec<String> = sqlx::query_scalar("SELECT name FROM plugin_migrations WHERE plugin = $1")
            .bind(plugin)
            .fetch_all(self.pool())
            .await
            .map_err(|e| words_of(&e))?;
        let mut todo: Vec<&(String, String)> = migrations.iter().filter(|(name, _)| !ran.contains(name)).collect();
        todo.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, sql) in todo {
            let statements = plugin_sql::check(plugin, self.backend(), sql).map_err(|e| format!("{name}: {e}"))?;
            let mut tx = self.writing().await?;
            for statement in statements {
                sqlx::query(AssertSqlSafe(statement.sql))
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| format!("{name}: {}", words_of(&e)))?;
            }
            sqlx::query("INSERT INTO plugin_migrations (plugin, name, applied_at) VALUES ($1, $2, $3)")
                .bind(plugin)
                .bind(name)
                .bind(jiff::Timestamp::now().as_second())
                .execute(&mut *tx)
                .await
                .map_err(|e| words_of(&e))?;
            tx.commit().await.map_err(|e| words_of(&e))?;
        }
        Ok(())
    }

    async fn names_like(&self, plugin: &str, kinds: &[&str]) -> Result<Vec<String>> {
        let pattern = like_prefix(plugin);
        let names = match self.backend() {
            Backend::Sqlite => {
                let kinds = kinds.iter().map(|k| format!("'{k}'")).collect::<Vec<_>>().join(", ");
                sqlx::query_scalar(AssertSqlSafe(format!(
                    "SELECT name FROM sqlite_master WHERE type IN ({kinds}) AND name LIKE $1 ESCAPE '\\'"
                )))
                .bind(pattern)
                .fetch_all(self.pool())
                .await?
            }
            Backend::Postgres => {
                let kinds = if kinds.contains(&"index") { "'r', 'i'" } else { "'r'" };
                sqlx::query_scalar(AssertSqlSafe(format!(
                    "SELECT CAST(c.relname AS TEXT) FROM pg_catalog.pg_class c \
                     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
                     WHERE n.nspname = current_schema() AND c.relkind IN ({kinds}) AND c.relname LIKE $1 ESCAPE '\\'"
                )))
                .bind(pattern)
                .fetch_all(self.pool())
                .await?
            }
        };
        Ok(names)
    }

    /// Removes all of the plugin's tables and what it ran.
    pub async fn drop_all(&self, plugin: &str) -> Result<()> {
        if self.backend() == Backend::Sqlite {
            // The search tables first: dropping one drops its own tables.
            let searches: Vec<String> = sqlx::query_scalar(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE $1 ESCAPE '\\' \
                 AND sql LIKE 'CREATE VIRTUAL TABLE%'",
            )
            .bind(like_prefix(plugin))
            .fetch_all(self.pool())
            .await?;
            for name in searches {
                sqlx::query(AssertSqlSafe(format!("DROP TABLE IF EXISTS {name}")))
                    .execute(self.pool())
                    .await?;
            }
        }
        for name in self.names_like(plugin, &["table"]).await? {
            let cascade = if self.backend() == Backend::Postgres {
                " CASCADE"
            } else {
                ""
            };
            sqlx::query(AssertSqlSafe(format!("DROP TABLE IF EXISTS {name}{cascade}")))
                .execute(self.pool())
                .await?;
        }
        sqlx::query("DELETE FROM plugin_tables WHERE plugin = $1")
            .bind(plugin)
            .execute(self.pool())
            .await?;
        sqlx::query("DELETE FROM plugin_migrations WHERE plugin = $1")
            .bind(plugin)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    /// The bytes the plugin's tables and their indexes take.
    pub async fn size(&self, plugin: &str) -> Result<u64> {
        let bytes: i64 = match self.backend() {
            Backend::Sqlite => {
                let mut total = 0i64;
                for name in self.names_like(plugin, &["table", "index"]).await? {
                    let size: Option<i64> =
                        sqlx::query_scalar("SELECT SUM(pgsize) FROM dbstat WHERE name = $1 AND aggregate = 1")
                            .bind(name)
                            .fetch_one(self.pool())
                            .await?;
                    total += size.unwrap_or(0);
                }
                total
            }
            Backend::Postgres => {
                sqlx::query_scalar(
                    "SELECT CAST(COALESCE(SUM(pg_total_relation_size(c.oid)), 0) AS BIGINT) \
                     FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
                     WHERE n.nspname = current_schema() AND c.relkind = 'r' AND c.relname LIKE $1 ESCAPE '\\'",
                )
                .bind(like_prefix(plugin))
                .fetch_one(self.pool())
                .await?
            }
        };
        Ok(u64::try_from(bytes).unwrap_or(0))
    }

    /// Rows of a declared table: `{"where": …, "order": […], "limit": n, "offset": n}`.
    pub async fn find(
        &self,
        tx: &mut PluginTx,
        plugin: &str,
        table: &TableSpec,
        query: &Value,
    ) -> std::result::Result<Vec<Value>, String> {
        let mut sql = Sql::default();
        sql.push(&format!(
            "SELECT {} FROM {}",
            select_list(table, ""),
            plugin_table(plugin, &table.name)
        ));
        push_where(&mut sql, table, query.get("where"), "", true)?;
        push_order(&mut sql, table, query, "", None)?;
        let rows = self.rows(tx, sql).await.map_err(|e| words_of(&e))?;
        Ok(rows.iter().map(|r| declared_row(table, r)).collect())
    }

    /// How many rows match a filter.
    pub async fn count(
        &self,
        tx: &mut PluginTx,
        plugin: &str,
        table: &TableSpec,
        filter: &Value,
    ) -> std::result::Result<u64, String> {
        let mut sql = Sql::default();
        sql.push(&format!("SELECT COUNT(*) FROM {}", plugin_table(plugin, &table.name)));
        push_where(&mut sql, table, Some(filter), "", true)?;
        let rows = self.rows(tx, sql).await.map_err(|e| words_of(&e))?;
        let n: i64 = rows.first().and_then(|r| r.try_get(0).ok()).unwrap_or(0);
        Ok(u64::try_from(n).unwrap_or(0))
    }

    /// Adds a row (its `id` given or made), or with `upsert` replaces the
    /// columns given of the row with that id. Returns the id.
    pub async fn insert(
        &self,
        tx: &mut PluginTx,
        plugin: &str,
        table: &TableSpec,
        row: &Value,
        upsert: bool,
    ) -> std::result::Result<String, String> {
        let Value::Object(fields) = row else {
            return Err("a row is an object of columns".into());
        };
        let id = match fields.get("id") {
            None | Some(Value::Null) => uuid::Uuid::now_v7().to_string(),
            Some(Value::String(id)) if !id.is_empty() => id.clone(),
            Some(_) => return Err("“id” is text".into()),
        };
        let mut sql = Sql::default();
        let mut columns = vec!["id".to_owned()];
        let mut binds = vec![Bind::Text(id.clone())];
        for (column, value) in fields.iter().filter(|(c, _)| *c != "id") {
            let ty = column_type(table, column)?;
            columns.push(column.clone());
            binds.push(Bind::for_column(column, ty, value)?);
        }
        sql.push(&format!(
            "INSERT INTO {} ({}) VALUES (",
            plugin_table(plugin, &table.name),
            columns.join(", ")
        ));
        for (i, b) in binds.into_iter().enumerate() {
            if i > 0 {
                sql.push(", ");
            }
            sql.bind(b);
        }
        sql.push(")");
        if upsert {
            let set: Vec<String> = columns[1..].iter().map(|c| format!("{c} = excluded.{c}")).collect();
            if set.is_empty() {
                sql.push(" ON CONFLICT (id) DO NOTHING");
            } else {
                sql.push(&format!(" ON CONFLICT (id) DO UPDATE SET {}", set.join(", ")));
            }
        }
        self.run(tx, sql).await.map_err(|e| words_of(&e))?;
        Ok(id)
    }

    /// Sets columns of the rows a filter matches; how many.
    pub async fn update(
        &self,
        tx: &mut PluginTx,
        plugin: &str,
        table: &TableSpec,
        filter: &Value,
        set: &Value,
    ) -> std::result::Result<u64, String> {
        let Value::Object(fields) = set else {
            return Err("what to set is an object of columns".into());
        };
        if fields.is_empty() || fields.contains_key("id") {
            return Err("set at least one column, and never the id".into());
        }
        let mut sql = Sql::default();
        sql.push(&format!("UPDATE {} SET ", plugin_table(plugin, &table.name)));
        for (i, (column, value)) in fields.iter().enumerate() {
            let ty = column_type(table, column)?;
            if i > 0 {
                sql.push(", ");
            }
            sql.push(&format!("{column} = "));
            sql.bind(Bind::for_column(column, ty, value)?);
        }
        push_where(&mut sql, table, Some(filter), "", true)?;
        self.run(tx, sql).await.map_err(|e| words_of(&e))
    }

    /// Removes the rows a filter matches; how many.
    pub async fn delete(
        &self,
        tx: &mut PluginTx,
        plugin: &str,
        table: &TableSpec,
        filter: &Value,
    ) -> std::result::Result<u64, String> {
        let mut sql = Sql::default();
        sql.push(&format!("DELETE FROM {}", plugin_table(plugin, &table.name)));
        push_where(&mut sql, table, Some(filter), "", true)?;
        self.run(tx, sql).await.map_err(|e| words_of(&e))
    }

    /// Rows whose searched columns have any of `text`'s words (also as the
    /// start of a word), the best first, filtered and paged as by [`find`](Self::find).
    pub async fn search(
        &self,
        tx: &mut PluginTx,
        plugin: &str,
        table: &TableSpec,
        text: &str,
        query: &Value,
    ) -> std::result::Result<Vec<Value>, String> {
        if table.search.is_empty() {
            return Err(format!("the table “{}” declares no columns to search", table.name));
        }
        let words = words(text);
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let phys = plugin_table(plugin, &table.name);
        let mut sql = Sql::default();
        let rank = match self.backend() {
            Backend::Sqlite => {
                let fts = format!("{phys}__fts");
                let expr = words
                    .iter()
                    .map(|w| format!("\"{w}\"*"))
                    .collect::<Vec<_>>()
                    .join(" OR ");
                sql.push(&format!(
                    "SELECT {} FROM {fts} JOIN {phys} t ON t.rowid = {fts}.rowid WHERE {fts} MATCH ",
                    select_list(table, "t.")
                ));
                sql.bind(Bind::Text(expr));
                format!("bm25({fts})")
            }
            Backend::Postgres => {
                let expr = words.iter().map(|w| format!("{w}:*")).collect::<Vec<_>>().join(" | ");
                sql.push(&format!(
                    "SELECT {} FROM {phys} t WHERE t.search_doc @@ to_tsquery('simple', ",
                    select_list(table, "t.")
                ));
                sql.bind(Bind::Text(expr));
                sql.push(")");
                "ts_rank(t.search_doc, to_tsquery('simple', $1)) DESC".to_owned()
            }
        };
        push_where(&mut sql, table, query.get("where"), "t.", false)?;
        push_order(&mut sql, table, query, "t.", Some(&rank))?;
        let rows = self.rows(tx, sql).await.map_err(|e| words_of(&e))?;
        Ok(rows.iter().map(|r| declared_row(table, r)).collect())
    }

    /// The plugin's own SQL statement with `$1…` parameters: its rows.
    pub async fn query(
        &self,
        tx: &mut PluginTx,
        plugin: &str,
        sql: &str,
        params: &[Value],
    ) -> std::result::Result<Vec<Value>, String> {
        let statement = one_statement(plugin, self.backend(), sql)?;
        let sql = Sql {
            text: statement.sql,
            binds: params.iter().map(Bind::of_json).collect(),
        };
        let rows = self.rows(tx, sql).await.map_err(|e| words_of(&e))?;
        Ok(rows.iter().map(sql_row).collect())
    }

    /// The plugin's own SQL statement: how many rows it changed.
    pub async fn execute(
        &self,
        tx: &mut PluginTx,
        plugin: &str,
        sql: &str,
        params: &[Value],
    ) -> std::result::Result<u64, String> {
        let statement = one_statement(plugin, self.backend(), sql)?;
        let sql = Sql {
            text: statement.sql,
            binds: params.iter().map(Bind::of_json).collect(),
        };
        self.run(tx, sql).await.map_err(|e| words_of(&e))
    }
}

fn one_statement(plugin: &str, backend: Backend, sql: &str) -> std::result::Result<plugin_sql::Checked, String> {
    let mut statements = plugin_sql::check(plugin, backend, sql)?;
    if statements.len() != 1 {
        return Err("send one statement at a time".into());
    }
    Ok(statements.remove(0))
}

/// Drops a table's word search.
fn drop_search(backend: Backend, phys: &str) -> Vec<String> {
    match backend {
        Backend::Sqlite => vec![
            format!("DROP TRIGGER IF EXISTS {phys}__fts_ai"),
            format!("DROP TRIGGER IF EXISTS {phys}__fts_ad"),
            format!("DROP TRIGGER IF EXISTS {phys}__fts_au"),
            format!("DROP TABLE IF EXISTS {phys}__fts"),
        ],
        Backend::Postgres => vec![
            format!("DROP INDEX IF EXISTS {phys}__search"),
            format!("ALTER TABLE {phys} DROP COLUMN IF EXISTS search_doc"),
        ],
    }
}

/// Makes a table's word search over `columns`: FTS5 kept by triggers on
/// SQLite, a generated `tsvector` with a GIN index on PostgreSQL.
fn make_search(backend: Backend, phys: &str, columns: &[String]) -> Vec<String> {
    if columns.is_empty() {
        return Vec::new();
    }
    match backend {
        Backend::Sqlite => {
            let fts = format!("{phys}__fts");
            let cols = columns.join(", ");
            let new: Vec<String> = columns.iter().map(|c| format!("new.{c}")).collect();
            let old: Vec<String> = columns.iter().map(|c| format!("old.{c}")).collect();
            let (new, old) = (new.join(", "), old.join(", "));
            vec![
                format!("CREATE VIRTUAL TABLE {fts} USING fts5({cols}, content='{phys}', content_rowid='rowid')"),
                format!(
                    "CREATE TRIGGER {fts}_ai AFTER INSERT ON {phys} BEGIN \
                     INSERT INTO {fts}(rowid, {cols}) VALUES (new.rowid, {new}); END"
                ),
                format!(
                    "CREATE TRIGGER {fts}_ad AFTER DELETE ON {phys} BEGIN \
                     INSERT INTO {fts}({fts}, rowid, {cols}) VALUES ('delete', old.rowid, {old}); END"
                ),
                format!(
                    "CREATE TRIGGER {fts}_au AFTER UPDATE ON {phys} BEGIN \
                     INSERT INTO {fts}({fts}, rowid, {cols}) VALUES ('delete', old.rowid, {old}); \
                     INSERT INTO {fts}(rowid, {cols}) VALUES (new.rowid, {new}); END"
                ),
                format!("INSERT INTO {fts}({fts}) VALUES ('rebuild')"),
            ]
        }
        Backend::Postgres => {
            let doc = columns
                .iter()
                .map(|c| format!("coalesce({c}, '')"))
                .collect::<Vec<_>>()
                .join(" || ' ' || ");
            vec![
                format!(
                    "ALTER TABLE {phys} ADD COLUMN search_doc tsvector \
                     GENERATED ALWAYS AS (to_tsvector('simple', {doc})) STORED"
                ),
                format!("CREATE INDEX {phys}__search ON {phys} USING GIN (search_doc)"),
            ]
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::testing;

    fn notes() -> TableSpec {
        serde_json::from_value(json!({
            "name": "notes",
            "columns": {"title": "text", "body": "text", "score": "int", "done": "bool", "meta": "json"},
            "indexes": [["score"]],
            "unique": [["title"]],
            "search": ["title", "body"],
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn declared_tables_work_alike_on_both_backends() {
        for store in testing::stores().await {
            let data = store.plugin_data();
            let table = notes();
            data.set_up("jot", std::slice::from_ref(&table)).await.unwrap();
            // Again, unchanged: nothing happens.
            data.set_up("jot", std::slice::from_ref(&table)).await.unwrap();
            let mut tx = PluginTx::default();
            let a = data
                .insert(&mut tx, "jot", &table, &json!({"title": "Deploy steps", "body": "run the migration first", "score": 3, "done": true, "meta": {"tags": ["ops"]}}), false)
                .await
                .unwrap();
            data.insert(
                &mut tx,
                "jot",
                &table,
                &json!({"id": "b", "title": "Lunch", "body": "pizza", "score": 1}),
                false,
            )
            .await
            .unwrap();
            let same = data
                .insert(&mut tx, "jot", &table, &json!({"title": "Lunch"}), false)
                .await;
            assert!(same.unwrap_err().contains("unique"), "a unique column stays unique");

            let found = data
                .find(
                    &mut tx,
                    "jot",
                    &table,
                    &json!({"where": {"score": {">=": 2}}, "order": ["-score"]}),
                )
                .await
                .unwrap();
            assert_eq!(found.len(), 1);
            assert_eq!(found[0]["id"], json!(a));
            assert_eq!(found[0]["done"], json!(true));
            assert_eq!(found[0]["meta"], json!({"tags": ["ops"]}));
            assert_eq!(found[0]["score"], json!(3));

            let hits = data.search(&mut tx, "jot", &table, "migrat", &json!({})).await.unwrap();
            assert_eq!(hits.len(), 1, "a word's start finds it");
            assert_eq!(hits[0]["title"], json!("Deploy steps"));
            let none = data
                .search(&mut tx, "jot", &table, "pizza", &json!({"where": {"score": {">": 5}}}))
                .await
                .unwrap();
            assert!(none.is_empty(), "the filter applies to a search too");

            assert_eq!(
                data.update(
                    &mut tx,
                    "jot",
                    &table,
                    &json!({"id": "b"}),
                    &json!({"body": "soup", "done": false})
                )
                .await
                .unwrap(),
                1
            );
            assert_eq!(
                data.search(&mut tx, "jot", &table, "soup", &json!({}))
                    .await
                    .unwrap()
                    .len(),
                1
            );
            assert!(
                data.search(&mut tx, "jot", &table, "pizza", &json!({}))
                    .await
                    .unwrap()
                    .is_empty()
            );
            data.insert(&mut tx, "jot", &table, &json!({"id": "b", "score": 9}), true)
                .await
                .unwrap();
            assert_eq!(
                data.find(&mut tx, "jot", &table, &json!({"where": {"id": "b"}}))
                    .await
                    .unwrap()[0]["score"],
                json!(9)
            );
            assert_eq!(
                data.count(&mut tx, "jot", &table, &json!({"done": {"null": false}}))
                    .await
                    .unwrap(),
                2
            );

            // A rolled-back transaction leaves nothing behind.
            data.begin(&mut tx).await.unwrap();
            data.delete(&mut tx, "jot", &table, &json!({})).await.unwrap();
            data.rollback(&mut tx).await;
            assert_eq!(data.count(&mut tx, "jot", &table, &json!({})).await.unwrap(), 2);

            // A new column comes; a changed type is refused.
            let mut grown = table.clone();
            grown.columns.insert("due".into(), ColumnType::Int);
            data.set_up("jot", std::slice::from_ref(&grown)).await.unwrap();
            data.update(&mut tx, "jot", &grown, &json!({"id": "b"}), &json!({"due": 5}))
                .await
                .unwrap();
            let mut changed = grown.clone();
            changed.columns.insert("due".into(), ColumnType::Text);
            assert!(
                data.set_up("jot", &[changed])
                    .await
                    .unwrap_err()
                    .contains("keeps its type")
            );

            assert!(data.size("jot").await.unwrap() > 0);
            assert_eq!(data.size("other").await.unwrap(), 0);
            data.drop_all("jot").await.unwrap();
            assert_eq!(data.size("jot").await.unwrap(), 0);
            assert!(data.find(&mut tx, "jot", &table, &json!({})).await.is_err());
        }
    }

    #[tokio::test]
    async fn a_plugins_sql_runs_on_its_own_tables_only() {
        for store in testing::stores().await {
            let data = store.plugin_data();
            data.migrate(
                "jot",
                &[(
                    "0001_items.sql".into(),
                    "CREATE TABLE items (id TEXT PRIMARY KEY, n BIGINT); CREATE INDEX items_n ON items (n);".into(),
                )],
            )
            .await
            .unwrap();
            // Already ran: not again.
            data.migrate(
                "jot",
                &[("0001_items.sql".into(), "CREATE TABLE items (id TEXT)".into())],
            )
            .await
            .unwrap();
            let mut tx = PluginTx::default();
            assert_eq!(
                data.execute(
                    &mut tx,
                    "jot",
                    "INSERT INTO items (id, n) VALUES ($1, $2)",
                    &[json!("x"), json!(7)]
                )
                .await
                .unwrap(),
                1
            );
            let rows = data
                .query(
                    &mut tx,
                    "jot",
                    "SELECT items.id, n FROM items WHERE n > $1",
                    &[json!(1)],
                )
                .await
                .unwrap();
            assert_eq!(rows, vec![json!({"id": "x", "n": 7})]);
            assert!(data.query(&mut tx, "jot", "SELECT * FROM users", &[]).await.is_err());
            assert!(data.query(&mut tx, "jot", "SELECT 1; SELECT 2", &[]).await.is_err());
            data.drop_all("jot").await.unwrap();
            assert!(data.query(&mut tx, "jot", "SELECT * FROM items", &[]).await.is_err());
        }
    }
}
