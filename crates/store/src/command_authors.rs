use std::collections::HashMap;

use sqlx::{AnyPool, Row};
use stithy_core::{UserId, WorkflowId};

use crate::{Result, parse_uuid};

/// Who last wrote each of a workflow's own commands, per node.
pub struct CommandAuthors<'a> {
    pool: &'a AnyPool,
}

/// A command and its author.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandAuthor {
    pub command: String,
    pub user: UserId,
}

impl<'a> CommandAuthors<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    /// The workflow's commands' authors, by node.
    pub async fn for_workflow(&self, workflow: WorkflowId) -> Result<HashMap<String, CommandAuthor>> {
        let rows = sqlx::query("SELECT node_id, command, user_id FROM command_authors WHERE workflow_id = $1")
            .bind(workflow.to_string())
            .fetch_all(self.pool)
            .await?;
        let mut out = HashMap::new();
        for row in rows {
            out.insert(
                row.try_get("node_id")?,
                CommandAuthor {
                    command: row.try_get("command")?,
                    user: UserId(parse_uuid(&row.try_get::<String, _>("user_id")?)?),
                },
            );
        }
        Ok(out)
    }

    /// Replaces the workflow's authors with `authors`.
    pub async fn replace(&self, workflow: WorkflowId, authors: &HashMap<String, CommandAuthor>) -> Result<()> {
        let mut tx = crate::writing(self.pool).await?;
        sqlx::query("DELETE FROM command_authors WHERE workflow_id = $1")
            .bind(workflow.to_string())
            .execute(&mut *tx)
            .await?;
        for (node, author) in authors {
            sqlx::query("INSERT INTO command_authors (workflow_id, node_id, command, user_id) VALUES ($1, $2, $3, $4)")
                .bind(workflow.to_string())
                .bind(node)
                .bind(&author.command)
                .bind(author.user.to_string())
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}
