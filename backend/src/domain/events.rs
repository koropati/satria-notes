//! Real-time deltas pushed to every open tab/device of a user. Payloads carry ids and
//! non-sensitive metadata only; clients refetch an entry when its content changed.
use async_trait::async_trait;
use serde::Serialize;
use uuid::Uuid;

use super::DomainError;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Event {
    #[serde(rename = "type")]
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<i32>,
    /// `X-Client-Id` of the tab that caused the change, so it can ignore its own echo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(skip_serializing_if = "serde_json::Value::is_null")]
    pub patch: serde_json::Value,
}

#[async_trait]
pub trait EventBus: Send + Sync {
    async fn publish(&self, user_id: Uuid, event: &Event) -> Result<(), DomainError>;
}

/// Who performed a write: the user plus the originating client (tab/device), if known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Actor {
    pub user_id: Uuid,
    pub origin: Option<String>,
}

impl Actor {
    pub fn user(user_id: Uuid) -> Self {
        Self {
            user_id,
            origin: None,
        }
    }
}
