//! Photo attachments and link previews under end-to-end encryption. The client encrypts the
//! original, its thumbnail and the caption; the server stores and returns opaque bytes. Link
//! previews are fetched on request and handed back without being stored.
use std::sync::Arc;

use serde::Serialize;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use super::b64;
use crate::domain::DomainError;
use crate::domain::entry::EntryRepository;
use crate::domain::events::{Actor, Event, EventBus};
use crate::domain::media::{BlobStore, LinkFetcher, MediaRepository, PageMeta, StoredMedia};

/// Plaintext originals are capped at 15 MB by the client; this allows for AES-GCM overhead.
pub const MAX_UPLOAD_BYTES: usize = 15 * 1024 * 1024 + 1024;
const MAX_THUMB_BYTES: usize = 2 * 1024 * 1024;
const MAX_CAPTION_ENC: usize = 4 * 1024;
const MAX_URL: usize = 2048;
const MIMES: &[&str] = &["image/jpeg", "image/png", "image/webp", "image/gif"];
/// Orphans younger than this are left alone (an upload may still be in flight).
const GC_GRACE: Duration = Duration::hours(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    Original,
    Thumb,
}

impl Variant {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "original" => Some(Variant::Original),
            "thumb" => Some(Variant::Thumb),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaDto {
    pub id: Uuid,
    pub entry_id: Uuid,
    /// Type of the *plaintext* image, reported by the client (used to build a Blob).
    pub mime: String,
    pub size_bytes: i64,
    pub width: i32,
    pub height: i32,
    #[serde(with = "b64::option")]
    pub caption_enc: Option<Vec<u8>>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

impl From<StoredMedia> for MediaDto {
    fn from(m: StoredMedia) -> Self {
        Self {
            id: m.id,
            entry_id: m.entry_id,
            mime: m.mime,
            size_bytes: m.size_bytes,
            width: m.width,
            height: m.height,
            caption_enc: m.caption_enc,
            created_at: m.created_at,
        }
    }
}

pub struct Upload {
    pub id: Uuid,
    pub entry_id: Uuid,
    pub mime: String,
    pub width: i32,
    pub height: i32,
    pub caption_enc: Option<Vec<u8>>,
    pub original: Vec<u8>,
    pub thumb: Vec<u8>,
}

#[derive(Debug, Serialize)]
pub struct LinkPreview {
    #[serde(flatten)]
    pub meta: PageMeta,
    /// Image bytes so the client can encrypt and attach them; never stored by the server.
    #[serde(with = "b64::option")]
    pub image: Option<Vec<u8>>,
    #[serde(with = "b64::option")]
    pub icon: Option<Vec<u8>>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct GcReport {
    pub blobs: usize,
}

pub struct MediaService {
    pub entries: Arc<dyn EntryRepository>,
    pub media: Arc<dyn MediaRepository>,
    pub blobs: Arc<dyn BlobStore>,
    pub fetcher: Arc<dyn LinkFetcher>,
    pub events: Arc<dyn EventBus>,
}

fn invalid(msg: impl Into<String>) -> DomainError {
    DomainError::Validation(msg.into())
}

fn check(name: &str, bytes: &[u8], max: usize) -> Result<(), DomainError> {
    if bytes.is_empty() || bytes.len() > max {
        return Err(invalid(format!("{name} must be 1 to {max} bytes")));
    }
    Ok(())
}

impl MediaService {
    async fn own_entry(&self, user_id: Uuid, entry_id: Uuid) -> Result<(), DomainError> {
        self.entries
            .get(user_id, entry_id)
            .await?
            .map(|_| ())
            .ok_or(DomainError::NotFound)
    }

    async fn emit(&self, actor: &Actor, kind: &'static str, entry_id: Uuid, media_id: Uuid) {
        let event = Event {
            kind,
            id: Some(entry_id),
            version: None,
            origin: actor.origin.clone(),
            patch: serde_json::json!({ "media_id": media_id }),
        };
        if let Err(e) = self.events.publish(actor.user_id, &event).await {
            tracing::warn!(error = %e, event = kind, "event publish failed");
        }
    }

    pub async fn upload(&self, actor: &Actor, u: Upload) -> Result<MediaDto, DomainError> {
        let user_id = actor.user_id;
        if !MIMES.contains(&u.mime.as_str()) {
            return Err(invalid("only JPEG, PNG, WebP and GIF images are allowed"));
        }
        if !(1..=20_000).contains(&u.width) || !(1..=20_000).contains(&u.height) {
            return Err(invalid("image dimensions out of range"));
        }
        check("original", &u.original, MAX_UPLOAD_BYTES)?;
        check("thumb", &u.thumb, MAX_THUMB_BYTES)?;
        if let Some(c) = &u.caption_enc {
            check("caption_enc", c, MAX_CAPTION_ENC)?;
        }
        self.own_entry(user_id, u.entry_id).await?;
        // Checked before writing files so a repeated id can never overwrite an existing photo.
        if self.media.get_for(user_id, u.id).await?.is_some() {
            return Err(DomainError::Conflict("media id already exists"));
        }

        let media = StoredMedia {
            id: u.id,
            user_id,
            entry_id: u.entry_id,
            mime: u.mime,
            size_bytes: u.original.len() as i64,
            width: u.width,
            height: u.height,
            storage_key: format!("{user_id}/{}.bin", u.id),
            thumb_key: format!("{user_id}/{}.thumb", u.id),
            caption_enc: u.caption_enc,
            created_at: OffsetDateTime::now_utc(),
        };
        self.blobs.put(&media.storage_key, &u.original).await?;
        self.blobs.put(&media.thumb_key, &u.thumb).await?;
        if let Err(e) = self.media.insert(&media).await {
            let _ = self.blobs.delete(&media.storage_key).await;
            let _ = self.blobs.delete(&media.thumb_key).await;
            return Err(e);
        }
        self.emit(actor, "media.added", media.entry_id, media.id)
            .await;
        Ok(media.into())
    }

    pub async fn list(&self, user_id: Uuid, entry_id: Uuid) -> Result<Vec<MediaDto>, DomainError> {
        self.own_entry(user_id, entry_id).await?;
        Ok(self
            .media
            .list_for_entry(user_id, entry_id)
            .await?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    pub async fn set_caption(
        &self,
        actor: &Actor,
        id: Uuid,
        caption_enc: Option<Vec<u8>>,
    ) -> Result<MediaDto, DomainError> {
        if let Some(c) = &caption_enc {
            check("caption_enc", c, MAX_CAPTION_ENC)?;
        }
        if !self
            .media
            .set_caption(actor.user_id, id, caption_enc.as_deref())
            .await?
        {
            return Err(DomainError::NotFound);
        }
        let m = self
            .media
            .get_for(actor.user_id, id)
            .await?
            .ok_or(DomainError::NotFound)?;
        self.emit(actor, "media.updated", m.entry_id, id).await;
        Ok(m.into())
    }

    pub async fn delete(&self, actor: &Actor, id: Uuid) -> Result<(), DomainError> {
        let m = self
            .media
            .delete(actor.user_id, id)
            .await?
            .ok_or(DomainError::NotFound)?;
        // Row first, then files: a crash in between leaves an orphan file for the GC, never a
        // row pointing at a missing file.
        let _ = self.blobs.delete(&m.storage_key).await;
        let _ = self.blobs.delete(&m.thumb_key).await;
        self.emit(actor, "media.removed", m.entry_id, id).await;
        Ok(())
    }

    /// Ciphertext of the original or thumbnail; only its owner can fetch it.
    pub async fn download(
        &self,
        user_id: Uuid,
        id: Uuid,
        variant: Variant,
    ) -> Result<Vec<u8>, DomainError> {
        let m = self
            .media
            .get_for(user_id, id)
            .await?
            .ok_or(DomainError::NotFound)?;
        let key = match variant {
            Variant::Original => &m.storage_key,
            Variant::Thumb => &m.thumb_key,
        };
        self.blobs.get(key).await?.ok_or(DomainError::NotFound)
    }

    /// Fetches page metadata and images for a URL the user pasted. The URL and results only
    /// pass through memory; the client encrypts what it keeps.
    pub async fn preview(&self, url: &str) -> Result<LinkPreview, DomainError> {
        let url = url.trim();
        if url.len() > MAX_URL || !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err(invalid("link must be an http(s) URL up to 2048 characters"));
        }
        let meta = self.fetcher.page(url).await?;
        let image = match &meta.image_url {
            Some(u) => self.fetcher.image(u).await.ok(),
            None => None,
        };
        let icon = match &meta.icon_url {
            Some(u) => self.fetcher.image(u).await.ok(),
            None => None,
        };
        Ok(LinkPreview { meta, image, icon })
    }

    /// Deletes files that no media row points at (left by entry or account deletion, which
    /// cascade rows but cannot touch disk).
    pub async fn gc(&self) -> Result<GcReport, DomainError> {
        self.gc_older_than(GC_GRACE).await
    }

    pub async fn gc_older_than(&self, grace: Duration) -> Result<GcReport, DomainError> {
        let mut report = GcReport::default();
        let old: Vec<String> = self
            .blobs
            .list()
            .await?
            .into_iter()
            .filter(|(_, age)| *age >= grace.whole_seconds().max(0) as u64)
            .map(|(k, _)| k)
            .collect();
        for chunk in old.chunks(500) {
            let known = self.media.known_keys(chunk).await?;
            for key in chunk.iter().filter(|k| !known.contains(k)) {
                self.blobs.delete(key).await?;
                report.blobs += 1;
            }
        }
        Ok(report)
    }
}
