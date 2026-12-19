//! The signed-in user's own profile photo. Like every other content, it is encrypted by the
//! client; the server keeps one opaque blob per user plus a version number for caching.
use std::sync::Arc;

use uuid::Uuid;

use crate::domain::DomainError;
use crate::domain::auth::UserRepository;
use crate::domain::media::BlobStore;

/// The client sends a 256×256 image; this leaves room for a generous JPEG/WebP plus AES-GCM.
pub const MAX_AVATAR_BYTES: usize = 512 * 1024;

pub fn avatar_key(user_id: Uuid) -> String {
    format!("{user_id}/avatar.bin")
}

pub struct ProfileService {
    pub users: Arc<dyn UserRepository>,
    pub blobs: Arc<dyn BlobStore>,
}

impl ProfileService {
    /// Stores the encrypted photo and returns its new version.
    pub async fn set_avatar(&self, user_id: Uuid, bytes: &[u8]) -> Result<i32, DomainError> {
        if bytes.is_empty() || bytes.len() > MAX_AVATAR_BYTES {
            return Err(DomainError::Validation(
                "profile photo must be 1 byte to 512 KB".into(),
            ));
        }
        self.blobs.put(&avatar_key(user_id), bytes).await?;
        self.users
            .set_avatar(user_id, true)
            .await?
            .ok_or_else(|| DomainError::internal("avatar version not set"))
    }

    pub async fn avatar(&self, user_id: Uuid) -> Result<Vec<u8>, DomainError> {
        self.blobs
            .get(&avatar_key(user_id))
            .await?
            .ok_or(DomainError::NotFound)
    }

    pub async fn delete_avatar(&self, user_id: Uuid) -> Result<(), DomainError> {
        self.users.set_avatar(user_id, false).await?;
        self.blobs.delete(&avatar_key(user_id)).await
    }
}
