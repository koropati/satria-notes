//! Photo attachments. Original, thumbnail and caption are encrypted by the client; the server
//! stores opaque bytes. Link previews are fetched on request and never stored server-side.
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;

use super::DomainError;

#[derive(Debug, Clone)]
pub struct StoredMedia {
    pub id: Uuid,
    pub user_id: Uuid,
    pub entry_id: Uuid,
    pub mime: String,
    pub size_bytes: i64,
    pub width: i32,
    pub height: i32,
    pub storage_key: String,
    pub thumb_key: String,
    pub caption_enc: Option<Vec<u8>>,
    pub created_at: OffsetDateTime,
}

#[async_trait]
pub trait MediaRepository: Send + Sync {
    async fn insert(&self, m: &StoredMedia) -> Result<(), DomainError>;
    async fn get_for(&self, user_id: Uuid, id: Uuid) -> Result<Option<StoredMedia>, DomainError>;
    async fn list_for_entry(
        &self,
        user_id: Uuid,
        entry_id: Uuid,
    ) -> Result<Vec<StoredMedia>, DomainError>;
    async fn set_caption(
        &self,
        user_id: Uuid,
        id: Uuid,
        caption_enc: Option<&[u8]>,
    ) -> Result<bool, DomainError>;
    async fn delete(&self, user_id: Uuid, id: Uuid) -> Result<Option<StoredMedia>, DomainError>;
    /// Which of these blob keys still belong to a media row.
    async fn known_keys(&self, keys: &[String]) -> Result<Vec<String>, DomainError>;
    async fn total_bytes(&self) -> Result<i64, DomainError>;
}

/// Opaque byte storage (filesystem today; S3/MinIO would implement the same trait).
#[async_trait]
pub trait BlobStore: Send + Sync {
    async fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DomainError>;
    async fn get(&self, key: &str) -> Result<Option<Vec<u8>>, DomainError>;
    async fn delete(&self, key: &str) -> Result<(), DomainError>;
    /// Every key with its age in seconds (garbage collection).
    async fn list(&self) -> Result<Vec<(String, u64)>, DomainError>;
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PageMeta {
    pub title: Option<String>,
    pub description: Option<String>,
    pub site_name: Option<String>,
    /// Absolute URLs, already resolved against the final page URL.
    pub image_url: Option<String>,
    pub icon_url: Option<String>,
}

/// Outbound HTTP to user-supplied URLs, hardened against SSRF. Used transiently: the caller
/// returns the result to the client and keeps nothing.
#[async_trait]
pub trait LinkFetcher: Send + Sync {
    async fn page(&self, url: &str) -> Result<PageMeta, DomainError>;
    async fn image(&self, url: &str) -> Result<Vec<u8>, DomainError>;
}
