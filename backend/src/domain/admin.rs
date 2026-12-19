//! Account administration. Admins manage accounts and see system metrics; they never get an
//! API to read another user's notes, diary, media or labels.
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{DomainError, Role, UserStatus};

#[derive(Debug, Clone)]
pub struct UserFilter {
    /// Case-insensitive substring of email or name.
    pub query: Option<String>,
    pub role: Option<Role>,
    pub status: Option<UserStatus>,
    /// Keyset position `(created_at, id)`, newest first.
    pub after: Option<(OffsetDateTime, Uuid)>,
    pub limit: i64,
}

#[derive(Debug, Clone)]
pub struct UserSummary {
    pub id: Uuid,
    pub email: String,
    pub name: String,
    pub role: Role,
    pub status: UserStatus,
    pub created_at: OffsetDateTime,
    pub last_login_at: Option<OffsetDateTime>,
    pub storage_bytes: i64,
    /// `false` until the user has set a password and keys (pending invitation, fresh seed).
    pub activated: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserCounts {
    pub total: i64,
    pub active: i64,
    pub suspended: i64,
    pub admins: i64,
    pub entries: i64,
    pub storage_bytes: i64,
}

#[async_trait]
pub trait UserAdminRepository: Send + Sync {
    async fn list(&self, f: &UserFilter) -> Result<Vec<UserSummary>, DomainError>;
    async fn summary(&self, id: Uuid) -> Result<Option<UserSummary>, DomainError>;
    /// Applies role/status atomically, refusing (`Conflict`) to leave no active admin.
    /// `Ok(false)` when the user does not exist.
    async fn update_guarded(
        &self,
        id: Uuid,
        role: Option<Role>,
        status: Option<UserStatus>,
    ) -> Result<bool, DomainError>;
    /// Deletes the account and (by cascade) all its data, with the same last-admin guard.
    async fn delete_guarded(&self, id: Uuid) -> Result<bool, DomainError>;
    async fn counts(&self) -> Result<UserCounts, DomainError>;
}
