//! The SQL a plugin sends, made safe to run in the server's own
//! database: each statement is parsed for the backend, only data and schema
//! statements pass, and every table it names becomes the plugin's own
//! (`p_<plugin>__<name>`), so it can't reach Stithy's tables or another
//! plugin's. Files, extensions and the backends' admin functions are refused.

use std::collections::HashSet;
use std::ops::ControlFlow;

use sqlparser::ast::{
    AlterTableOperation, ColumnOption, Expr, Ident, ObjectName, ObjectNamePart, ObjectType, Query, Statement,
    TableAlias, TableConstraint, TableFactor, VisitMut, VisitorMut,
};
use sqlparser::dialect::{Dialect, PostgreSqlDialect, SQLiteDialect};
use sqlparser::parser::Parser;
use stithy_core::plugin::{MAX_TABLE_NAME, plugin_table};

use crate::Backend;

/// A statement ready to run, and whether it answers with rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    pub sql: String,
    pub returns_rows: bool,
}

/// Table-valued functions a plugin may use in `FROM`: they read only their
/// arguments.
const TABLE_FUNCTIONS: [&str; 7] = [
    "json_each",
    "json_tree",
    "jsonb_each",
    "jsonb_array_elements",
    "json_array_elements",
    "generate_series",
    "unnest",
];

/// Functions that reach outside the plugin's data: files, extensions, the
/// server's settings, other databases, large objects.
fn function_refused(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["pg_", "lo_", "dblink", "sqlite_", "fts3_", "fts5_"]
        .iter()
        .any(|p| name.starts_with(p))
        || matches!(
            name.as_str(),
            "load_extension"
                | "readfile"
                | "writefile"
                | "edit"
                | "set_config"
                | "current_setting"
                | "query_to_xml"
                | "query_to_xml_and_xmlschema"
                | "query_to_xmlschema"
                | "table_to_xml"
                | "table_to_xml_and_xmlschema"
                | "table_to_xmlschema"
                | "cursor_to_xml"
                | "database_to_xml"
                | "database_to_xml_and_xmlschema"
                | "schema_to_xml"
                | "schema_to_xml_and_xmlschema"
                | "txid_current"
                | "inet_server_addr"
                | "inet_server_port"
                | "version"
        )
}

/// Parses `sql` (one or more statements) for `backend` and returns each as
/// it may run for `plugin`, or why it may not.
pub fn check(plugin: &str, backend: Backend, sql: &str) -> Result<Vec<Checked>, String> {
    let dialect: Box<dyn Dialect> = match backend {
        Backend::Sqlite => Box::new(SQLiteDialect {}),
        Backend::Postgres => Box::new(PostgreSqlDialect {}),
    };
    let statements = Parser::parse_sql(dialect.as_ref(), sql).map_err(|e| format!("the SQL doesn't parse: {e}"))?;
    if statements.is_empty() {
        return Err("there is no SQL statement".into());
    }
    statements
        .into_iter()
        .map(|statement| check_statement(plugin, statement))
        .collect()
}

fn check_statement(plugin: &str, mut statement: Statement) -> Result<Checked, String> {
    let prefix = plugin_table(plugin, "");
    let own = |name: &str| -> Result<String, String> {
        let name = name.to_ascii_lowercase();
        let renamed = if name.starts_with(&prefix) {
            name
        } else {
            plugin_table(plugin, &name)
        };
        if renamed.len() > MAX_TABLE_NAME {
            return Err(format!("the name “{renamed}” is longer than {MAX_TABLE_NAME}"));
        }
        Ok(renamed)
    };
    let rename = |object: &mut ObjectName| -> Result<(), String> {
        let name = single(object)?;
        *object = ObjectName::from(vec![Ident::new(own(&name)?)]);
        Ok(())
    };
    let returns_rows = match &mut statement {
        Statement::Query(query) => {
            refuse_select_into(query)?;
            true
        }
        Statement::Insert(insert) => insert.returning.is_some(),
        Statement::Update(update) => update.returning.is_some(),
        Statement::Delete(delete) => delete.returning.is_some(),
        Statement::CreateTable(create) => {
            if create.like.is_some() || create.clone.is_some() || create.partition_of.is_some() {
                return Err("a table is made from its columns, not like, cloned from or a part of another".into());
            }
            for column in &mut create.columns {
                for option in &mut column.options {
                    if let ColumnOption::ForeignKey(key) = &mut option.option {
                        rename(&mut key.foreign_table)?;
                    }
                }
            }
            for constraint in &mut create.constraints {
                if let TableConstraint::ForeignKey(key) = constraint {
                    rename(&mut key.foreign_table)?;
                }
            }
            false
        }
        Statement::CreateIndex(index) => {
            let Some(name) = index.name.as_mut() else {
                return Err("an index needs a name".into());
            };
            rename(name)?;
            false
        }
        Statement::AlterTable(alter) => {
            for operation in &alter.operations {
                let allowed = matches!(
                    operation,
                    AlterTableOperation::AddColumn { .. }
                        | AlterTableOperation::DropColumn { .. }
                        | AlterTableOperation::RenameColumn { .. }
                );
                if !allowed {
                    return Err("a table may only gain, lose or rename columns".into());
                }
            }
            false
        }
        Statement::Drop { object_type, names, .. } => {
            if !matches!(object_type, ObjectType::Table | ObjectType::Index) {
                return Err("only tables and indexes can be dropped".into());
            }
            for name in names {
                rename(name)?;
            }
            false
        }
        other => {
            let first = other.to_string();
            let word = first.split_whitespace().next().unwrap_or_default().to_ascii_uppercase();
            return Err(format!(
                "a plugin may send SELECT, INSERT, UPDATE, DELETE and CREATE, ALTER or DROP TABLE and INDEX, not {word}"
            ));
        }
    };
    let mut ctes = Ctes::default();
    let _ = statement.visit(&mut ctes);
    let mut rewrite = Rewrite {
        own: &own,
        ctes: ctes.0,
    };
    if let ControlFlow::Break(refused) = statement.visit(&mut rewrite) {
        return Err(refused);
    }
    Ok(Checked {
        sql: statement.to_string(),
        returns_rows,
    })
}

/// A name of one part: a plugin never names a schema or a database.
fn single(object: &ObjectName) -> Result<String, String> {
    match object.0.as_slice() {
        [ObjectNamePart::Identifier(ident)] => Ok(ident.value.clone()),
        _ => Err(format!(
            "“{object}”: a plugin names only its own tables, without a schema"
        )),
    }
}

fn refuse_select_into(query: &Query) -> Result<(), String> {
    if let sqlparser::ast::SetExpr::Select(select) = query.body.as_ref()
        && select.into.is_some()
    {
        return Err("SELECT … INTO isn't allowed; use CREATE TABLE".into());
    }
    Ok(())
}

/// The names of the common table expressions (`WITH x AS …`): they aren't tables.
#[derive(Default)]
struct Ctes(HashSet<String>);

impl VisitorMut for Ctes {
    type Break = ();

    fn pre_visit_query(&mut self, query: &mut Query) -> ControlFlow<()> {
        if let Some(with) = &query.with {
            for cte in &with.cte_tables {
                self.0.insert(cte.alias.name.value.to_ascii_lowercase());
            }
        }
        ControlFlow::Continue(())
    }
}

struct Rewrite<'a> {
    own: &'a dyn Fn(&str) -> Result<String, String>,
    ctes: HashSet<String>,
}

impl VisitorMut for Rewrite<'_> {
    type Break = String;

    fn pre_visit_query(&mut self, query: &mut Query) -> ControlFlow<String> {
        match refuse_select_into(query) {
            Ok(()) => ControlFlow::Continue(()),
            Err(e) => ControlFlow::Break(e),
        }
    }

    fn pre_visit_table_factor(&mut self, factor: &mut TableFactor) -> ControlFlow<String> {
        if let TableFactor::Table { name, alias, args, .. } = factor {
            let bare = match single(name) {
                Ok(bare) => bare.to_ascii_lowercase(),
                Err(e) => return ControlFlow::Break(e),
            };
            if args.is_some() {
                if !TABLE_FUNCTIONS.contains(&bare.as_str()) {
                    return ControlFlow::Break(format!("the table function “{bare}” isn't allowed"));
                }
                return ControlFlow::Continue(());
            }
            // Columns qualified by the table's name (`entries.title`) still
            // find it under its own name.
            if alias.is_none() && !self.ctes.contains(&bare) {
                *alias = Some(TableAlias {
                    explicit: true,
                    name: Ident::new(bare),
                    columns: Vec::new(),
                    at: None,
                });
            }
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_relation(&mut self, relation: &mut ObjectName) -> ControlFlow<String> {
        let bare = match single(relation) {
            Ok(bare) => bare.to_ascii_lowercase(),
            Err(e) => return ControlFlow::Break(e),
        };
        if self.ctes.contains(&bare) || TABLE_FUNCTIONS.contains(&bare.as_str()) {
            return ControlFlow::Continue(());
        }
        if bare.starts_with("sqlite_") || bare.starts_with("pg_") || bare == "information_schema" {
            return ControlFlow::Break(format!("“{bare}” is the database's own, not the plugin's"));
        }
        match (self.own)(&bare) {
            Ok(renamed) => {
                *relation = ObjectName::from(vec![Ident::new(renamed)]);
                ControlFlow::Continue(())
            }
            Err(e) => ControlFlow::Break(e),
        }
    }

    fn pre_visit_expr(&mut self, expr: &mut Expr) -> ControlFlow<String> {
        if let Expr::Function(function) = expr {
            let name = function.name.to_string();
            let last = name.rsplit('.').next().unwrap_or(&name).trim_matches('"');
            if function.name.0.len() > 1 || function_refused(last) {
                return ControlFlow::Break(format!("the function “{name}” isn't allowed"));
            }
        }
        ControlFlow::Continue(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(backend: Backend, sql: &str) -> Result<String, String> {
        check("notes", backend, sql).map(|c| c[0].sql.clone())
    }

    #[test]
    fn every_table_becomes_the_plugins_own() {
        for backend in [Backend::Sqlite, Backend::Postgres] {
            assert_eq!(
                one(backend, "SELECT title FROM entries WHERE entries.id = $1").unwrap(),
                "SELECT title FROM p_notes__entries AS entries WHERE entries.id = $1"
            );
            assert_eq!(
                one(backend, "SELECT * FROM users").unwrap(),
                "SELECT * FROM p_notes__users AS users",
                "Stithy's table is out of reach: it names the plugin's own"
            );
            let joined = one(
                backend,
                "SELECT e.title FROM entries e JOIN topics t ON t.entry = e.id WHERE e.id IN (SELECT entry FROM links)",
            )
            .unwrap();
            assert!(joined.contains("p_notes__entries e"), "{joined}");
            assert!(joined.contains("p_notes__topics t"), "{joined}");
            assert!(joined.contains("FROM p_notes__links AS links"));
            assert_eq!(
                one(backend, "INSERT INTO entries (id, title) VALUES ($1, $2) RETURNING id").unwrap(),
                "INSERT INTO p_notes__entries (id, title) VALUES ($1, $2) RETURNING id"
            );
            assert!(
                check("notes", backend, "INSERT INTO entries (id) VALUES ($1) RETURNING id").unwrap()[0].returns_rows
            );
            assert!(!check("notes", backend, "DELETE FROM entries").unwrap()[0].returns_rows);
            assert_eq!(
                one(backend, "UPDATE entries SET title = $1").unwrap(),
                "UPDATE p_notes__entries AS entries SET title = $1"
            );
        }
    }

    #[test]
    fn schema_statements_name_its_own_tables_and_indexes() {
        let made = check(
            "notes",
            Backend::Sqlite,
            "CREATE TABLE topics (id TEXT PRIMARY KEY, entry TEXT REFERENCES entries(id), \
             FOREIGN KEY (entry) REFERENCES entries(id)); CREATE INDEX topics_entry ON topics (entry); \
             DROP INDEX topics_entry; DROP TABLE topics",
        )
        .unwrap();
        assert!(made[0].sql.starts_with("CREATE TABLE p_notes__topics"));
        assert_eq!(made[0].sql.matches("REFERENCES p_notes__entries").count(), 2);
        assert_eq!(
            made[1].sql,
            "CREATE INDEX p_notes__topics_entry ON p_notes__topics(entry)"
        );
        assert_eq!(made[2].sql, "DROP INDEX p_notes__topics_entry");
        assert_eq!(made[3].sql, "DROP TABLE p_notes__topics");
    }

    #[test]
    fn common_table_expressions_and_json_functions_stay_as_they_are() {
        let sql = one(
            Backend::Postgres,
            "WITH recent AS (SELECT id FROM entries) SELECT * FROM recent, jsonb_array_elements($1::jsonb)",
        )
        .unwrap();
        assert!(sql.contains("FROM p_notes__entries"));
        assert!(sql.contains("FROM recent"), "{sql}");
        assert!(sql.contains("jsonb_array_elements($1::JSONB)"), "{sql}");
    }

    #[test]
    fn what_reaches_outside_the_plugin_is_refused() {
        let refused = [
            (Backend::Sqlite, "SELECT * FROM main.users"),
            (Backend::Sqlite, "SELECT * FROM sqlite_master"),
            (Backend::Sqlite, "ATTACH DATABASE '/etc/passwd' AS x"),
            (Backend::Sqlite, "PRAGMA table_info(users)"),
            (Backend::Sqlite, "SELECT load_extension('x')"),
            (Backend::Sqlite, "SELECT * FROM pragma_table_info('users')"),
            (Backend::Postgres, "SELECT * FROM public.users"),
            (Backend::Postgres, "SELECT * FROM pg_catalog.pg_tables"),
            (Backend::Postgres, "SELECT pg_read_file('/etc/passwd')"),
            (Backend::Postgres, "SELECT current_setting('data_directory')"),
            (Backend::Postgres, "COPY entries TO '/tmp/x'"),
            (Backend::Postgres, "SELECT * INTO copy FROM entries"),
            (Backend::Postgres, "GRANT ALL ON entries TO public"),
            (Backend::Postgres, "CREATE TABLE x (LIKE users)"),
            (Backend::Postgres, "ALTER TABLE entries RENAME TO users"),
            (Backend::Postgres, "DROP SCHEMA public"),
            (Backend::Postgres, "SET search_path = public"),
        ];
        for (backend, sql) in refused {
            assert!(check("notes", backend, sql).is_err(), "{sql} passed");
        }
    }
}
