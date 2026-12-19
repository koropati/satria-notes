//! Server-side copy of the web client's password derivation, used only to seed accounts from
//! configuration. Any change here must be mirrored in `frontend/src/infrastructure/crypto.ts`;
//! the shared test vector below guards that.
use argon2::{Algorithm, Argon2, Params, Version};
use async_trait::async_trait;
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::domain::auth::ClientKdf;
use crate::domain::{DomainError, KdfParams};

pub const AUTH_INFO: &[u8] = b"satria-notes/v1/auth";

/// master = Argon2id(password, salt, m, t, p) → auth = HKDF-SHA256(master, salt = ∅, info).
pub fn derive_auth_key(password: &str, kdf: &KdfParams) -> Result<Vec<u8>, DomainError> {
    let params = Params::new(kdf.m as u32, kdf.t as u32, kdf.p as u32, Some(32))
        .map_err(DomainError::internal)?;
    let mut master = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), &kdf.salt, master.as_mut_slice())
        .map_err(DomainError::internal)?;
    let mut auth = vec![0u8; 32];
    Hkdf::<Sha256>::new(None, master.as_slice())
        .expand(AUTH_INFO, &mut auth)
        .map_err(|_| DomainError::internal("hkdf"))?;
    Ok(auth)
}

pub struct Argon2ClientKdf;

#[async_trait]
impl ClientKdf for Argon2ClientKdf {
    async fn auth_key(&self, password: &str, kdf: &KdfParams) -> Result<Vec<u8>, DomainError> {
        let (password, kdf) = (Zeroizing::new(password.to_owned()), kdf.clone());
        tokio::task::spawn_blocking(move || derive_auth_key(&password, &kdf))
            .await
            .map_err(DomainError::internal)?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shared with `frontend/src/infrastructure/crypto.test.ts` — both must produce this.
    #[test]
    fn matches_the_web_client_test_vector() {
        let kdf = KdfParams {
            salt: b"0123456789abcdef".to_vec(),
            m: 1024,
            t: 1,
            p: 1,
        };
        let auth = derive_auth_key("kata sandi rahasia ✓", &kdf).unwrap();
        assert_eq!(
            hex::encode(&auth),
            "020db5013f9e05de9fa6d597e04b978e8bea24b3f463238fd2b400fc826d4364"
        );
    }
}
