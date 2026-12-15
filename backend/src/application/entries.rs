//! Notes, diary entries and labels. All plaintext lives here: content is encrypted before it
//! reaches a repository and decrypted after it comes back.
use std::sync::Arc;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::domain::auth::UserRepository;
use crate::domain::entry::{
    Cursor, EntryContent, EntryKind, EntryRepository, EntryView, LabelRepository, ListQuery,
    SearchCache, StoredEntry, StoredLabel,
};
use crate::domain::events::{Actor, Event, EventBus};
use crate::domain::{BlindIndexer, BlindToken, Cipher, DomainError};

time::serde::format_description!(pub iso_date, Date, "[year]-[month]-[day]");

pub const COLORS: &[&str] = &[
    "red", "orange", "yellow", "green", "teal", "blue", "purple", "pink", "brown", "gray",
];
const MAX_TITLE: usize = 500;
const MAX_TEXT: usize = 100_000;
const MAX_ITEMS: usize = 500;
const MAX_ITEM_TEXT: usize = 2_000;
const MAX_MOOD: usize = 32;
const MAX_LABEL: usize = 50;
const MAX_LABELS_PER_ENTRY: usize = 20;
const MAX_DIARY_SPAN_DAYS: i64 = 400;
const SEARCH_LIMIT: i64 = 50;
const CONFLICT: &str = "entry was changed on another device; reload it";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EntryDto {
    pub id: Uuid,
    pub kind: EntryKind,
    pub title: String,
    pub content: EntryContent,
    pub color: Option<String>,
    pub pinned: bool,
    pub archived: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    pub trashed_at: Option<OffsetDateTime>,
    #[serde(with = "iso_date::option")]
    pub entry_date: Option<Date>,
    pub version: i32,
    pub label_ids: Vec<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Deserialize)]
pub struct NewEntry {
    pub kind: EntryKind,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub content: EntryContent,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default, with = "iso_date::option")]
    pub entry_date: Option<Date>,
    #[serde(default)]
    pub label_ids: Vec<Uuid>,
}

/// Content edits (`title`, `content`, `entry_date`) must carry the `version` they were based on;
/// metadata-only changes may omit it and are applied to the latest version.
#[derive(Debug, Default, Deserialize)]
pub struct EntryPatch {
    pub version: Option<i32>,
    pub title: Option<String>,
    pub content: Option<EntryContent>,
    /// `""` clears the color.
    pub color: Option<String>,
    pub pinned: Option<bool>,
    pub archived: Option<bool>,
    #[serde(default, with = "iso_date::option")]
    pub entry_date: Option<Date>,
}

#[derive(Debug, Serialize)]
pub struct Page {
    pub items: Vec<EntryDto>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LabelDto {
    pub id: Uuid,
    pub name: String,
}

pub struct EntryService {
    pub users: Arc<dyn UserRepository>,
    pub entries: Arc<dyn EntryRepository>,
    pub labels: Arc<dyn LabelRepository>,
    pub cipher: Arc<dyn Cipher>,
    pub index: Arc<dyn BlindIndexer>,
    pub cache: Arc<dyn SearchCache>,
    pub events: Arc<dyn EventBus>,
}

fn invalid(msg: impl Into<String>) -> DomainError {
    DomainError::Validation(msg.into())
}

fn validate(e: &EntryDto) -> Result<(), DomainError> {
    let c = &e.content;
    if e.title.chars().count() > MAX_TITLE {
        return Err(invalid(format!(
            "title is longer than {MAX_TITLE} characters"
        )));
    }
    if c.text.chars().count() > MAX_TEXT {
        return Err(invalid(format!(
            "text is longer than {MAX_TEXT} characters"
        )));
    }
    if c.items.len() > MAX_ITEMS {
        return Err(invalid(format!(
            "a checklist holds at most {MAX_ITEMS} items"
        )));
    }
    if c.items
        .iter()
        .any(|i| i.text.chars().count() > MAX_ITEM_TEXT)
    {
        return Err(invalid(format!(
            "checklist items are limited to {MAX_ITEM_TEXT} characters"
        )));
    }
    let mut ids: Vec<Uuid> = c.items.iter().map(|i| i.id).collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.len() != c.items.len() {
        return Err(invalid("checklist item ids must be unique"));
    }
    if c.mood
        .as_ref()
        .is_some_and(|m| m.chars().count() > MAX_MOOD)
    {
        return Err(invalid(format!(
            "mood is longer than {MAX_MOOD} characters"
        )));
    }
    if let Some(color) = &e.color
        && !COLORS.contains(&color.as_str())
    {
        return Err(invalid(format!(
            "color must be one of {}",
            COLORS.join(", ")
        )));
    }
    match (e.kind, e.entry_date) {
        (EntryKind::Diary, None) => Err(invalid("diary entries need an entry_date")),
        (EntryKind::Note, Some(_)) => Err(invalid("notes have no entry_date")),
        _ => Ok(()),
    }
}

/// Everything searchable, as one string for the blind indexer.
fn index_text(e: &EntryDto) -> String {
    let mut s = format!("{}\n{}", e.title, e.content.text);
    for item in &e.content.items {
        s.push('\n');
        s.push_str(&item.text);
    }
    if let Some(mood) = &e.content.mood {
        s.push('\n');
        s.push_str(mood);
    }
    s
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

fn clean_label(name: &str) -> Result<String, DomainError> {
    let name = name.trim();
    match name.chars().count() {
        1..=MAX_LABEL => Ok(name.to_owned()),
        _ => Err(invalid(format!(
            "label names are 1 to {MAX_LABEL} characters"
        ))),
    }
}

fn aad(table_col: &str, id: Uuid) -> Vec<u8> {
    format!("{table_col}:{id}").into_bytes()
}

impl EntryService {
    async fn salt(&self, user_id: Uuid) -> Result<Vec<u8>, DomainError> {
        self.users
            .key_salt(user_id)
            .await?
            .ok_or(DomainError::Unauthorized)
    }

    fn seal(&self, salt: &[u8], user_id: Uuid, e: &EntryDto) -> Result<StoredEntry, DomainError> {
        let body = serde_json::to_vec(&e.content).map_err(DomainError::internal)?;
        Ok(StoredEntry {
            id: e.id,
            user_id,
            kind: e.kind,
            title_enc: self.cipher.encrypt(
                salt,
                &aad("entries:title", e.id),
                e.title.as_bytes(),
            )?,
            body_enc: self
                .cipher
                .encrypt(salt, &aad("entries:body", e.id), &body)?,
            color: e.color.clone(),
            pinned: e.pinned,
            archived: e.archived,
            trashed_at: e.trashed_at,
            entry_date: e.entry_date,
            version: e.version,
            label_ids: e.label_ids.clone(),
            created_at: e.created_at,
            updated_at: e.updated_at,
        })
    }

    fn open(&self, salt: &[u8], s: StoredEntry) -> Result<EntryDto, DomainError> {
        let title = self
            .cipher
            .decrypt(salt, &aad("entries:title", s.id), &s.title_enc)?;
        let body = self
            .cipher
            .decrypt(salt, &aad("entries:body", s.id), &s.body_enc)?;
        Ok(EntryDto {
            id: s.id,
            kind: s.kind,
            title: String::from_utf8(title).map_err(DomainError::internal)?,
            content: serde_json::from_slice(&body).map_err(DomainError::internal)?,
            color: s.color,
            pinned: s.pinned,
            archived: s.archived,
            trashed_at: s.trashed_at,
            entry_date: s.entry_date,
            version: s.version,
            label_ids: s.label_ids,
            created_at: s.created_at,
            updated_at: s.updated_at,
        })
    }

    fn open_all(&self, salt: &[u8], rows: Vec<StoredEntry>) -> Result<Vec<EntryDto>, DomainError> {
        rows.into_iter().map(|s| self.open(salt, s)).collect()
    }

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
        let salt = self.salt(user_id).await?;
        let now = OffsetDateTime::now_utc();
        let mut content = new.content;
        content.mood = content.mood.filter(|m| !m.trim().is_empty());
        let dto = EntryDto {
            id: Uuid::now_v7(),
            kind: new.kind,
            title: new.title.trim().to_owned(),
            content,
            color: new.color.filter(|c| !c.is_empty()),
            pinned: new.pinned,
            archived: false,
            trashed_at: None,
            entry_date: new.entry_date,
            version: 1,
            label_ids: vec![],
            created_at: now,
            updated_at: now,
        };
        validate(&dto)?;
        let tokens = self.index.document_tokens(&salt, &index_text(&dto));
        self.entries
            .insert(&self.seal(&salt, user_id, &dto)?, &tokens)
            .await?;
        let dto = if new.label_ids.is_empty() {
            dto
        } else {
            self.apply_labels(user_id, dto.id, new.label_ids).await?
        };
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
        let salt = self.salt(user_id).await?;
        let stored = self
            .entries
            .get(user_id, id)
            .await?
            .ok_or(DomainError::NotFound)?;
        self.open(&salt, stored)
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
        let salt = self.salt(user_id).await?;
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
            items: self.open_all(&salt, rows)?,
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
        let salt = self.salt(user_id).await?;
        let rows = self.entries.diary_range(user_id, from, to).await?;
        self.open_all(&salt, rows)
    }

    /// Read-modify-write with optimistic locking. Without `expected` the change is retried on
    /// top of concurrent edits (safe for metadata/toggles); with it a mismatch is a conflict.
    async fn mutate(
        &self,
        user_id: Uuid,
        id: Uuid,
        expected: Option<i32>,
        apply: impl Fn(&mut EntryDto) -> Result<(), DomainError>,
    ) -> Result<EntryDto, DomainError> {
        let salt = self.salt(user_id).await?;
        for _ in 0..3 {
            let stored = self
                .entries
                .get(user_id, id)
                .await?
                .ok_or(DomainError::NotFound)?;
            if expected.is_some_and(|v| v != stored.version) {
                return Err(DomainError::Conflict(CONFLICT));
            }
            let mut dto = self.open(&salt, stored)?;
            let before = index_text(&dto);
            apply(&mut dto)?;
            validate(&dto)?;
            let after = index_text(&dto);
            let tokens = (after != before).then(|| self.index.document_tokens(&salt, &after));
            let sealed = self.seal(&salt, user_id, &dto)?;
            match self.entries.update(&sealed, tokens.as_deref()).await? {
                Some(saved) => return self.open(&salt, saved),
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
        let edits_content =
            patch.title.is_some() || patch.content.is_some() || patch.entry_date.is_some();
        if edits_content && patch.version.is_none() {
            return Err(invalid(
                "version is required when editing title, content or date",
            ));
        }
        let dto = self
            .mutate(actor.user_id, id, patch.version, |e| {
                if let Some(t) = &patch.title {
                    e.title = t.trim().to_owned();
                }
                if let Some(c) = &patch.content {
                    e.content = c.clone();
                    e.content.mood = e.content.mood.take().filter(|m| !m.trim().is_empty());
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
                if e.trashed_at.is_some() {
                    return Err(invalid("restore the entry from trash before editing it"));
                }
                Ok(())
            })
            .await?;
        let delta = serde_json::json!({
            "pinned": dto.pinned,
            "archived": dto.archived,
            "color": dto.color,
            "entry_date": dto.entry_date.map(|d| d.to_string()),
            "content_changed": edits_content,
        });
        self.changed(actor, "entry.updated", Some(id), Some(dto.version), delta)
            .await;
        Ok(dto)
    }

    pub async fn trash(&self, actor: &Actor, id: Uuid) -> Result<EntryDto, DomainError> {
        let dto = self
            .mutate(actor.user_id, id, None, |e| {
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
            .mutate(actor.user_id, id, None, |e| {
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
        let user_id = actor.user_id;
        let stored = self
            .entries
            .get(user_id, id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if stored.trashed_at.is_none() {
            return Err(invalid(
                "only entries in the trash can be deleted permanently",
            ));
        }
        self.entries.delete(user_id, id).await?;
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

    /// `checked = None` flips the current state.
    pub async fn toggle_item(
        &self,
        actor: &Actor,
        id: Uuid,
        item_id: Uuid,
        checked: Option<bool>,
    ) -> Result<EntryDto, DomainError> {
        let dto = self
            .mutate(actor.user_id, id, None, |e| {
                if e.trashed_at.is_some() {
                    return Err(invalid("restore the entry from trash before editing it"));
                }
                let item = e
                    .content
                    .items
                    .iter_mut()
                    .find(|i| i.id == item_id)
                    .ok_or(DomainError::NotFound)?;
                item.checked = checked.unwrap_or(!item.checked);
                Ok(())
            })
            .await?;
        let checked = dto
            .content
            .items
            .iter()
            .find(|i| i.id == item_id)
            .map(|i| i.checked);
        let patch = serde_json::json!({ "item_id": item_id, "checked": checked });
        self.changed(
            actor,
            "checklist.toggled",
            Some(id),
            Some(dto.version),
            patch,
        )
        .await;
        Ok(dto)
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

    pub async fn search(
        &self,
        user_id: Uuid,
        query: &str,
        kind: Option<EntryKind>,
    ) -> Result<Vec<EntryDto>, DomainError> {
        let salt = self.salt(user_id).await?;
        let tokens: Vec<BlindToken> = self.index.query_tokens(&salt, query);
        if tokens.is_empty() {
            return Ok(vec![]);
        }
        // Key = hash of HMAC tokens: reveals nothing about the query text.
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
        let rows = self.entries.by_ids(user_id, &ids).await?;
        self.open_all(&salt, rows)
    }

    pub async fn list_labels(&self, user_id: Uuid) -> Result<Vec<LabelDto>, DomainError> {
        let salt = self.salt(user_id).await?;
        self.labels
            .list(user_id)
            .await?
            .into_iter()
            .map(|l| {
                let name = self
                    .cipher
                    .decrypt(&salt, &aad("labels:name", l.id), &l.name_enc)?;
                Ok(LabelDto {
                    id: l.id,
                    name: String::from_utf8(name).map_err(DomainError::internal)?,
                })
            })
            .collect()
    }

    pub async fn create_label(&self, actor: &Actor, name: &str) -> Result<LabelDto, DomainError> {
        let user_id = actor.user_id;
        let name = clean_label(name)?;
        let salt = self.salt(user_id).await?;
        let id = Uuid::now_v7();
        self.labels
            .insert(&StoredLabel {
                id,
                user_id,
                name_enc: self
                    .cipher
                    .encrypt(&salt, &aad("labels:name", id), name.as_bytes())?,
                name_bidx: self.index.exact_token(&salt, &name),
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
        Ok(LabelDto { id, name })
    }

    pub async fn rename_label(
        &self,
        actor: &Actor,
        id: Uuid,
        name: &str,
    ) -> Result<LabelDto, DomainError> {
        let user_id = actor.user_id;
        let name = clean_label(name)?;
        let salt = self.salt(user_id).await?;
        let enc = self
            .cipher
            .encrypt(&salt, &aad("labels:name", id), name.as_bytes())?;
        if !self
            .labels
            .rename(user_id, id, &enc, &self.index.exact_token(&salt, &name))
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
        Ok(LabelDto { id, name })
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
    use crate::domain::entry::{BodyFormat, ChecklistItem};

    fn dto(kind: EntryKind) -> EntryDto {
        let now = OffsetDateTime::now_utc();
        EntryDto {
            id: Uuid::now_v7(),
            kind,
            title: "t".into(),
            content: EntryContent::default(),
            color: None,
            pinned: false,
            archived: false,
            trashed_at: None,
            entry_date: (kind == EntryKind::Diary).then(|| now.date()),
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
        assert!(validate(&dto(EntryKind::Note)).is_ok());
        assert!(validate(&dto(EntryKind::Diary)).is_ok());

        let mut e = dto(EntryKind::Diary);
        e.entry_date = None;
        assert!(validate(&e).is_err(), "diary needs a date");
        let mut e = dto(EntryKind::Note);
        e.entry_date = Some(OffsetDateTime::now_utc().date());
        assert!(validate(&e).is_err(), "notes have no date");

        let mut e = dto(EntryKind::Note);
        e.color = Some("chartreuse".into());
        assert!(validate(&e).is_err());
        e.color = Some("teal".into());
        assert!(validate(&e).is_ok());

        let mut e = dto(EntryKind::Note);
        e.title = "x".repeat(MAX_TITLE + 1);
        assert!(validate(&e).is_err());

        let mut e = dto(EntryKind::Note);
        let item = ChecklistItem {
            id: Uuid::now_v7(),
            text: "a".into(),
            checked: false,
        };
        e.content.format = BodyFormat::Checklist;
        e.content.items = vec![item.clone(), item];
        assert!(validate(&e).is_err(), "duplicate item ids");
    }

    #[test]
    fn index_text_covers_title_text_items_and_mood() {
        let mut e = dto(EntryKind::Diary);
        e.title = "Liburan".into();
        e.content.text = "ke pantai".into();
        e.content.items = vec![ChecklistItem {
            id: Uuid::now_v7(),
            text: "sunscreen".into(),
            checked: true,
        }];
        e.content.mood = Some("happy".into());
        let s = index_text(&e);
        for w in ["Liburan", "pantai", "sunscreen", "happy"] {
            assert!(s.contains(w), "{w}");
        }
    }
}
