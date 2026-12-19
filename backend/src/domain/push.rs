//! Web Push: browsers register a subscription; the server sends encrypted, content-free pushes.
use async_trait::async_trait;
use uuid::Uuid;

use super::DomainError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushSubscription {
    pub endpoint: String,
    pub user_id: Uuid,
    /// Browser's P-256 public key (uncompressed, 65 bytes) and auth secret (16 bytes).
    pub p256dh: Vec<u8>,
    pub auth: Vec<u8>,
}

#[async_trait]
pub trait PushSubscriptions: Send + Sync {
    /// Upserts (an endpoint moving to another account follows the latest sign-in) and keeps
    /// at most `keep` per user, dropping the oldest.
    async fn save(&self, sub: &PushSubscription, keep: i64) -> Result<(), DomainError>;
    async fn remove(&self, user_id: Uuid, endpoint: &str) -> Result<(), DomainError>;
    async fn for_user(&self, user_id: Uuid) -> Result<Vec<PushSubscription>, DomainError>;
    async fn forget(&self, endpoint: &str) -> Result<(), DomainError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushOutcome {
    Sent,
    /// The push service says the subscription no longer exists (404/410): delete it.
    Gone,
}

#[async_trait]
pub trait PushSender: Send + Sync {
    /// VAPID public key (uncompressed P-256) for `PushManager.subscribe`.
    fn public_key(&self) -> Vec<u8>;
    async fn send(
        &self,
        sub: &PushSubscription,
        payload: &[u8],
    ) -> Result<PushOutcome, DomainError>;
}
