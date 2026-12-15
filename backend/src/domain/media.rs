//! Photos/attachments and URL preview cards. Bytes are encrypted before they reach a
//! `BlobStore`; captions, URLs and page metadata are encrypted before the repository.
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;

use super::DomainError;

#[derive(Debug, Clone)]
pub struct StoredMedia {
    pub id: Uuid,
    pub user_id: Uuid,
    /// `None` for images that belong to a link preview rather than to the entry itself.
    pub entry_id: Option<Uuid>,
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
    /// Unscoped lookup, only for serving signed URLs (the signature is the authorization).
    async fn get(&self, id: Uuid) -> Result<Option<StoredMedia>, DomainError>;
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
    /// Deletes rows no longer reachable (preview images whose card is gone) older than `before`.
    async fn delete_unreferenced(
        &self,
        before: OffsetDateTime,
    ) -> Result<Vec<StoredMedia>, DomainError>;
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

#[derive(Debug, Clone)]
pub struct ProcessedImage {
    pub mime: &'static str,
    pub width: u32,
    pub height: u32,
    pub thumb_webp: Vec<u8>,
}

/// Validates real image content (magic bytes, decodable, size limits) and renders a thumbnail.
/// CPU-bound: call from a blocking thread.
pub trait ImageProcessor: Send + Sync {
    fn process(&self, bytes: &[u8]) -> Result<ProcessedImage, DomainError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkStatus {
    Pending,
    Ready,
    Failed,
}

impl LinkStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            LinkStatus::Pending => "pending",
            LinkStatus::Ready => "ready",
            LinkStatus::Failed => "failed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "pending" => Some(LinkStatus::Pending),
            "ready" => Some(LinkStatus::Ready),
            "failed" => Some(LinkStatus::Failed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct StoredLink {
    pub id: Uuid,
    pub entry_id: Uuid,
    pub url_enc: Vec<u8>,
    pub meta_enc: Option<Vec<u8>>,
    pub image_media_id: Option<Uuid>,
    pub favicon_media_id: Option<Uuid>,
    pub status: LinkStatus,
    pub created_at: OffsetDateTime,
}

#[async_trait]
pub trait LinkRepository: Send + Sync {
    async fn insert(&self, l: &StoredLink) -> Result<(), DomainError>;
    async fn list_for_entry(
        &self,
        user_id: Uuid,
        entry_id: Uuid,
    ) -> Result<Vec<StoredLink>, DomainError>;
    async fn finish(
        &self,
        id: Uuid,
        status: LinkStatus,
        meta_enc: Option<&[u8]>,
        image_media_id: Option<Uuid>,
        favicon_media_id: Option<Uuid>,
    ) -> Result<(), DomainError>;
    /// Returns the entry id of the deleted card.
    async fn delete(&self, user_id: Uuid, id: Uuid) -> Result<Option<Uuid>, DomainError>;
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

/// Outbound HTTP to user-supplied URLs, hardened against SSRF.
#[async_trait]
pub trait LinkFetcher: Send + Sync {
    async fn page(&self, url: &str) -> Result<PageMeta, DomainError>;
    async fn image(&self, url: &str) -> Result<Vec<u8>, DomainError>;
}
