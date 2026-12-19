use async_trait::async_trait;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use super::pg_users::db_err;
use crate::domain::DomainError;
use crate::domain::media::{MediaRepository, StoredMedia};

pub struct PgMediaRepository(pub PgPool);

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
    thumb_key: String,
    caption_enc: Option<Vec<u8>>,
    created_at: OffsetDateTime,
}

impl TryFrom<MediaRow> for StoredMedia {
    type Error = DomainError;
    fn try_from(r: MediaRow) -> Result<Self, DomainError> {
        Ok(StoredMedia {
            entry_id: r
                .entry_id
                .ok_or_else(|| DomainError::internal("media without entry"))?,
            id: r.id,
            user_id: r.user_id,
            mime: r.mime,
            size_bytes: r.size_bytes,
            width: r.width.unwrap_or(0),
            height: r.height.unwrap_or(0),
            storage_key: r.storage_key,
            thumb_key: r.thumb_key,
            caption_enc: r.caption_enc,
            created_at: r.created_at,
        })
    }
}

macro_rules! media_sql {
    ($head:literal, $rest:literal) => {
        concat!(
            $head,
            " id, user_id, entry_id, mime, size_bytes, width, height, storage_key, thumb_key, ",
            "caption_enc, created_at ",
            $rest
        )
    };
}

fn rows(rows: Vec<MediaRow>) -> Result<Vec<StoredMedia>, DomainError> {
    rows.into_iter().map(StoredMedia::try_from).collect()
}

#[async_trait]
impl MediaRepository for PgMediaRepository {
    async fn insert(&self, m: &StoredMedia) -> Result<(), DomainError> {
        let res = sqlx::query(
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
        .await;
        match res {
            Ok(_) => Ok(()),
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
                Err(DomainError::Conflict("media id already exists"))
            }
            Err(e) => Err(db_err(e)),
        }
    }

    async fn get_for(&self, user_id: Uuid, id: Uuid) -> Result<Option<StoredMedia>, DomainError> {
        sqlx::query_as::<_, MediaRow>(media_sql!(
            "SELECT",
            "FROM media WHERE id = $1 AND user_id = $2"
        ))
        .bind(id)
        .bind(user_id)
        .fetch_optional(&self.0)
        .await
        .map_err(db_err)?
        .map(StoredMedia::try_from)
        .transpose()
    }

    async fn list_for_entry(
        &self,
        user_id: Uuid,
        entry_id: Uuid,
    ) -> Result<Vec<StoredMedia>, DomainError> {
        rows(
            sqlx::query_as::<_, MediaRow>(media_sql!(
                "SELECT",
                "FROM media WHERE user_id = $1 AND entry_id = $2 ORDER BY created_at"
            ))
            .bind(user_id)
            .bind(entry_id)
            .fetch_all(&self.0)
            .await
            .map_err(db_err)?,
        )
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
        sqlx::query_as::<_, MediaRow>(media_sql!(
            "DELETE FROM media WHERE id = $1 AND user_id = $2 RETURNING",
            ""
        ))
        .bind(id)
        .bind(user_id)
        .fetch_optional(&self.0)
        .await
        .map_err(db_err)?
        .map(StoredMedia::try_from)
        .transpose()
    }

    async fn known_keys(&self, keys: &[String]) -> Result<Vec<String>, DomainError> {
        let rows: Vec<(String,)> = sqlx::query_as(
            "SELECT k FROM unnest($1::text[]) AS k
             WHERE EXISTS (SELECT 1 FROM media WHERE storage_key = k OR thumb_key = k)
                OR (k LIKE '%/avatar.bin' AND EXISTS (SELECT 1 FROM users u
                    WHERE u.id::text = split_part(k, '/', 1) AND u.avatar_version IS NOT NULL))",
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
