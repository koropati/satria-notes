//! Notes and diary entries. The repository only ever sees ciphertext (`StoredEntry`); the
//! application layer encrypts/decrypts at its boundary.
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use super::{BlindToken, DomainError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    Note,
    Diary,
}

impl EntryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EntryKind::Note => "note",
            EntryKind::Diary => "diary",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "note" => Some(EntryKind::Note),
            "diary" => Some(EntryKind::Diary),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BodyFormat {
    #[default]
    Text,
    Markdown,
    Checklist,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChecklistItem {
    #[serde(default = "Uuid::now_v7")]
    pub id: Uuid,
    pub text: String,
    #[serde(default)]
    pub checked: bool,
}

/// Everything sensitive about an entry body; stored as one encrypted JSON blob.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EntryContent {
    #[serde(default)]
    pub format: BodyFormat,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub items: Vec<ChecklistItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mood: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryView {
    Active,
    Archived,
    Trash,
}

impl EntryView {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "active" => Some(EntryView::Active),
            "archived" => Some(EntryView::Archived),
            "trash" => Some(EntryView::Trash),
            _ => None,
        }
    }
}

/// Keyset position in the feed order `(pinned DESC, updated_at DESC, id DESC)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub pinned: bool,
    pub updated_at: OffsetDateTime,
    pub id: Uuid,
}

#[derive(Debug, Clone)]
pub struct ListQuery {
    pub kind: Option<EntryKind>,
    pub view: EntryView,
    pub label: Option<Uuid>,
    pub after: Option<Cursor>,
    pub limit: i64,
}

#[derive(Debug, Clone)]
pub struct StoredEntry {
    pub id: Uuid,
    pub user_id: Uuid,
    pub kind: EntryKind,
    pub title_enc: Vec<u8>,
    pub body_enc: Vec<u8>,
    pub color: Option<String>,
    pub pinned: bool,
    pub archived: bool,
    pub trashed_at: Option<OffsetDateTime>,
    pub entry_date: Option<Date>,
    pub version: i32,
    pub label_ids: Vec<Uuid>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

#[async_trait]
pub trait EntryRepository: Send + Sync {
    async fn insert(&self, e: &StoredEntry, tokens: &[BlindToken]) -> Result<(), DomainError>;
    async fn get(&self, user_id: Uuid, id: Uuid) -> Result<Option<StoredEntry>, DomainError>;
    /// Writes `e` if the stored version still equals `e.version`; bumps version and
    /// `updated_at`. `None` on a version mismatch. `tokens = Some` replaces the search index.
    async fn update(
        &self,
        e: &StoredEntry,
        tokens: Option<&[BlindToken]>,
    ) -> Result<Option<StoredEntry>, DomainError>;
    async fn list(&self, user_id: Uuid, q: &ListQuery) -> Result<Vec<StoredEntry>, DomainError>;
    /// Diary entries (not trashed) dated within `[from, to]`, newest day first.
    async fn diary_range(
        &self,
        user_id: Uuid,
        from: Date,
        to: Date,
    ) -> Result<Vec<StoredEntry>, DomainError>;
    /// Entries containing every token, newest first, trash excluded.
    async fn search(
        &self,
        user_id: Uuid,
        tokens: &[BlindToken],
        kind: Option<EntryKind>,
        limit: i64,
    ) -> Result<Vec<Uuid>, DomainError>;
    /// Fetches by id, keeping the given order; ids that vanished are skipped.
    async fn by_ids(&self, user_id: Uuid, ids: &[Uuid]) -> Result<Vec<StoredEntry>, DomainError>;
    async fn delete(&self, user_id: Uuid, id: Uuid) -> Result<bool, DomainError>;
    async fn empty_trash(&self, user_id: Uuid) -> Result<Vec<Uuid>, DomainError>;
    /// Replaces the entry's labels; ids not owned by the user are ignored.
    async fn set_labels(
        &self,
        user_id: Uuid,
        entry_id: Uuid,
        label_ids: &[Uuid],
    ) -> Result<Vec<Uuid>, DomainError>;
}

#[derive(Debug, Clone)]
pub struct StoredLabel {
    pub id: Uuid,
    pub user_id: Uuid,
    pub name_enc: Vec<u8>,
    pub name_bidx: BlindToken,
    pub created_at: OffsetDateTime,
}

#[async_trait]
pub trait LabelRepository: Send + Sync {
    async fn list(&self, user_id: Uuid) -> Result<Vec<StoredLabel>, DomainError>;
    /// `Conflict` when a label with the same (normalized) name exists.
    async fn insert(&self, label: &StoredLabel) -> Result<(), DomainError>;
    async fn rename(
        &self,
        user_id: Uuid,
        id: Uuid,
        name_enc: &[u8],
        name_bidx: &BlindToken,
    ) -> Result<bool, DomainError>;
    async fn delete(&self, user_id: Uuid, id: Uuid) -> Result<bool, DomainError>;
}

/// Caches search hits as entry ids only (never plaintext); any write by the user invalidates.
#[async_trait]
pub trait SearchCache: Send + Sync {
    async fn get(&self, user_id: Uuid, key: &str) -> Result<Option<Vec<Uuid>>, DomainError>;
    async fn put(&self, user_id: Uuid, key: &str, ids: &[Uuid]) -> Result<(), DomainError>;
    async fn invalidate(&self, user_id: Uuid) -> Result<(), DomainError>;
}
