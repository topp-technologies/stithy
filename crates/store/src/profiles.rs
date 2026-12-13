use sqlx::any::AnyRow;
use sqlx::{AnyPool, Row};
use stithy_core::{Profile, ProfileId, ProfileSpec, UserId};

use crate::{Result, StoreError, map_unique, parse_uuid};

/// Launch profiles, owned by a user.
pub struct Profiles<'a> {
    pool: &'a AnyPool,
}

macro_rules! profile_columns {
    () => {
        "id, owner_id, name, harness, model, permission_mode, thinking, settings, args, terminal, created_at, updated_at"
    };
}

fn profile_from_row(row: &AnyRow) -> Result<Profile> {
    let json = |column: &str| -> Result<serde_json::Value> {
        let raw: String = row.try_get(column)?;
        serde_json::from_str(&raw).map_err(|e| StoreError::Corrupt(format!("bad profile {column}: {e}")))
    };
    Ok(Profile {
        id: ProfileId(parse_uuid(&row.try_get::<String, _>("id")?)?),
        owner_id: UserId(parse_uuid(&row.try_get::<String, _>("owner_id")?)?),
        spec: ProfileSpec {
            terminal: row.try_get::<i64, _>("terminal")? != 0,
            name: row.try_get("name")?,
            harness: row
                .try_get::<String, _>("harness")?
                .parse()
                .map_err(StoreError::Corrupt)?,
            model: row.try_get("model")?,
            permission_mode: row.try_get("permission_mode")?,
            thinking: row.try_get("thinking")?,
            settings: json("settings")?,
            args: serde_json::from_value(json("args")?)
                .map_err(|e| StoreError::Corrupt(format!("bad profile args: {e}")))?,
        },
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

impl<'a> Profiles<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    /// Fails with [`StoreError::Conflict`] when the owner has a profile of that name.
    pub async fn create(&self, profile: &Profile) -> Result<()> {
        let p = &profile.spec;
        sqlx::query(
            "INSERT INTO profiles (id, owner_id, name, harness, model, permission_mode, thinking, settings, args, \
             created_at, updated_at, terminal) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
        )
        .bind(profile.id.to_string())
        .bind(profile.owner_id.to_string())
        .bind(&p.name)
        .bind(p.harness.as_str())
        .bind(p.model.clone())
        .bind(p.permission_mode.clone())
        .bind(p.thinking.clone())
        .bind(p.settings.to_string())
        .bind(serde_json::to_string(&p.args).unwrap_or_else(|_| "[]".into()))
        .bind(profile.created_at)
        .bind(profile.updated_at)
        .bind(i64::from(p.terminal))
        .execute(self.pool)
        .await
        .map_err(map_unique)?;
        Ok(())
    }

    pub async fn update(&self, id: ProfileId, p: &ProfileSpec, now: i64) -> Result<bool> {
        let done = sqlx::query(
            "UPDATE profiles SET name = $1, harness = $2, model = $3, permission_mode = $4, thinking = $5, \
             settings = $6, args = $7, updated_at = $8, terminal = $10 WHERE id = $9",
        )
        .bind(&p.name)
        .bind(p.harness.as_str())
        .bind(p.model.clone())
        .bind(p.permission_mode.clone())
        .bind(p.thinking.clone())
        .bind(p.settings.to_string())
        .bind(serde_json::to_string(&p.args).unwrap_or_else(|_| "[]".into()))
        .bind(now)
        .bind(id.to_string())
        .bind(i64::from(p.terminal))
        .execute(self.pool)
        .await
        .map_err(map_unique)?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn get(&self, id: ProfileId) -> Result<Option<Profile>> {
        let row = sqlx::query(concat!("SELECT ", profile_columns!(), " FROM profiles WHERE id = $1"))
            .bind(id.to_string())
            .fetch_optional(self.pool)
            .await?;
        row.as_ref().map(profile_from_row).transpose()
    }

    pub async fn find_by_name(&self, owner: UserId, name: &str) -> Result<Option<Profile>> {
        let row = sqlx::query(concat!(
            "SELECT ",
            profile_columns!(),
            " FROM profiles WHERE owner_id = $1 AND name = $2"
        ))
        .bind(owner.to_string())
        .bind(name)
        .fetch_optional(self.pool)
        .await?;
        row.as_ref().map(profile_from_row).transpose()
    }

    pub async fn list_for_owner(&self, owner: UserId) -> Result<Vec<Profile>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            profile_columns!(),
            " FROM profiles WHERE owner_id = $1 ORDER BY harness, name"
        ))
        .bind(owner.to_string())
        .fetch_all(self.pool)
        .await?;
        rows.iter().map(profile_from_row).collect()
    }

    pub async fn delete(&self, id: ProfileId) -> Result<bool> {
        let done = sqlx::query("DELETE FROM profiles WHERE id = $1")
            .bind(id.to_string())
            .execute(self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use stithy_core::{HarnessId, Username};

    use super::*;

    #[tokio::test]
    async fn crud_and_unique_names() {
        for store in crate::testing::stores().await {
            let user = store
                .users()
                .create(&Username::parse("ada").unwrap(), "hash", false)
                .await
                .unwrap();
            let mut profile = Profile {
                id: ProfileId::new(),
                owner_id: user.id,
                spec: ProfileSpec {
                    terminal: true,
                    name: "Plan".into(),
                    harness: HarnessId::CLAUDE,
                    model: Some("opus".into()),
                    permission_mode: Some("plan".into()),
                    thinking: None,
                    settings: json!({"env": {"A": "1"}}),
                    args: vec!["--agent".into(), "reviewer".into()],
                },
                created_at: 1,
                updated_at: 1,
            };
            store.profiles().create(&profile).await.unwrap();
            assert_eq!(store.profiles().get(profile.id).await.unwrap().as_ref(), Some(&profile));
            assert!(matches!(
                store
                    .profiles()
                    .create(&Profile {
                        id: ProfileId::new(),
                        ..profile.clone()
                    })
                    .await,
                Err(StoreError::Conflict)
            ));

            profile.spec.model = None;
            profile.spec.name = "Review".into();
            assert!(store.profiles().update(profile.id, &profile.spec, 2).await.unwrap());
            let got = store.profiles().find_by_name(user.id, "Review").await.unwrap().unwrap();
            assert_eq!((got.spec.model, got.updated_at), (None, 2));
            assert_eq!(store.profiles().list_for_owner(user.id).await.unwrap().len(), 1);
            assert!(store.profiles().delete(profile.id).await.unwrap());
            assert!(store.profiles().get(profile.id).await.unwrap().is_none());
        }
    }
}
