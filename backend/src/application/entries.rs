//! Notes, diary entries and labels under end-to-end encryption. The client sends ciphertext
//! (`*_enc`) and its own search tokens; this service checks ownership, sizes and versions,
//! keeps feeds ordered and broadcasts changes. It never sees or needs plaintext.
use std::sync::Arc;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use super::b64;
use crate::domain::entry::{
    Cursor, EntryKind, EntryRepository, EntryView, LabelRepository, ListQuery, SearchCache,
    StoredEntry, StoredLabel,
};
use crate::domain::events::{Actor, Event, EventBus};
use crate::domain::{BlindToken, DomainError};

time::serde::format_description!(pub iso_date, Date, "[year]-[month]-[day]");

pub const COLORS: &[&str] = &[
    "red", "orange", "yellow", "green", "teal", "blue", "purple", "pink", "brown", "gray",
];
/// Ciphertext caps (AES-GCM adds 29 bytes; base64 on the wire adds a third on top).
const MAX_TITLE_ENC: usize = 4 * 1024;
const MAX_BODY_ENC: usize = 1024 * 1024;
const MAX_LABEL_ENC: usize = 1024;
const MAX_TOKENS: usize = 2048;
const MAX_QUERY_TOKENS: usize = 32;
const MAX_LABELS_PER_ENTRY: usize = 20;
const MAX_DIARY_SPAN_DAYS: i64 = 400;
const SEARCH_LIMIT: i64 = 50;
const CONFLICT: &str = "entry was changed on another device; reload it";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EntryDto {
    pub id: Uuid,
    pub kind: EntryKind,
    #[serde(with = "b64")]
    pub title_enc: Vec<u8>,
    #[serde(with = "b64")]
    pub body_enc: Vec<u8>,
    pub color: Option<String>,
    pub pinned: bool,
    pub archived: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    pub trashed_at: Option<OffsetDateTime>,
    #[serde(with = "iso_date::option")]
    pub entry_date: Option<Date>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub reminder_at: Option<OffsetDateTime>,
    pub version: i32,
    pub label_ids: Vec<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

impl From<StoredEntry> for EntryDto {
    fn from(s: StoredEntry) -> Self {
        Self {
            id: s.id,
            kind: s.kind,
            title_enc: s.title_enc,
            body_enc: s.body_enc,
            color: s.color,
            pinned: s.pinned,
            archived: s.archived,
            trashed_at: s.trashed_at,
            entry_date: s.entry_date,
            reminder_at: s.reminder_at,
            version: s.version,
            label_ids: s.label_ids,
            created_at: s.created_at,
            updated_at: s.updated_at,
        }
    }
}

/// The client chooses `id` because it is part of the ciphertext's associated data.
#[derive(Debug, Deserialize)]
pub struct NewEntry {
    pub id: Uuid,
    pub kind: EntryKind,
    #[serde(with = "b64")]
    pub title_enc: Vec<u8>,
    #[serde(with = "b64")]
    pub body_enc: Vec<u8>,
    #[serde(default, deserialize_with = "b64::list::deserialize")]
    pub tokens: Vec<Vec<u8>>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default, with = "iso_date::option")]
    pub entry_date: Option<Date>,
    #[serde(default)]
    pub label_ids: Vec<Uuid>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub reminder_at: Option<OffsetDateTime>,
}

/// `Some(None)` = clear (JSON `null`); absent = unchanged.
fn set_or_clear<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<OffsetDateTime>>, D::Error> {
    time::serde::rfc3339::option::deserialize(d).map(Some)
}

/// A content edit sends `title_enc`, `body_enc` and `tokens` together with the `version` it was
/// based on; metadata-only changes may omit `version` and apply to the latest version.
#[derive(Debug, Default, Deserialize)]
pub struct EntryPatch {
    pub version: Option<i32>,
    #[serde(default, with = "b64::option")]
    pub title_enc: Option<Vec<u8>>,
    #[serde(default, with = "b64::option")]
    pub body_enc: Option<Vec<u8>>,
    #[serde(default, deserialize_with = "b64::list::option::deserialize")]
    pub tokens: Option<Vec<Vec<u8>>>,
    /// `""` clears the color.
    pub color: Option<String>,
    pub pinned: Option<bool>,
    pub archived: Option<bool>,
    #[serde(default, with = "iso_date::option")]
    pub entry_date: Option<Date>,
    /// A new time re-arms the notification; `null` removes the reminder.
    #[serde(default, deserialize_with = "set_or_clear")]
    pub reminder_at: Option<Option<OffsetDateTime>>,
}

#[derive(Debug, Serialize)]
pub struct Page {
    pub items: Vec<EntryDto>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LabelDto {
    pub id: Uuid,
    #[serde(with = "b64")]
    pub name_enc: Vec<u8>,
}

#[derive(Debug, Deserialize)]
pub struct LabelInput {
    #[serde(with = "b64")]
    pub name_enc: Vec<u8>,
    /// Client HMAC of the normalized name: lets the server enforce unique names blindly.
    #[serde(with = "b64")]
    pub name_bidx: Vec<u8>,
}

pub struct EntryService {
    pub entries: Arc<dyn EntryRepository>,
    pub labels: Arc<dyn LabelRepository>,
    pub cache: Arc<dyn SearchCache>,
    pub events: Arc<dyn EventBus>,
}

fn invalid(msg: impl Into<String>) -> DomainError {
    DomainError::Validation(msg.into())
}

fn check_len(name: &str, bytes: &[u8], max: usize) -> Result<(), DomainError> {
    if bytes.is_empty() || bytes.len() > max {
        return Err(invalid(format!("{name} must be 1 to {max} bytes")));
    }
    Ok(())
}

fn tokens(raw: Vec<Vec<u8>>, max: usize) -> Result<Vec<BlindToken>, DomainError> {
    if raw.len() > max {
        return Err(invalid(format!("at most {max} search tokens")));
    }
    let mut out: Vec<BlindToken> = raw
        .into_iter()
        .map(|t| {
            t.try_into()
                .map_err(|_| invalid("search tokens must be 16 bytes"))
        })
        .collect::<Result<_, _>>()?;
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

fn validate(e: &StoredEntry) -> Result<(), DomainError> {
    check_len("title_enc", &e.title_enc, MAX_TITLE_ENC)?;
    check_len("body_enc", &e.body_enc, MAX_BODY_ENC)?;
    if let Some(color) = &e.color
        && !COLORS.contains(&color.as_str())
    {
        return Err(invalid(format!(
            "color must be one of {}",
            COLORS.join(", ")
        )));
    }
    if let Some(at) = e.reminder_at
        && !(2000..=2200).contains(&at.year())
    {
        return Err(invalid("reminder_at is out of range"));
    }
    match (e.kind, e.entry_date) {
        (EntryKind::Diary, None) => Err(invalid("diary entries need an entry_date")),
        (EntryKind::Note, Some(_)) => Err(invalid("notes have no entry_date")),
        _ => Ok(()),
    }
}

pub fn encode_cursor(c: &Cursor) -> String {
    URL_SAFE_NO_PAD.encode(format!(
        "{}.{}.{}",
        u8::from(c.pinned),
        c.updated_at.unix_timestamp_nanos(),
        c.id
    ))
}

pub fn decode_cursor(s: &str) -> Result<Cursor, DomainError> {
    let bad = || invalid("invalid cursor");
    let raw =
        String::from_utf8(URL_SAFE_NO_PAD.decode(s).map_err(|_| bad())?).map_err(|_| bad())?;
    let mut parts = raw.splitn(3, '.');
    let (Some(p), Some(t), Some(id)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(bad());
    };
    Ok(Cursor {
        pinned: p == "1",
        updated_at: OffsetDateTime::from_unix_timestamp_nanos(t.parse().map_err(|_| bad())?)
            .map_err(|_| bad())?,
        id: id.parse().map_err(|_| bad())?,
    })
}

impl EntryService {
    /// After every write: drop cached search results and push the delta to the user's other
    /// tabs/devices. Neither can undo a committed write, so failures are logged, not returned.
    async fn changed(
        &self,
        actor: &Actor,
        kind: &'static str,
        id: Option<Uuid>,
        version: Option<i32>,
        patch: serde_json::Value,
    ) {
        if let Err(e) = self.cache.invalidate(actor.user_id).await {
            tracing::warn!(error = %e, "search cache invalidation failed");
        }
        let event = Event {
            kind,
            id,
            version,
            origin: actor.origin.clone(),
            patch,
        };
        if let Err(e) = self.events.publish(actor.user_id, &event).await {
            tracing::warn!(error = %e, event = kind, "event publish failed");
        }
    }

    pub async fn create(&self, actor: &Actor, new: NewEntry) -> Result<EntryDto, DomainError> {
        let user_id = actor.user_id;
        let now = OffsetDateTime::now_utc();
        let entry = StoredEntry {
            id: new.id,
            user_id,
            kind: new.kind,
            title_enc: new.title_enc,
            body_enc: new.body_enc,
            color: new.color.filter(|c| !c.is_empty()),
            pinned: new.pinned,
            archived: false,
            trashed_at: None,
            entry_date: new.entry_date,
            reminder_at: new.reminder_at,
            version: 1,
            label_ids: vec![],
            created_at: now,
            updated_at: now,
        };
        validate(&entry)?;
        let tokens = tokens(new.tokens, MAX_TOKENS)?;
        self.entries.insert(&entry, &tokens).await?;
        let mut dto = EntryDto::from(entry);
        if !new.label_ids.is_empty() {
            dto = self.apply_labels(user_id, dto.id, new.label_ids).await?;
        }
        let patch = serde_json::json!({ "kind": dto.kind });
        self.changed(
            actor,
            "entry.created",
            Some(dto.id),
            Some(dto.version),
            patch,
        )
        .await;
        Ok(dto)
    }

    pub async fn get(&self, user_id: Uuid, id: Uuid) -> Result<EntryDto, DomainError> {
        self.entries
            .get(user_id, id)
            .await?
            .map(Into::into)
            .ok_or(DomainError::NotFound)
    }

    pub async fn list(
        &self,
        user_id: Uuid,
        kind: Option<EntryKind>,
        view: EntryView,
        label: Option<Uuid>,
        cursor: Option<&str>,
        limit: Option<i64>,
    ) -> Result<Page, DomainError> {
        let limit = limit.unwrap_or(50).clamp(1, 100);
        let q = ListQuery {
            kind,
            view,
            label,
            after: cursor.map(decode_cursor).transpose()?,
            limit: limit + 1,
        };
        let mut rows = self.entries.list(user_id, &q).await?;
        let next_cursor = if rows.len() as i64 > limit {
            rows.truncate(limit as usize);
            rows.last().map(|e| {
                encode_cursor(&Cursor {
                    pinned: e.pinned,
                    updated_at: e.updated_at,
                    id: e.id,
                })
            })
        } else {
            None
        };
        Ok(Page {
            items: rows.into_iter().map(Into::into).collect(),
            next_cursor,
        })
    }

    pub async fn diary(
        &self,
        user_id: Uuid,
        from: Date,
        to: Date,
    ) -> Result<Vec<EntryDto>, DomainError> {
        if to < from || (to - from).whole_days() > MAX_DIARY_SPAN_DAYS {
            return Err(invalid(format!(
                "date range must be ordered and at most {MAX_DIARY_SPAN_DAYS} days"
            )));
        }
        Ok(self
            .entries
            .diary_range(user_id, from, to)
            .await?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// Read-modify-write with optimistic locking. Without `expected` the change is retried on
    /// top of concurrent edits (safe for metadata); with it a mismatch is a conflict.
    async fn mutate(
        &self,
        user_id: Uuid,
        id: Uuid,
        expected: Option<i32>,
        tokens: Option<&[BlindToken]>,
        apply: impl Fn(&mut StoredEntry) -> Result<(), DomainError>,
    ) -> Result<EntryDto, DomainError> {
        for _ in 0..3 {
            let mut entry = self
                .entries
                .get(user_id, id)
                .await?
                .ok_or(DomainError::NotFound)?;
            if expected.is_some_and(|v| v != entry.version) {
                return Err(DomainError::Conflict(CONFLICT));
            }
            apply(&mut entry)?;
            validate(&entry)?;
            match self.entries.update(&entry, tokens).await? {
                Some(saved) => return Ok(saved.into()),
                None if expected.is_none() => continue,
                None => return Err(DomainError::Conflict(CONFLICT)),
            }
        }
        Err(DomainError::Conflict(CONFLICT))
    }

    pub async fn update(
        &self,
        actor: &Actor,
        id: Uuid,
        patch: EntryPatch,
    ) -> Result<EntryDto, DomainError> {
        let content = match (patch.title_enc, patch.body_enc, patch.tokens) {
            (None, None, None) => None,
            (Some(t), Some(b), Some(tok)) => Some((t, b, tokens(tok, MAX_TOKENS)?)),
            _ => {
                return Err(invalid(
                    "title_enc, body_enc and tokens must be sent together",
                ));
            }
        };
        if content.is_some() && patch.version.is_none() {
            return Err(invalid("version is required when editing content"));
        }
        let content_changed = content.is_some();
        let index = content.as_ref().map(|(_, _, t)| t.as_slice());
        let dto = self
            .mutate(actor.user_id, id, patch.version, index, |e| {
                if e.trashed_at.is_some() {
                    return Err(invalid("restore the entry from trash before editing it"));
                }
                if let Some((t, b, _)) = &content {
                    e.title_enc = t.clone();
                    e.body_enc = b.clone();
                }
                if let Some(c) = &patch.color {
                    e.color = (!c.is_empty()).then(|| c.clone());
                }
                if let Some(p) = patch.pinned {
                    e.pinned = p;
                }
                if let Some(a) = patch.archived {
                    e.archived = a;
                }
                if patch.entry_date.is_some() {
                    e.entry_date = patch.entry_date;
                }
                if let Some(r) = patch.reminder_at {
                    e.reminder_at = r;
                }
                Ok(())
            })
            .await?;
        let delta = serde_json::json!({
            "pinned": dto.pinned,
            "archived": dto.archived,
            "color": dto.color,
            "entry_date": dto.entry_date.map(|d| d.to_string()),
            "reminder_at": dto.reminder_at.and_then(|t| t.format(&time::format_description::well_known::Rfc3339).ok()),
            "content_changed": content_changed,
        });
        self.changed(actor, "entry.updated", Some(id), Some(dto.version), delta)
            .await;
        Ok(dto)
    }

    pub async fn trash(&self, actor: &Actor, id: Uuid) -> Result<EntryDto, DomainError> {
        let dto = self
            .mutate(actor.user_id, id, None, None, |e| {
                if e.trashed_at.is_none() {
                    e.trashed_at = Some(OffsetDateTime::now_utc());
                    e.pinned = false;
                }
                Ok(())
            })
            .await?;
        self.changed(
            actor,
            "entry.trashed",
            Some(id),
            Some(dto.version),
            serde_json::Value::Null,
        )
        .await;
        Ok(dto)
    }

    pub async fn restore(&self, actor: &Actor, id: Uuid) -> Result<EntryDto, DomainError> {
        let dto = self
            .mutate(actor.user_id, id, None, None, |e| {
                e.trashed_at = None;
                Ok(())
            })
            .await?;
        self.changed(
            actor,
            "entry.restored",
            Some(id),
            Some(dto.version),
            serde_json::Value::Null,
        )
        .await;
        Ok(dto)
    }

    pub async fn purge(&self, actor: &Actor, id: Uuid) -> Result<(), DomainError> {
        let stored = self
            .entries
            .get(actor.user_id, id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if stored.trashed_at.is_none() {
            return Err(invalid(
                "only entries in the trash can be deleted permanently",
            ));
        }
        self.entries.delete(actor.user_id, id).await?;
        self.changed(
            actor,
            "entry.purged",
            Some(id),
            None,
            serde_json::Value::Null,
        )
        .await;
        Ok(())
    }

    pub async fn empty_trash(&self, actor: &Actor) -> Result<Vec<Uuid>, DomainError> {
        let ids = self.entries.empty_trash(actor.user_id).await?;
        let patch = serde_json::json!({ "ids": ids });
        self.changed(actor, "trash.emptied", None, None, patch)
            .await;
        Ok(ids)
    }

    pub async fn set_labels(
        &self,
        actor: &Actor,
        id: Uuid,
        label_ids: Vec<Uuid>,
    ) -> Result<EntryDto, DomainError> {
        let dto = self.apply_labels(actor.user_id, id, label_ids).await?;
        let patch = serde_json::json!({ "label_ids": dto.label_ids });
        self.changed(actor, "entry.updated", Some(id), Some(dto.version), patch)
            .await;
        Ok(dto)
    }

    async fn apply_labels(
        &self,
        user_id: Uuid,
        id: Uuid,
        mut label_ids: Vec<Uuid>,
    ) -> Result<EntryDto, DomainError> {
        label_ids.sort_unstable();
        label_ids.dedup();
        if label_ids.len() > MAX_LABELS_PER_ENTRY {
            return Err(invalid(format!(
                "an entry can have at most {MAX_LABELS_PER_ENTRY} labels"
            )));
        }
        self.entries
            .get(user_id, id)
            .await?
            .ok_or(DomainError::NotFound)?;
        self.entries.set_labels(user_id, id, &label_ids).await?;
        self.get(user_id, id).await
    }

    /// `tokens` are the client's HMACs of the query words (AND, prefix semantics).
    pub async fn search(
        &self,
        user_id: Uuid,
        raw: Vec<Vec<u8>>,
        kind: Option<EntryKind>,
    ) -> Result<Vec<EntryDto>, DomainError> {
        let tokens = tokens(raw, MAX_QUERY_TOKENS)?;
        if tokens.is_empty() {
            return Ok(vec![]);
        }
        let mut h = Sha256::new();
        for t in &tokens {
            h.update(t);
        }
        h.update(kind.map_or("all", EntryKind::as_str));
        let key = hex::encode(h.finalize());

        let cached = self.cache.get(user_id, &key).await.unwrap_or_else(|e| {
            tracing::warn!(error = %e, "search cache read failed");
            None
        });
        let ids = match cached {
            Some(ids) => ids,
            None => {
                let ids = self
                    .entries
                    .search(user_id, &tokens, kind, SEARCH_LIMIT)
                    .await?;
                if let Err(e) = self.cache.put(user_id, &key, &ids).await {
                    tracing::warn!(error = %e, "search cache write failed");
                }
                ids
            }
        };
        Ok(self
            .entries
            .by_ids(user_id, &ids)
            .await?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    pub async fn list_labels(&self, user_id: Uuid) -> Result<Vec<LabelDto>, DomainError> {
        Ok(self
            .labels
            .list(user_id)
            .await?
            .into_iter()
            .map(|l| LabelDto {
                id: l.id,
                name_enc: l.name_enc,
            })
            .collect())
    }

    fn label_parts(input: LabelInput) -> Result<(Vec<u8>, BlindToken), DomainError> {
        check_len("name_enc", &input.name_enc, MAX_LABEL_ENC)?;
        let bidx: BlindToken = input
            .name_bidx
            .try_into()
            .map_err(|_| invalid("name_bidx must be 16 bytes"))?;
        Ok((input.name_enc, bidx))
    }

    pub async fn create_label(
        &self,
        actor: &Actor,
        id: Uuid,
        input: LabelInput,
    ) -> Result<LabelDto, DomainError> {
        let (name_enc, name_bidx) = Self::label_parts(input)?;
        self.labels
            .insert(&StoredLabel {
                id,
                user_id: actor.user_id,
                name_enc: name_enc.clone(),
                name_bidx,
                created_at: OffsetDateTime::now_utc(),
            })
            .await?;
        self.changed(
            actor,
            "labels.changed",
            Some(id),
            None,
            serde_json::Value::Null,
        )
        .await;
        Ok(LabelDto { id, name_enc })
    }

    pub async fn rename_label(
        &self,
        actor: &Actor,
        id: Uuid,
        input: LabelInput,
    ) -> Result<LabelDto, DomainError> {
        let (name_enc, name_bidx) = Self::label_parts(input)?;
        if !self
            .labels
            .rename(actor.user_id, id, &name_enc, &name_bidx)
            .await?
        {
            return Err(DomainError::NotFound);
        }
        self.changed(
            actor,
            "labels.changed",
            Some(id),
            None,
            serde_json::Value::Null,
        )
        .await;
        Ok(LabelDto { id, name_enc })
    }

    pub async fn delete_label(&self, actor: &Actor, id: Uuid) -> Result<(), DomainError> {
        if !self.labels.delete(actor.user_id, id).await? {
            return Err(DomainError::NotFound);
        }
        self.changed(
            actor,
            "labels.changed",
            Some(id),
            None,
            serde_json::Value::Null,
        )
        .await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(kind: EntryKind) -> StoredEntry {
        let now = OffsetDateTime::now_utc();
        StoredEntry {
            id: Uuid::now_v7(),
            user_id: Uuid::now_v7(),
            kind,
            title_enc: vec![1; 40],
            body_enc: vec![2; 80],
            color: None,
            pinned: false,
            archived: false,
            trashed_at: None,
            entry_date: (kind == EntryKind::Diary).then(|| now.date()),
            reminder_at: None,
            version: 1,
            label_ids: vec![],
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn cursor_round_trip_and_garbage() {
        let c = Cursor {
            pinned: true,
            updated_at: OffsetDateTime::from_unix_timestamp_nanos(1_797_000_000_123_456_789)
                .unwrap(),
            id: Uuid::now_v7(),
        };
        assert_eq!(decode_cursor(&encode_cursor(&c)).unwrap(), c);
        for bad in ["", "!!", &URL_SAFE_NO_PAD.encode("1.x.y")] {
            assert!(decode_cursor(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn validation_rules() {
        assert!(validate(&stored(EntryKind::Note)).is_ok());
        assert!(validate(&stored(EntryKind::Diary)).is_ok());
        let mut e = stored(EntryKind::Diary);
        e.entry_date = None;
        assert!(validate(&e).is_err(), "diary needs a date");
        let mut e = stored(EntryKind::Note);
        e.color = Some("chartreuse".into());
        assert!(validate(&e).is_err());
        let mut e = stored(EntryKind::Note);
        e.body_enc = vec![0; MAX_BODY_ENC + 1];
        assert!(validate(&e).is_err(), "ciphertext size cap");
        e.body_enc = vec![];
        assert!(validate(&e).is_err(), "empty ciphertext is malformed");
    }

    #[test]
    fn tokens_are_checked_and_deduplicated() {
        let t = tokens(vec![vec![1; 16], vec![1; 16], vec![2; 16]], 10).unwrap();
        assert_eq!(t.len(), 2);
        assert!(tokens(vec![vec![1; 15]], 10).is_err());
        assert!(tokens(vec![vec![1; 16]; 11], 10).is_err());
    }
}
