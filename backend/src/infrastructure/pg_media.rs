use async_trait::async_trait;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use super::pg_users::db_err;
use crate::domain::DomainError;
use crate::domain::media::{LinkRepository, LinkStatus, MediaRepository, StoredLink, StoredMedia};

pub struct PgMediaRepository(pub PgPool);
pub struct PgLinkRepository(pub PgPool);

#[derive(sqlx::FromRow)]
struct MediaRow {
    id: Uuid,
    user_id: Uuid,
    entry_id: Option<Uuid>,
    mime: String,
    size_bytes: i64,
    width: Option<i32>,
    height: Option<i32>,
    storage_key: String,
    thumb_key: Option<String>,
    caption_enc: Option<Vec<u8>>,
    created_at: OffsetDateTime,
}

impl From<MediaRow> for StoredMedia {
    fn from(r: MediaRow) -> Self {
        StoredMedia {
            id: r.id,
            user_id: r.user_id,
            entry_id: r.entry_id,
            mime: r.mime,
            size_bytes: r.size_bytes,
            width: r.width.unwrap_or(0),
            height: r.height.unwrap_or(0),
            storage_key: r.storage_key,
            thumb_key: r.thumb_key.unwrap_or_default(),
            caption_enc: r.caption_enc,
            created_at: r.created_at,
        }
    }
}

macro_rules! media_sql {
    ($rest:literal) => {
        concat!(
            "SELECT id, user_id, entry_id, mime, size_bytes, width, height, storage_key, ",
            "thumb_key, caption_enc, created_at FROM media ",
            $rest
        )
    };
}

#[async_trait]
impl MediaRepository for PgMediaRepository {
    async fn insert(&self, m: &StoredMedia) -> Result<(), DomainError> {
        sqlx::query(
            "INSERT INTO media (id, user_id, entry_id, mime, size_bytes, width, height,
                                storage_key, thumb_key, caption_enc, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        )
        .bind(m.id)
        .bind(m.user_id)
        .bind(m.entry_id)
        .bind(&m.mime)
        .bind(m.size_bytes)
        .bind(m.width)
        .bind(m.height)
        .bind(&m.storage_key)
        .bind(&m.thumb_key)
        .bind(&m.caption_enc)
        .bind(m.created_at)
        .execute(&self.0)
        .await
        .map(|_| ())
        .map_err(db_err)
    }

    async fn get(&self, id: Uuid) -> Result<Option<StoredMedia>, DomainError> {
        Ok(sqlx::query_as::<_, MediaRow>(media_sql!("WHERE id = $1"))
            .bind(id)
            .fetch_optional(&self.0)
            .await
            .map_err(db_err)?
            .map(Into::into))
    }

    async fn get_for(&self, user_id: Uuid, id: Uuid) -> Result<Option<StoredMedia>, DomainError> {
        Ok(
            sqlx::query_as::<_, MediaRow>(media_sql!("WHERE id = $1 AND user_id = $2"))
                .bind(id)
                .bind(user_id)
                .fetch_optional(&self.0)
                .await
                .map_err(db_err)?
                .map(Into::into),
        )
    }

    async fn list_for_entry(
        &self,
        user_id: Uuid,
        entry_id: Uuid,
    ) -> Result<Vec<StoredMedia>, DomainError> {
        Ok(sqlx::query_as::<_, MediaRow>(media_sql!(
            "WHERE user_id = $1 AND entry_id = $2 ORDER BY created_at"
        ))
        .bind(user_id)
        .bind(entry_id)
        .fetch_all(&self.0)
        .await
        .map_err(db_err)?
        .into_iter()
        .map(Into::into)
        .collect())
    }

    async fn set_caption(
        &self,
        user_id: Uuid,
        id: Uuid,
        caption_enc: Option<&[u8]>,
    ) -> Result<bool, DomainError> {
        let res = sqlx::query("UPDATE media SET caption_enc = $3 WHERE id = $1 AND user_id = $2")
            .bind(id)
            .bind(user_id)
            .bind(caption_enc)
            .execute(&self.0)
            .await
            .map_err(db_err)?;
        Ok(res.rows_affected() == 1)
    }

    async fn delete(&self, user_id: Uuid, id: Uuid) -> Result<Option<StoredMedia>, DomainError> {
        Ok(sqlx::query_as::<_, MediaRow>(
            "DELETE FROM media WHERE id = $1 AND user_id = $2 RETURNING id, user_id, entry_id, \
             mime, size_bytes, width, height, storage_key, thumb_key, caption_enc, created_at",
        )
        .bind(id)
        .bind(user_id)
        .fetch_optional(&self.0)
        .await
        .map_err(db_err)?
        .map(Into::into))
    }

    async fn delete_unreferenced(
        &self,
        before: OffsetDateTime,
    ) -> Result<Vec<StoredMedia>, DomainError> {
        Ok(sqlx::query_as::<_, MediaRow>(
            "DELETE FROM media m WHERE m.entry_id IS NULL AND m.created_at < $1
               AND NOT EXISTS (SELECT 1 FROM link_previews lp
                               WHERE lp.image_media_id = m.id OR lp.favicon_media_id = m.id)
             RETURNING id, user_id, entry_id, mime, size_bytes, width, height, storage_key,
                       thumb_key, caption_enc, created_at",
        )
        .bind(before)
        .fetch_all(&self.0)
        .await
        .map_err(db_err)?
        .into_iter()
        .map(Into::into)
        .collect())
    }

    async fn known_keys(&self, keys: &[String]) -> Result<Vec<String>, DomainError> {
        let rows: Vec<(String,)> = sqlx::query_as(
            "SELECT k FROM unnest($1::text[]) AS k
             WHERE EXISTS (SELECT 1 FROM media WHERE storage_key = k OR thumb_key = k)",
        )
        .bind(keys.to_vec())
        .fetch_all(&self.0)
        .await
        .map_err(db_err)?;
        Ok(rows.into_iter().map(|r| r.0).collect())
    }

    async fn total_bytes(&self) -> Result<i64, DomainError> {
        let (n,): (Option<i64>,) = sqlx::query_as("SELECT sum(size_bytes)::bigint FROM media")
            .fetch_one(&self.0)
            .await
            .map_err(db_err)?;
        Ok(n.unwrap_or(0))
    }
}

#[derive(sqlx::FromRow)]
struct LinkRow {
    id: Uuid,
    entry_id: Uuid,
    url_enc: Vec<u8>,
    meta_enc: Option<Vec<u8>>,
    image_media_id: Option<Uuid>,
    favicon_media_id: Option<Uuid>,
    status: String,
    created_at: OffsetDateTime,
}

#[async_trait]
impl LinkRepository for PgLinkRepository {
    async fn insert(&self, l: &StoredLink) -> Result<(), DomainError> {
        sqlx::query(
            "INSERT INTO link_previews (id, entry_id, url_enc, meta_enc, status, created_at)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(l.id)
        .bind(l.entry_id)
        .bind(&l.url_enc)
        .bind(&l.meta_enc)
        .bind(l.status.as_str())
        .bind(l.created_at)
        .execute(&self.0)
        .await
        .map(|_| ())
        .map_err(db_err)
    }

    async fn list_for_entry(
        &self,
        user_id: Uuid,
        entry_id: Uuid,
    ) -> Result<Vec<StoredLink>, DomainError> {
        let rows: Vec<LinkRow> = sqlx::query_as(
            "SELECT lp.id, lp.entry_id, lp.url_enc, lp.meta_enc, lp.image_media_id,
                    lp.favicon_media_id, lp.status, lp.created_at
             FROM link_previews lp JOIN entries e ON e.id = lp.entry_id
             WHERE e.user_id = $1 AND lp.entry_id = $2 ORDER BY lp.created_at",
        )
        .bind(user_id)
        .bind(entry_id)
        .fetch_all(&self.0)
        .await
        .map_err(db_err)?;
        rows.into_iter()
            .map(|r| {
                Ok(StoredLink {
                    status: LinkStatus::parse(&r.status)
                        .ok_or_else(|| DomainError::internal("bad link status"))?,
                    id: r.id,
                    entry_id: r.entry_id,
                    url_enc: r.url_enc,
                    meta_enc: r.meta_enc,
                    image_media_id: r.image_media_id,
                    favicon_media_id: r.favicon_media_id,
                    created_at: r.created_at,
                })
            })
            .collect()
    }

    async fn finish(
        &self,
        id: Uuid,
        status: LinkStatus,
        meta_enc: Option<&[u8]>,
        image_media_id: Option<Uuid>,
        favicon_media_id: Option<Uuid>,
    ) -> Result<(), DomainError> {
        sqlx::query(
            "UPDATE link_previews SET status = $2, meta_enc = $3, image_media_id = $4,
                    favicon_media_id = $5 WHERE id = $1",
        )
        .bind(id)
        .bind(status.as_str())
        .bind(meta_enc)
        .bind(image_media_id)
        .bind(favicon_media_id)
        .execute(&self.0)
        .await
        .map(|_| ())
        .map_err(db_err)
    }

    async fn delete(&self, user_id: Uuid, id: Uuid) -> Result<Option<Uuid>, DomainError> {
        let row: Option<(Uuid,)> = sqlx::query_as(
            "DELETE FROM link_previews lp USING entries e
             WHERE lp.id = $1 AND e.id = lp.entry_id AND e.user_id = $2 RETURNING lp.entry_id",
        )
        .bind(id)
        .bind(user_id)
        .fetch_optional(&self.0)
        .await
        .map_err(db_err)?;
        Ok(row.map(|r| r.0))
    }
}
