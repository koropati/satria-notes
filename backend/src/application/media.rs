//! Photo attachments and link preview cards. Files are encrypted with the owner's key before
//! they touch disk; `<img>`-friendly access uses short-lived HMAC-signed URLs.
use std::sync::Arc;

use hmac::{Hmac, KeyInit, Mac};
use serde::Serialize;
use sha2::Sha256;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::domain::auth::UserRepository;
use crate::domain::entry::EntryRepository;
use crate::domain::events::{Actor, Event, EventBus};
use crate::domain::media::{
    BlobStore, ImageProcessor, LinkFetcher, LinkRepository, LinkStatus, MediaRepository, PageMeta,
    StoredLink, StoredMedia,
};
use crate::domain::{Cipher, DomainError};

pub const MAX_UPLOAD_BYTES: usize = 15 * 1024 * 1024;
const MAX_CAPTION: usize = 500;
const MAX_URL: usize = 2048;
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

    fn as_str(self) -> &'static str {
        match self {
            Variant::Original => "original",
            Variant::Thumb => "thumb",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaDto {
    pub id: Uuid,
    pub entry_id: Option<Uuid>,
    pub mime: String,
    pub size_bytes: i64,
    pub width: i32,
    pub height: i32,
    pub caption: Option<String>,
    /// Relative, signed, valid for at least an hour.
    pub url: String,
    pub thumb_url: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Serialize)]
pub struct LinkDto {
    pub id: Uuid,
    pub entry_id: Uuid,
    pub url: String,
    pub status: &'static str,
    #[serde(flatten)]
    pub meta: PageMeta,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

pub struct Served {
    pub mime: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct GcReport {
    pub rows: usize,
    pub blobs: usize,
}

pub struct MediaService {
    pub users: Arc<dyn UserRepository>,
    pub entries: Arc<dyn EntryRepository>,
    pub media: Arc<dyn MediaRepository>,
    pub links: Arc<dyn LinkRepository>,
    pub blobs: Arc<dyn BlobStore>,
    pub images: Arc<dyn ImageProcessor>,
    pub fetcher: Arc<dyn LinkFetcher>,
    pub cipher: Arc<dyn Cipher>,
    pub events: Arc<dyn EventBus>,
    pub url_key: Vec<u8>,
}

fn aad(kind: &str, id: Uuid) -> Vec<u8> {
    format!("{kind}:{id}").into_bytes()
}

fn invalid(msg: impl Into<String>) -> DomainError {
    DomainError::Validation(msg.into())
}

impl MediaService {
    async fn salt(&self, user_id: Uuid) -> Result<Vec<u8>, DomainError> {
        self.users
            .key_salt(user_id)
            .await?
            .ok_or(DomainError::Unauthorized)
    }

    async fn own_entry(&self, user_id: Uuid, entry_id: Uuid) -> Result<(), DomainError> {
        self.entries
            .get(user_id, entry_id)
            .await?
            .map(|_| ())
            .ok_or(DomainError::NotFound)
    }

    async fn emit(
        &self,
        actor: &Actor,
        kind: &'static str,
        entry_id: Uuid,
        patch: serde_json::Value,
    ) {
        let event = Event {
            kind,
            id: Some(entry_id),
            version: None,
            origin: actor.origin.clone(),
            patch,
        };
        if let Err(e) = self.events.publish(actor.user_id, &event).await {
            tracing::warn!(error = %e, event = kind, "event publish failed");
        }
    }

    fn signature(&self, id: Uuid, variant: Variant, exp: i64) -> String {
        let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(&self.url_key) else {
            unreachable!("HMAC accepts keys of any length");
        };
        mac.update(format!("{id}:{}:{exp}", variant.as_str()).as_bytes());
        hex::encode(&mac.finalize().into_bytes()[..16])
    }

    /// Expiry is rounded up to the next full hour (+1 h) so the URL, and thus the browser
    /// cache entry, stays the same for a while.
    pub fn signed_url(&self, id: Uuid, variant: Variant) -> String {
        let now = OffsetDateTime::now_utc().unix_timestamp();
        let exp = (now / 3600 + 2) * 3600;
        format!(
            "/api/v1/media/{id}/{}?exp={exp}&sig={}",
            variant.as_str(),
            self.signature(id, variant, exp)
        )
    }

    fn dto(&self, salt: &[u8], m: StoredMedia) -> Result<MediaDto, DomainError> {
        let caption = m
            .caption_enc
            .as_deref()
            .map(|c| self.cipher.decrypt(salt, &aad("media:caption", m.id), c))
            .transpose()?
            .map(|c| String::from_utf8(c).map_err(DomainError::internal))
            .transpose()?;
        Ok(MediaDto {
            url: self.signed_url(m.id, Variant::Original),
            thumb_url: self.signed_url(m.id, Variant::Thumb),
            id: m.id,
            entry_id: m.entry_id,
            mime: m.mime,
            size_bytes: m.size_bytes,
            width: m.width,
            height: m.height,
            caption,
            created_at: m.created_at,
        })
    }

    /// Validates, thumbnails, encrypts and stores an image. Blobs are removed again if the
    /// database insert fails, so a failed upload leaves nothing behind.
    async fn store(
        &self,
        user_id: Uuid,
        salt: &[u8],
        entry_id: Option<Uuid>,
        caption: Option<&str>,
        bytes: Vec<u8>,
    ) -> Result<StoredMedia, DomainError> {
        if bytes.len() > MAX_UPLOAD_BYTES {
            return Err(invalid("images are limited to 15 MB"));
        }
        let images = Arc::clone(&self.images);
        let (processed, bytes) =
            tokio::task::spawn_blocking(move || images.process(&bytes).map(|p| (p, bytes)))
                .await
                .map_err(DomainError::internal)??;

        let id = Uuid::now_v7();
        let media = StoredMedia {
            id,
            user_id,
            entry_id,
            mime: processed.mime.into(),
            size_bytes: bytes.len() as i64,
            width: processed.width as i32,
            height: processed.height as i32,
            storage_key: format!("{user_id}/{id}.bin"),
            thumb_key: format!("{user_id}/{id}.thumb"),
            caption_enc: caption
                .map(|c| {
                    self.cipher
                        .encrypt(salt, &aad("media:caption", id), c.as_bytes())
                })
                .transpose()?,
            created_at: OffsetDateTime::now_utc(),
        };
        let original = self
            .cipher
            .encrypt(salt, &aad("media:original", id), &bytes)?;
        let thumb = self
            .cipher
            .encrypt(salt, &aad("media:thumb", id), &processed.thumb_webp)?;
        self.blobs.put(&media.storage_key, &original).await?;
        self.blobs.put(&media.thumb_key, &thumb).await?;
        if let Err(e) = self.media.insert(&media).await {
            let _ = self.blobs.delete(&media.storage_key).await;
            let _ = self.blobs.delete(&media.thumb_key).await;
            return Err(e);
        }
        Ok(media)
    }

    pub async fn upload(
        &self,
        actor: &Actor,
        entry_id: Uuid,
        caption: Option<String>,
        bytes: Vec<u8>,
    ) -> Result<MediaDto, DomainError> {
        let user_id = actor.user_id;
        let caption = caption
            .map(|c| c.trim().to_owned())
            .filter(|c| !c.is_empty());
        if caption
            .as_ref()
            .is_some_and(|c| c.chars().count() > MAX_CAPTION)
        {
            return Err(invalid(format!(
                "captions are limited to {MAX_CAPTION} characters"
            )));
        }
        self.own_entry(user_id, entry_id).await?;
        let salt = self.salt(user_id).await?;
        let stored = self
            .store(user_id, &salt, Some(entry_id), caption.as_deref(), bytes)
            .await?;
        let patch = serde_json::json!({ "media_id": stored.id });
        self.emit(actor, "media.added", entry_id, patch).await;
        self.dto(&salt, stored)
    }

    pub async fn list(&self, user_id: Uuid, entry_id: Uuid) -> Result<Vec<MediaDto>, DomainError> {
        self.own_entry(user_id, entry_id).await?;
        let salt = self.salt(user_id).await?;
        self.media
            .list_for_entry(user_id, entry_id)
            .await?
            .into_iter()
            .map(|m| self.dto(&salt, m))
            .collect()
    }

    pub async fn set_caption(
        &self,
        actor: &Actor,
        id: Uuid,
        caption: Option<String>,
    ) -> Result<MediaDto, DomainError> {
        let user_id = actor.user_id;
        let caption = caption
            .map(|c| c.trim().to_owned())
            .filter(|c| !c.is_empty());
        if caption
            .as_ref()
            .is_some_and(|c| c.chars().count() > MAX_CAPTION)
        {
            return Err(invalid(format!(
                "captions are limited to {MAX_CAPTION} characters"
            )));
        }
        let salt = self.salt(user_id).await?;
        let enc = caption
            .map(|c| {
                self.cipher
                    .encrypt(&salt, &aad("media:caption", id), c.as_bytes())
            })
            .transpose()?;
        if !self.media.set_caption(user_id, id, enc.as_deref()).await? {
            return Err(DomainError::NotFound);
        }
        let m = self
            .media
            .get_for(user_id, id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if let Some(entry_id) = m.entry_id {
            let patch = serde_json::json!({ "media_id": id });
            self.emit(actor, "media.updated", entry_id, patch).await;
        }
        self.dto(&salt, m)
    }

    pub async fn delete(&self, actor: &Actor, id: Uuid) -> Result<(), DomainError> {
        let m = self
            .media
            .delete(actor.user_id, id)
            .await?
            .ok_or(DomainError::NotFound)?;
        // Row first, then files: a crash in between leaves an orphan blob for GC, never a
        // row pointing at a missing file.
        let _ = self.blobs.delete(&m.storage_key).await;
        let _ = self.blobs.delete(&m.thumb_key).await;
        if let Some(entry_id) = m.entry_id {
            let patch = serde_json::json!({ "media_id": id });
            self.emit(actor, "media.removed", entry_id, patch).await;
        }
        Ok(())
    }

    /// Serves a signed URL. The signature is the authorization: it was only handed to the owner.
    pub async fn serve(
        &self,
        id: Uuid,
        variant: Variant,
        exp: i64,
        sig: &str,
    ) -> Result<Served, DomainError> {
        let denied = DomainError::Forbidden("link expired or invalid");
        let expected = self.signature(id, variant, exp);
        let valid: bool = subtle::ConstantTimeEq::ct_eq(expected.as_bytes(), sig.as_bytes()).into();
        if !valid || exp < OffsetDateTime::now_utc().unix_timestamp() {
            return Err(denied);
        }
        let m = self.media.get(id).await?.ok_or(DomainError::NotFound)?;
        let salt = self.salt(m.user_id).await?;
        let (key, kind, mime) = match variant {
            Variant::Original => (&m.storage_key, "media:original", m.mime.clone()),
            Variant::Thumb => (&m.thumb_key, "media:thumb", "image/webp".to_owned()),
        };
        let enc = self.blobs.get(key).await?.ok_or(DomainError::NotFound)?;
        Ok(Served {
            mime,
            bytes: self.cipher.decrypt(&salt, &aad(kind, id), &enc)?,
        })
    }

    pub async fn add_link(
        self: &Arc<Self>,
        actor: &Actor,
        entry_id: Uuid,
        url: &str,
    ) -> Result<LinkDto, DomainError> {
        let url = url.trim().to_owned();
        if url.len() > MAX_URL || !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err(invalid("link must be an http(s) URL up to 2048 characters"));
        }
        self.own_entry(actor.user_id, entry_id).await?;
        let salt = self.salt(actor.user_id).await?;
        let id = Uuid::now_v7();
        let link = StoredLink {
            id,
            entry_id,
            url_enc: self
                .cipher
                .encrypt(&salt, &aad("link:url", id), url.as_bytes())?,
            meta_enc: None,
            image_media_id: None,
            favicon_media_id: None,
            status: LinkStatus::Pending,
            created_at: OffsetDateTime::now_utc(),
        };
        self.links.insert(&link).await?;

        let svc = Arc::clone(self);
        let actor = actor.clone();
        let (task_url, task_salt) = (url.clone(), salt.clone());
        tokio::spawn(async move {
            svc.resolve_link(&actor, entry_id, id, &task_url, &task_salt)
                .await
        });

        Ok(LinkDto {
            id: link.id,
            entry_id,
            url,
            status: LinkStatus::Pending.as_str(),
            meta: PageMeta::default(),
            created_at: link.created_at,
        })
    }

    async fn preview_image(&self, user_id: Uuid, salt: &[u8], url: Option<&str>) -> Option<Uuid> {
        let bytes = self.fetcher.image(url?).await.ok()?;
        self.store(user_id, salt, None, None, bytes)
            .await
            .ok()
            .map(|m| m.id)
    }

    async fn resolve_link(&self, actor: &Actor, entry_id: Uuid, id: Uuid, url: &str, salt: &[u8]) {
        let (status, meta_enc, image, icon) = match self.fetcher.page(url).await {
            Ok(meta) => {
                let image = self
                    .preview_image(actor.user_id, salt, meta.image_url.as_deref())
                    .await;
                let icon = self
                    .preview_image(actor.user_id, salt, meta.icon_url.as_deref())
                    .await;
                let enc = serde_json::to_vec(&meta)
                    .map_err(DomainError::internal)
                    .and_then(|json| {
                        Ok(self.cipher.encrypt(salt, &aad("link:meta", id), &json)?)
                    });
                match enc {
                    Ok(enc) => (LinkStatus::Ready, Some(enc), image, icon),
                    Err(_) => (LinkStatus::Failed, None, None, None),
                }
            }
            Err(e) => {
                tracing::info!(error = %e, "link preview failed");
                (LinkStatus::Failed, None, None, None)
            }
        };
        if let Err(e) = self
            .links
            .finish(id, status, meta_enc.as_deref(), image, icon)
            .await
        {
            tracing::warn!(error = %e, "saving link preview failed");
            return;
        }
        let patch = serde_json::json!({ "link_id": id, "status": status.as_str() });
        self.emit(actor, "link.ready", entry_id, patch).await;
    }

    pub async fn list_links(
        &self,
        user_id: Uuid,
        entry_id: Uuid,
    ) -> Result<Vec<LinkDto>, DomainError> {
        let salt = self.salt(user_id).await?;
        self.links
            .list_for_entry(user_id, entry_id)
            .await?
            .into_iter()
            .map(|l| {
                let url = self
                    .cipher
                    .decrypt(&salt, &aad("link:url", l.id), &l.url_enc)?;
                let mut meta: PageMeta = match &l.meta_enc {
                    Some(m) => serde_json::from_slice(&self.cipher.decrypt(
                        &salt,
                        &aad("link:meta", l.id),
                        m,
                    )?)
                    .map_err(DomainError::internal)?,
                    None => PageMeta::default(),
                };
                // Never hand out third-party image URLs: the client loads our stored copies.
                meta.image_url = l.image_media_id.map(|m| self.signed_url(m, Variant::Thumb));
                meta.icon_url = l
                    .favicon_media_id
                    .map(|m| self.signed_url(m, Variant::Thumb));
                Ok(LinkDto {
                    id: l.id,
                    entry_id: l.entry_id,
                    url: String::from_utf8(url).map_err(DomainError::internal)?,
                    status: l.status.as_str(),
                    meta,
                    created_at: l.created_at,
                })
            })
            .collect()
    }

    pub async fn delete_link(&self, actor: &Actor, id: Uuid) -> Result<(), DomainError> {
        let entry_id = self
            .links
            .delete(actor.user_id, id)
            .await?
            .ok_or(DomainError::NotFound)?;
        self.emit(
            actor,
            "link.removed",
            entry_id,
            serde_json::json!({ "link_id": id }),
        )
        .await;
        Ok(())
    }

    /// Removes preview images no card uses any more, and files with no media row (left behind
    /// by entry/user deletion, which cascades rows but cannot touch disk).
    pub async fn gc(&self) -> Result<GcReport, DomainError> {
        self.gc_older_than(GC_GRACE).await
    }

    pub async fn gc_older_than(&self, grace: Duration) -> Result<GcReport, DomainError> {
        let mut report = GcReport::default();
        for m in self
            .media
            .delete_unreferenced(OffsetDateTime::now_utc() - grace)
            .await?
        {
            report.rows += 1;
            let _ = self.blobs.delete(&m.storage_key).await;
            let _ = self.blobs.delete(&m.thumb_key).await;
        }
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
