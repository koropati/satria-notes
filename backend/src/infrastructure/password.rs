use std::sync::Arc;

use argon2::password_hash::{PasswordHasher as _, PasswordVerifier, phc::PasswordHash};
use argon2::{Algorithm, Argon2, Params, Version};
use async_trait::async_trait;
use tokio::sync::Semaphore;

use crate::domain::DomainError;
use crate::domain::auth::PasswordHasher;

/// Argon2id m=64 MiB, t=3, p=1. Each hash holds 64 MiB, so concurrency is capped to keep a
/// login burst from exhausting memory; extra requests wait for a permit.
pub struct Argon2Hasher {
    permits: Arc<Semaphore>,
    dummy_hash: String,
}

fn argon2() -> Result<Argon2<'static>, DomainError> {
    let params = Params::new(64 * 1024, 3, 1, None).map_err(DomainError::internal)?;
    Ok(Argon2::new(Algorithm::Argon2id, Version::V0x13, params))
}

fn hash_blocking(password: &str) -> Result<String, DomainError> {
    Ok(argon2()?
        .hash_password(password.as_bytes())
        .map_err(DomainError::internal)?
        .to_string())
}

impl Argon2Hasher {
    pub fn new(max_concurrent: usize) -> Result<Self, DomainError> {
        Ok(Self {
            permits: Arc::new(Semaphore::new(max_concurrent)),
            dummy_hash: hash_blocking("dummy password for timing equalization")?,
        })
    }

    async fn blocking<T: Send + 'static>(
        &self,
        f: impl FnOnce() -> Result<T, DomainError> + Send + 'static,
    ) -> Result<T, DomainError> {
        let _permit = self
            .permits
            .acquire()
            .await
            .map_err(DomainError::internal)?;
        tokio::task::spawn_blocking(f)
            .await
            .map_err(DomainError::internal)?
    }
}

#[async_trait]
impl PasswordHasher for Argon2Hasher {
    async fn hash(&self, password: &str) -> Result<String, DomainError> {
        let password = password.to_owned();
        self.blocking(move || hash_blocking(&password)).await
    }

    async fn verify(&self, password: &str, hash: Option<&str>) -> Result<bool, DomainError> {
        let password = password.to_owned();
        let known = hash.is_some();
        let hash = hash.unwrap_or(&self.dummy_hash).to_owned();
        self.blocking(move || {
            let parsed = PasswordHash::new(&hash).map_err(DomainError::internal)?;
            // Params come from the stored PHC string, so old hashes keep verifying if we tune later.
            Ok(argon2()?
                .verify_password(password.as_bytes(), &parsed)
                .is_ok()
                && known)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn hash_verify_and_dummy() {
        let h = Argon2Hasher::new(2).unwrap();
        let stored = h.hash("correct horse").await.unwrap();
        assert!(stored.starts_with("$argon2id$v=19$m=65536,t=3,p=1$"));
        assert!(h.verify("correct horse", Some(&stored)).await.unwrap());
        assert!(!h.verify("wrong horse", Some(&stored)).await.unwrap());
        assert!(
            !h.verify("dummy password for timing equalization", None)
                .await
                .unwrap(),
            "the dummy hash never authenticates anyone"
        );
        assert!(h.verify("x", Some("not a phc string")).await.is_err());
    }
}
