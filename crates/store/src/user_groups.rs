use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use stithy_core::{UserGroupId, UserId};

use crate::{Result, map_unique, parse_uuid};

/// A group of users, for what's shared with some people only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserGroup {
    pub id: UserGroupId,
    pub name: String,
    pub members: Vec<UserId>,
    pub created_at: i64,
}

/// The server's groups of users.
pub struct UserGroups<'a> {
    pool: &'a AnyPool,
}

fn id_of(row: &AnyRow, col: &str) -> Result<uuid::Uuid> {
    parse_uuid(&row.try_get::<String, _>(col)?)
}

impl<'a> UserGroups<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    /// Every group with its members, by name.
    pub async fn list(&self) -> Result<Vec<UserGroup>> {
        let rows = sqlx::query("SELECT id, name, created_at FROM user_groups ORDER BY name")
            .fetch_all(self.pool)
            .await?;
        let members = sqlx::query("SELECT group_id, user_id FROM user_group_members")
            .fetch_all(self.pool)
            .await?;
        let mut out = Vec::new();
        for r in &rows {
            let id = UserGroupId(id_of(r, "id")?);
            let mut of = Vec::new();
            for m in &members {
                if UserGroupId(id_of(m, "group_id")?) == id {
                    of.push(UserId(id_of(m, "user_id")?));
                }
            }
            out.push(UserGroup {
                id,
                name: r.try_get("name")?,
                members: of,
                created_at: r.try_get("created_at")?,
            });
        }
        Ok(out)
    }

    pub async fn get(&self, id: UserGroupId) -> Result<Option<UserGroup>> {
        Ok(self.list().await?.into_iter().find(|g| g.id == id))
    }

    /// The groups `user` is in.
    pub async fn of_user(&self, user: UserId) -> Result<Vec<UserGroupId>> {
        let rows = sqlx::query("SELECT group_id FROM user_group_members WHERE user_id = $1")
            .bind(user.to_string())
            .fetch_all(self.pool)
            .await?;
        rows.iter().map(|r| Ok(UserGroupId(id_of(r, "group_id")?))).collect()
    }

    /// A taken name fails with [`crate::StoreError::Conflict`].
    pub async fn create(&self, id: UserGroupId, name: &str, now: i64) -> Result<()> {
        sqlx::query("INSERT INTO user_groups (id, name, created_at) VALUES ($1, $2, $3)")
            .bind(id.to_string())
            .bind(name)
            .bind(now)
            .execute(self.pool)
            .await
            .map_err(map_unique)?;
        Ok(())
    }

    /// A taken name fails with [`crate::StoreError::Conflict`].
    pub async fn rename(&self, id: UserGroupId, name: &str) -> Result<bool> {
        let done = sqlx::query("UPDATE user_groups SET name = $1 WHERE id = $2")
            .bind(name)
            .bind(id.to_string())
            .execute(self.pool)
            .await
            .map_err(map_unique)?;
        Ok(done.rows_affected() > 0)
    }

    /// Its members are exactly `members` from now on.
    pub async fn set_members(&self, id: UserGroupId, members: &[UserId]) -> Result<()> {
        let mut tx = crate::writing(self.pool).await?;
        sqlx::query("DELETE FROM user_group_members WHERE group_id = $1")
            .bind(id.to_string())
            .execute(&mut *tx)
            .await?;
        for m in members {
            sqlx::query("INSERT INTO user_group_members (group_id, user_id) VALUES ($1, $2)")
                .bind(id.to_string())
                .bind(m.to_string())
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Removes it; what was shared with it goes too.
    pub async fn delete(&self, id: UserGroupId) -> Result<bool> {
        let mut tx = crate::writing(self.pool).await?;
        sqlx::query("DELETE FROM user_group_members WHERE group_id = $1")
            .bind(id.to_string())
            .execute(&mut *tx)
            .await?;
        // Entries shared with it, with their versions.
        sqlx::query(
            "DELETE FROM template_versions WHERE template_id IN (SELECT id FROM templates WHERE group_id = $1)",
        )
        .bind(id.to_string())
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM templates WHERE group_id = $1")
            .bind(id.to_string())
            .execute(&mut *tx)
            .await?;
        let done = sqlx::query("DELETE FROM user_groups WHERE id = $1")
            .bind(id.to_string())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(done.rows_affected() > 0)
    }
}

#[cfg(test)]
mod tests {
    use stithy_core::Username;

    use super::*;
    use crate::testing;

    #[tokio::test]
    async fn a_group_keeps_its_members() {
        let store = testing::store().await;
        let user = async |name: &str| {
            store
                .users()
                .create(&Username::parse(name).unwrap(), "h", false)
                .await
                .unwrap()
                .id
        };
        let a = user("ann").await;
        let b = user("bob").await;
        let groups = store.user_groups();
        let id = UserGroupId::new();
        groups.create(id, "Backend", 1).await.unwrap();
        assert!(matches!(
            groups.create(UserGroupId::new(), "Backend", 2).await,
            Err(crate::StoreError::Conflict)
        ));
        groups.set_members(id, &[a, b]).await.unwrap();
        assert_eq!(groups.of_user(a).await.unwrap(), [id]);
        groups.set_members(id, &[b]).await.unwrap();
        assert!(groups.of_user(a).await.unwrap().is_empty());
        let g = groups.get(id).await.unwrap().unwrap();
        assert_eq!((g.name.as_str(), g.members.as_slice()), ("Backend", [b].as_slice()));
        assert!(groups.rename(id, "Platform").await.unwrap());
        assert!(groups.delete(id).await.unwrap());
        assert!(groups.list().await.unwrap().is_empty());
    }
}
