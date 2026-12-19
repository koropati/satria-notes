//! Ports used by the auth use cases. Implemented in `infrastructure` (Postgres, Redis, SMTP, ...).
use async_trait::async_trait;
use uuid::Uuid;

use super::{DomainError, KdfParams, Role, User, WrappedKeys};

#[async_trait]
pub trait UserRepository: Send + Sync {
    /// `Conflict` when the email is taken.
    async fn create(&self, user: &User) -> Result<(), DomainError>;
    async fn by_email(&self, email: &str) -> Result<Option<User>, DomainError>;
    async fn by_id(&self, id: Uuid) -> Result<Option<User>, DomainError>;
    /// Replaces login credentials; `keys = Some` also replaces the wrapped content key.
    async fn set_credentials(
        &self,
        id: Uuid,
        password_hash: &str,
        kdf: &KdfParams,
        keys: Option<&WrappedKeys>,
    ) -> Result<(), DomainError>;
    /// First-time key setup; `false` when the account already has keys.
    async fn init_keys(&self, id: Uuid, keys: &WrappedKeys) -> Result<bool, DomainError>;
    /// Deletes every entry, label and media row of the user (account reset without recovery).
    async fn wipe_content(&self, id: Uuid) -> Result<(), DomainError>;
    /// `Conflict` when the new email belongs to another account.
    async fn update_profile(&self, id: Uuid, name: &str, email: &str) -> Result<(), DomainError>;
    /// `present = true` bumps the photo version and returns it; `false` clears it.
    async fn set_avatar(&self, id: Uuid, present: bool) -> Result<Option<i32>, DomainError>;
    async fn touch_login(&self, id: Uuid) -> Result<(), DomainError>;
    async fn count(&self) -> Result<i64, DomainError>;
}

/// The client's password → auth-key derivation, reproduced server-side only to seed accounts
/// from configuration (`ADMIN_PASSWORD`). Must stay byte-identical to the web client.
#[async_trait]
pub trait ClientKdf: Send + Sync {
    async fn auth_key(&self, password: &str, kdf: &KdfParams) -> Result<Vec<u8>, DomainError>;
}

#[async_trait]
pub trait PasswordHasher: Send + Sync {
    async fn hash(&self, password: &str) -> Result<String, DomainError>;
    /// `hash = None` verifies against a dummy hash so unknown emails cost the same time.
    async fn verify(&self, password: &str, hash: Option<&str>) -> Result<bool, DomainError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Session {
    pub user_id: Uuid,
    /// Refresh-token family: one per login, survives rotation, revoked as a unit.
    pub family: Uuid,
}

/// Refresh sessions, password-reset tokens and one-shot markers (Redis in production).
#[async_trait]
pub trait SessionStore: Send + Sync {
    /// Starts a new family; returns the opaque refresh token.
    async fn create(&self, user_id: Uuid) -> Result<(Session, String), DomainError>;
    /// Single-use rotation. `None` for unknown, expired, revoked or replayed tokens; replaying an
    /// already-rotated token (outside a short grace window) revokes the whole family.
    async fn rotate(&self, token: &str) -> Result<Option<(Session, String)>, DomainError>;
    async fn revoke(&self, token: &str) -> Result<(), DomainError>;
    /// Revokes every family and invalidates access tokens issued before now.
    async fn revoke_all(&self, user_id: Uuid) -> Result<(), DomainError>;
    /// Access tokens with `iat` below this (unix seconds) are rejected.
    async fn min_iat(&self, user_id: Uuid) -> Result<Option<i64>, DomainError>;
    /// Issues a reset (or invitation) token valid for `ttl_secs`; any previous one for the
    /// user stops working.
    async fn issue_reset(&self, user_id: Uuid, ttl_secs: u64) -> Result<String, DomainError>;
    async fn consume_reset(&self, token: &str) -> Result<Option<Uuid>, DomainError>;
    /// Looks a reset token up without using it (the reset page fetches the recovery-wrapped key).
    async fn peek_reset(&self, token: &str) -> Result<Option<Uuid>, DomainError>;
    /// Short-lived single-use ticket for opening the WebSocket (keeps JWTs out of URLs/logs).
    async fn issue_ws_ticket(&self, user_id: Uuid) -> Result<String, DomainError>;
    async fn consume_ws_ticket(&self, ticket: &str) -> Result<Option<Uuid>, DomainError>;
    /// `true` the first time `key` is claimed within `ttl_secs` (replay protection).
    async fn claim_once(&self, key: &str, ttl_secs: u64) -> Result<bool, DomainError>;
}

#[async_trait]
pub trait RateLimiter: Send + Sync {
    /// Counts a hit; `RateLimited` once `limit` is exceeded within the window.
    async fn hit(&self, key: &str, limit: u32, window_secs: u64) -> Result<(), DomainError>;
}

#[async_trait]
pub trait Mailer: Send + Sync {
    async fn send(&self, to: &str, subject: &str, body: &str) -> Result<(), DomainError>;
}

/// Self-hosted proof-of-work CAPTCHA.
pub trait Captcha: Send + Sync {
    fn challenge(&self) -> Result<serde_json::Value, DomainError>;
    /// Returns the challenge nonce when the solution is valid (caller enforces single use).
    fn verify(&self, payload: &str) -> Option<String>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Claims {
    pub user_id: Uuid,
    pub role: Role,
    pub session: Uuid,
    pub issued_at: i64,
}

pub trait AccessTokens: Send + Sync {
    fn issue(&self, user: &User, session: Uuid) -> Result<String, DomainError>;
    /// `None` for bad signature, wrong algorithm, malformed or expired tokens.
    fn verify(&self, token: &str) -> Option<Claims>;
    fn ttl_secs(&self) -> u64;
}
