use sqlx::{AnyPool, Row};
use stithy_core::{HarnessId, LearnedHarness};

use crate::Result;

/// What ACP agents said they offer, per harness.
pub struct HarnessLearned<'a> {
    pool: &'a AnyPool,
}

impl<'a> HarnessLearned<'a> {
    pub(crate) fn new(pool: &'a AnyPool) -> Self {
        Self { pool }
    }

    pub async fn put(&self, harness: &HarnessId, learned: &LearnedHarness, at: i64) -> Result<()> {
        sqlx::query(
            "INSERT INTO harness_learned (harness, learned, updated_at) VALUES ($1, $2, $3) \
             ON CONFLICT (harness) DO UPDATE SET learned = excluded.learned, updated_at = excluded.updated_at",
        )
        .bind(harness.as_str())
        .bind(serde_json::to_string(learned).map_err(|e| crate::StoreError::Corrupt(e.to_string()))?)
        .bind(at)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    /// Every harness's, skipping what no longer reads.
    pub async fn all(&self) -> Result<Vec<(HarnessId, LearnedHarness)>> {
        Ok(sqlx::query("SELECT harness, learned FROM harness_learned")
            .fetch_all(self.pool)
            .await?
            .iter()
            .filter_map(|r| {
                let id = HarnessId::new(&r.try_get::<String, _>("harness").ok()?).ok()?;
                let learned = serde_json::from_str(&r.try_get::<String, _>("learned").ok()?).ok()?;
                Some((id, learned))
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use stithy_core::{ModeSpec, ModelInfo};

    use crate::testing::store;

    use super::*;

    #[tokio::test]
    async fn keeps_the_latest_per_harness() {
        let store = store().await;
        let id = HarnessId::new("copilot").unwrap();
        let mut learned = LearnedHarness {
            modes: vec![ModeSpec {
                id: "agent".into(),
                label: "Agent".into(),
                description: String::new(),
                switchable: true,
                default: false,
            }],
            models: Vec::new(),
            thinking: Vec::new(),
            option_ids: Default::default(),
        };
        store.harness_learned().put(&id, &learned, 1).await.unwrap();
        learned.models.push(ModelInfo {
            id: "gpt".into(),
            label: "GPT".into(),
            group: String::new(),
        });
        store.harness_learned().put(&id, &learned, 2).await.unwrap();
        assert_eq!(store.harness_learned().all().await.unwrap(), [(id, learned)]);
    }
}
