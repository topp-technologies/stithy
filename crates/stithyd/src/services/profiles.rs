use stithy_core::{HarnessCatalog, Profile, ProfileId, ProfileSpec, User, now_unix};
use stithy_store::Store;

use super::{ServiceError, ServiceResult};

/// The user's launch profiles.
#[derive(Clone)]
pub struct ProfileService {
    store: Store,
    harnesses: HarnessCatalog,
}

impl ProfileService {
    pub fn new(store: Store, harnesses: HarnessCatalog) -> Self {
        Self { store, harnesses }
    }

    fn normalize(&self, spec: ProfileSpec) -> ServiceResult<ProfileSpec> {
        let harness = self.harnesses.require(&spec.harness).map_err(ServiceError::Invalid)?;
        spec.normalize(&harness).map_err(ServiceError::Invalid)
    }

    pub async fn list(&self, user: &User) -> ServiceResult<Vec<Profile>> {
        Ok(self.store.profiles().list_for_owner(user.id).await?)
    }

    async fn owned(&self, user: &User, id: ProfileId) -> ServiceResult<Profile> {
        self.store
            .profiles()
            .get(id)
            .await?
            .filter(|p| p.owner_id == user.id)
            .ok_or(ServiceError::NotFound)
    }

    pub async fn create(&self, user: &User, spec: ProfileSpec) -> ServiceResult<Profile> {
        let spec = self.normalize(spec)?;
        let now = now_unix();
        let profile = Profile {
            id: ProfileId::new(),
            owner_id: user.id,
            spec,
            created_at: now,
            updated_at: now,
        };
        self.store.profiles().create(&profile).await.map_err(name_taken)?;
        Ok(profile)
    }

    pub async fn update(&self, user: &User, id: ProfileId, spec: ProfileSpec) -> ServiceResult<Profile> {
        self.owned(user, id).await?;
        let spec = self.normalize(spec)?;
        self.store
            .profiles()
            .update(id, &spec, now_unix())
            .await
            .map_err(name_taken)?;
        self.owned(user, id).await
    }

    /// Sessions started with it keep running; they just lose the reference.
    pub async fn delete(&self, user: &User, id: ProfileId) -> ServiceResult<()> {
        self.owned(user, id).await?;
        self.store.profiles().delete(id).await?;
        Ok(())
    }
}

fn name_taken(e: stithy_store::StoreError) -> ServiceError {
    match e {
        stithy_store::StoreError::Conflict => {
            ServiceError::Conflict("you already have a profile with that name".into())
        }
        other => other.into(),
    }
}
