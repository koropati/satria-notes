use async_trait::async_trait;
use sqlx::{PgPool, Postgres, QueryBuilder};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use super::pg_users::db_err;
use crate::domain::entry::{
    DueReminder, EntryKind, EntryRepository, EntryView, LabelRepository, ListQuery, StoredEntry,
    StoredLabel,
};
use crate::domain::{BlindToken, DomainError};

pub struct PgEntryRepository(pub PgPool);
pub struct PgLabelRepository(pub PgPool);

#[derive(sqlx::FromRow)]
struct EntryRow {
    id: Uuid,
    user_id: Uuid,
    kind: String,
    title_enc: Vec<u8>,
    body_enc: Vec<u8>,
    color: Option<String>,
    pinned: bool,
    archived: bool,
    trashed_at: Option<OffsetDateTime>,
    entry_date: Option<Date>,
    reminder_at: Option<OffsetDateTime>,
    version: i32,
    label_ids: Vec<Uuid>,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
}

impl TryFrom<EntryRow> for StoredEntry {
    type Error = DomainError;
    fn try_from(r: EntryRow) -> Result<Self, DomainError> {
        Ok(StoredEntry {
            kind: EntryKind::parse(&r.kind).ok_or_else(|| DomainError::internal("bad kind"))?,
            id: r.id,
            user_id: r.user_id,
            title_enc: r.title_enc,
            body_enc: r.body_enc,
            color: r.color,
            pinned: r.pinned,
            archived: r.archived,
            trashed_at: r.trashed_at,
            entry_date: r.entry_date,
            reminder_at: r.reminder_at,
            version: r.version,
            label_ids: r.label_ids,
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
    }
}

const SELECT: &str = "SELECT e.id, e.user_id, e.kind::text AS kind, e.title_enc, e.body_enc, \
    e.color, e.pinned, e.archived, e.trashed_at, e.entry_date, e.reminder_at, e.version, \
    ARRAY(SELECT label_id FROM entry_labels el WHERE el.entry_id = e.id) AS label_ids, \
    e.created_at, e.updated_at FROM entries e ";

fn rows(rows: Vec<EntryRow>) -> Result<Vec<StoredEntry>, DomainError> {
    rows.into_iter().map(StoredEntry::try_from).collect()
}

fn token_bytes(tokens: &[BlindToken]) -> Vec<Vec<u8>> {
    tokens.iter().map(|t| t.to_vec()).collect()
}

async fn replace_tokens(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    user_id: Uuid,
    entry_id: Uuid,
    tokens: &[BlindToken],
) -> Result<(), DomainError> {
    sqlx::query("DELETE FROM search_tokens WHERE entry_id = $1")
        .bind(entry_id)
        .execute(&mut **tx)
        .await
        .map_err(db_err)?;
    sqlx::query(
        "INSERT INTO search_tokens (user_id, token, entry_id)
         SELECT $1, t, $2 FROM unnest($3::bytea[]) AS t ON CONFLICT DO NOTHING",
    )
    .bind(user_id)
    .bind(entry_id)
    .bind(token_bytes(tokens))
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

#[async_trait]
impl EntryRepository for PgEntryRepository {
    async fn fire_due(&self, limit: i64) -> Result<Vec<DueReminder>, DomainError> {
        // SKIP LOCKED: concurrent instances each claim different rows; none is sent twice.
        let rows: Vec<(Uuid, Uuid, Vec<u8>)> = sqlx::query_as(
            "UPDATE entries e SET reminder_fired_at = now()
             FROM (SELECT id FROM entries
                   WHERE reminder_at <= now() AND reminder_fired_at IS NULL AND trashed_at IS NULL
                   ORDER BY reminder_at LIMIT $1 FOR UPDATE SKIP LOCKED) due
             WHERE e.id = due.id
             RETURNING e.user_id, e.id, e.title_enc",
        )
        .bind(limit)
        .fetch_all(&self.0)
        .await
        .map_err(db_err)?;
        Ok(rows
            .into_iter()
            .map(|(user_id, entry_id, title_enc)| DueReminder {
                user_id,
                entry_id,
                title_enc,
            })
            .collect())
    }

    async fn insert(&self, e: &StoredEntry, tokens: &[BlindToken]) -> Result<(), DomainError> {
        let mut tx = self.0.begin().await.map_err(db_err)?;
        sqlx::query(
            "INSERT INTO entries (id, user_id, kind, title_enc, body_enc, color, pinned, archived,
                                  trashed_at, entry_date, version, created_at, updated_at,
                                  reminder_at)
             VALUES ($1, $2, $3::entry_kind, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)",
        )
        .bind(e.id)
        .bind(e.user_id)
        .bind(e.kind.as_str())
        .bind(&e.title_enc)
        .bind(&e.body_enc)
        .bind(&e.color)
        .bind(e.pinned)
        .bind(e.archived)
        .bind(e.trashed_at)
        .bind(e.entry_date)
        .bind(e.version)
        .bind(e.created_at)
        .bind(e.updated_at)
        .bind(e.reminder_at)
        .execute(&mut *tx)
        .await
        .map_err(|e| match e {
            // Ids come from the client (they are part of the ciphertext's associated data).
            sqlx::Error::Database(d) if d.is_unique_violation() => {
                DomainError::Conflict("an entry with this id already exists")
            }
            e => db_err(e),
        })?;
        replace_tokens(&mut tx, e.user_id, e.id, tokens).await?;
        tx.commit().await.map_err(db_err)
    }

    async fn get(&self, user_id: Uuid, id: Uuid) -> Result<Option<StoredEntry>, DomainError> {
        let mut q = QueryBuilder::<Postgres>::new(SELECT);
        q.push("WHERE e.user_id = ")
            .push_bind(user_id)
            .push(" AND e.id = ")
            .push_bind(id);
        q.build_query_as::<EntryRow>()
            .fetch_optional(&self.0)
            .await
            .map_err(db_err)?
            .map(StoredEntry::try_from)
            .transpose()
    }

    async fn update(
        &self,
        e: &StoredEntry,
        tokens: Option<&[BlindToken]>,
    ) -> Result<Option<StoredEntry>, DomainError> {
        let mut tx = self.0.begin().await.map_err(db_err)?;
        let updated = sqlx::query(
            "UPDATE entries SET title_enc = $3, body_enc = $4, color = $5, pinned = $6,
                    archived = $7, trashed_at = $8, entry_date = $9,
                    reminder_fired_at = CASE WHEN reminder_at IS DISTINCT FROM $11
                                             THEN NULL ELSE reminder_fired_at END,
                    reminder_at = $11,
                    version = version + 1, updated_at = now()
             WHERE id = $1 AND user_id = $2 AND version = $10",
        )
        .bind(e.id)
        .bind(e.user_id)
        .bind(&e.title_enc)
        .bind(&e.body_enc)
        .bind(&e.color)
        .bind(e.pinned)
        .bind(e.archived)
        .bind(e.trashed_at)
        .bind(e.entry_date)
        .bind(e.version)
        .bind(e.reminder_at)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?
        .rows_affected();
        if updated == 0 {
            return Ok(None);
        }
        if let Some(tokens) = tokens {
            replace_tokens(&mut tx, e.user_id, e.id, tokens).await?;
        }
        tx.commit().await.map_err(db_err)?;
        self.get(e.user_id, e.id).await
    }

    async fn list(&self, user_id: Uuid, q: &ListQuery) -> Result<Vec<StoredEntry>, DomainError> {
        let mut b = QueryBuilder::<Postgres>::new(SELECT);
        b.push("WHERE e.user_id = ").push_bind(user_id);
        match q.view {
            EntryView::Active => b.push(" AND e.trashed_at IS NULL AND NOT e.archived"),
            EntryView::Archived => b.push(" AND e.trashed_at IS NULL AND e.archived"),
            EntryView::Trash => b.push(" AND e.trashed_at IS NOT NULL"),
            EntryView::Reminders => {
                b.push(" AND e.trashed_at IS NULL AND e.reminder_at IS NOT NULL")
            }
        };
        if let Some(kind) = q.kind {
            b.push(" AND e.kind = ")
                .push_bind(kind.as_str())
                .push("::entry_kind");
        }
        if let Some(label) = q.label {
            b.push(" AND EXISTS (SELECT 1 FROM entry_labels el WHERE el.entry_id = e.id AND el.label_id = ")
                .push_bind(label)
                .push(")");
        }
        if let Some(c) = q.after {
            b.push(" AND (e.pinned, e.updated_at, e.id) < (")
                .push_bind(c.pinned)
                .push(", ")
                .push_bind(c.updated_at)
                .push(", ")
                .push_bind(c.id)
                .push(")");
        }
        b.push(" ORDER BY e.pinned DESC, e.updated_at DESC, e.id DESC LIMIT ")
            .push_bind(q.limit);
        rows(
            b.build_query_as::<EntryRow>()
                .fetch_all(&self.0)
                .await
                .map_err(db_err)?,
        )
    }

    async fn diary_range(
        &self,
        user_id: Uuid,
        from: Date,
        to: Date,
    ) -> Result<Vec<StoredEntry>, DomainError> {
        let mut b = QueryBuilder::<Postgres>::new(SELECT);
        b.push("WHERE e.user_id = ")
            .push_bind(user_id)
            .push(" AND e.kind = 'diary' AND e.trashed_at IS NULL AND e.entry_date BETWEEN ")
            .push_bind(from)
            .push(" AND ")
            .push_bind(to)
            .push(" ORDER BY e.entry_date DESC, e.created_at DESC LIMIT 500");
        rows(
            b.build_query_as::<EntryRow>()
                .fetch_all(&self.0)
                .await
                .map_err(db_err)?,
        )
    }

    async fn search(
        &self,
        user_id: Uuid,
        tokens: &[BlindToken],
        kind: Option<EntryKind>,
        limit: i64,
    ) -> Result<Vec<Uuid>, DomainError> {
        // Primary-key prefix scan on (user_id, token); an entry matches when it has every token.
        let ids: Vec<(Uuid,)> = sqlx::query_as(
            "SELECT e.id FROM entries e
             JOIN (SELECT entry_id FROM search_tokens
                   WHERE user_id = $1 AND token = ANY($2::bytea[])
                   GROUP BY entry_id HAVING count(*) = $3) m ON m.entry_id = e.id
             WHERE e.user_id = $1 AND e.trashed_at IS NULL
               AND ($4::entry_kind IS NULL OR e.kind = $4::entry_kind)
             ORDER BY e.updated_at DESC LIMIT $5",
        )
        .bind(user_id)
        .bind(token_bytes(tokens))
        .bind(tokens.len() as i64)
        .bind(kind.map(EntryKind::as_str))
        .bind(limit)
        .fetch_all(&self.0)
        .await
        .map_err(db_err)?;
        Ok(ids.into_iter().map(|r| r.0).collect())
    }

    async fn by_ids(&self, user_id: Uuid, ids: &[Uuid]) -> Result<Vec<StoredEntry>, DomainError> {
        let mut b = QueryBuilder::<Postgres>::new(SELECT);
        b.push("WHERE e.user_id = ")
            .push_bind(user_id)
            .push(" AND e.id = ANY(")
            .push_bind(ids.to_vec())
            .push(")");
        let mut found = rows(
            b.build_query_as::<EntryRow>()
                .fetch_all(&self.0)
                .await
                .map_err(db_err)?,
        )?;
        found.sort_by_key(|e| ids.iter().position(|id| *id == e.id));
        Ok(found)
    }

    async fn delete(&self, user_id: Uuid, id: Uuid) -> Result<bool, DomainError> {
        let res = sqlx::query("DELETE FROM entries WHERE id = $1 AND user_id = $2")
            .bind(id)
            .bind(user_id)
            .execute(&self.0)
            .await
            .map_err(db_err)?;
        Ok(res.rows_affected() == 1)
    }

    async fn empty_trash(&self, user_id: Uuid) -> Result<Vec<Uuid>, DomainError> {
        let ids: Vec<(Uuid,)> = sqlx::query_as(
            "DELETE FROM entries WHERE user_id = $1 AND trashed_at IS NOT NULL RETURNING id",
        )
        .bind(user_id)
        .fetch_all(&self.0)
        .await
        .map_err(db_err)?;
        Ok(ids.into_iter().map(|r| r.0).collect())
    }

    async fn set_labels(
        &self,
        user_id: Uuid,
        entry_id: Uuid,
        label_ids: &[Uuid],
    ) -> Result<Vec<Uuid>, DomainError> {
        let mut tx = self.0.begin().await.map_err(db_err)?;
        sqlx::query("DELETE FROM entry_labels WHERE entry_id = $1")
            .bind(entry_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        let kept: Vec<(Uuid,)> = sqlx::query_as(
            "INSERT INTO entry_labels (entry_id, label_id)
             SELECT $1, l.id FROM labels l WHERE l.user_id = $2 AND l.id = ANY($3)
             RETURNING label_id",
        )
        .bind(entry_id)
        .bind(user_id)
        .bind(label_ids.to_vec())
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(kept.into_iter().map(|r| r.0).collect())
    }
}

#[derive(sqlx::FromRow)]
struct LabelRow {
    id: Uuid,
    user_id: Uuid,
    name_enc: Vec<u8>,
    name_bidx: Vec<u8>,
    created_at: OffsetDateTime,
}

#[async_trait]
impl LabelRepository for PgLabelRepository {
    async fn list(&self, user_id: Uuid) -> Result<Vec<StoredLabel>, DomainError> {
        let rows: Vec<LabelRow> = sqlx::query_as(
            "SELECT id, user_id, name_enc, name_bidx, created_at FROM labels
             WHERE user_id = $1 ORDER BY created_at",
        )
        .bind(user_id)
        .fetch_all(&self.0)
        .await
        .map_err(db_err)?;
        rows.into_iter()
            .map(|r| {
                Ok(StoredLabel {
                    name_bidx: r
                        .name_bidx
                        .as_slice()
                        .try_into()
                        .map_err(|_| DomainError::internal("bad label index"))?,
                    id: r.id,
                    user_id: r.user_id,
                    name_enc: r.name_enc,
                    created_at: r.created_at,
                })
            })
            .collect()
    }

    async fn insert(&self, l: &StoredLabel) -> Result<(), DomainError> {
        sqlx::query(
            "INSERT INTO labels (id, user_id, name_enc, name_bidx, created_at) VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(l.id)
        .bind(l.user_id)
        .bind(&l.name_enc)
        .bind(l.name_bidx.to_vec())
        .bind(l.created_at)
        .execute(&self.0)
        .await
        .map(|_| ())
        .map_err(label_conflict)
    }

    async fn rename(
        &self,
        user_id: Uuid,
        id: Uuid,
        name_enc: &[u8],
        name_bidx: &BlindToken,
    ) -> Result<bool, DomainError> {
        let res = sqlx::query(
            "UPDATE labels SET name_enc = $3, name_bidx = $4 WHERE id = $1 AND user_id = $2",
        )
        .bind(id)
        .bind(user_id)
        .bind(name_enc)
        .bind(name_bidx.to_vec())
        .execute(&self.0)
        .await
        .map_err(label_conflict)?;
        Ok(res.rows_affected() == 1)
    }

    async fn delete(&self, user_id: Uuid, id: Uuid) -> Result<bool, DomainError> {
        let res = sqlx::query("DELETE FROM labels WHERE id = $1 AND user_id = $2")
            .bind(id)
            .bind(user_id)
            .execute(&self.0)
            .await
            .map_err(db_err)?;
        Ok(res.rows_affected() == 1)
    }
}

fn label_conflict(e: sqlx::Error) -> DomainError {
    match e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            DomainError::Conflict("a label with this name already exists")
        }
        e => db_err(e),
    }
}
