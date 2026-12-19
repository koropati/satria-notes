//! Reminder notifications. When a reminder comes due, every device of the owner that allowed
//! notifications gets a Web Push. The payload carries the *encrypted* title: the service worker
//! decrypts it with the key on the device, so push services never see note content.
use std::sync::Arc;

use base64::{Engine, engine::general_purpose::STANDARD};
use uuid::Uuid;

use crate::domain::DomainError;
use crate::domain::entry::{DueReminder, EntryRepository};
use crate::domain::events::{Event, EventBus};
use crate::domain::push::{PushOutcome, PushSender, PushSubscription, PushSubscriptions};
use crate::infrastructure::web_push::allowed_endpoint;

const MAX_DEVICES: i64 = 20;
const BATCH: i64 = 100;
/// Push payloads are capped near 4 KB; longer titles fall back to a generic text.
const MAX_TITLE_IN_PUSH: usize = 2048;

pub struct ReminderService {
    pub entries: Arc<dyn EntryRepository>,
    pub subscriptions: Arc<dyn PushSubscriptions>,
    pub sender: Arc<dyn PushSender>,
    pub events: Arc<dyn EventBus>,
}

fn invalid(msg: &str) -> DomainError {
    DomainError::Validation(msg.into())
}

impl ReminderService {
    pub fn public_key(&self) -> Vec<u8> {
        self.sender.public_key()
    }

    pub async fn subscribe(&self, sub: PushSubscription) -> Result<(), DomainError> {
        if sub.endpoint.len() > 1024 || !allowed_endpoint(&sub.endpoint) {
            return Err(invalid("unsupported push service"));
        }
        if sub.p256dh.len() != 65 || sub.p256dh[0] != 4 || sub.auth.len() != 16 {
            return Err(invalid("invalid subscription keys"));
        }
        self.subscriptions.save(&sub, MAX_DEVICES).await
    }

    pub async fn unsubscribe(&self, user_id: Uuid, endpoint: &str) -> Result<(), DomainError> {
        self.subscriptions.remove(user_id, endpoint).await
    }

    /// Fires everything that is due; returns how many reminders fired.
    pub async fn tick(&self) -> Result<usize, DomainError> {
        let due = self.entries.fire_due(BATCH).await?;
        for r in &due {
            self.notify(r).await;
        }
        Ok(due.len())
    }

    async fn notify(&self, r: &DueReminder) {
        let event = Event {
            kind: "reminder.fired",
            id: Some(r.entry_id),
            version: None,
            origin: None,
            patch: serde_json::Value::Null,
        };
        if let Err(e) = self.events.publish(r.user_id, &event).await {
            tracing::warn!(error = %e, "reminder event publish failed");
        }
        let subs = match self.subscriptions.for_user(r.user_id).await {
            Ok(s) => s,
            Err(e) => return tracing::warn!(error = %e, "loading push subscriptions failed"),
        };
        let payload = serde_json::json!({
            "type": "reminder",
            "user_id": r.user_id,
            "entry_id": r.entry_id,
            "title_enc": (r.title_enc.len() <= MAX_TITLE_IN_PUSH).then(|| STANDARD.encode(&r.title_enc)),
        })
        .to_string();
        for sub in subs {
            match self.sender.send(&sub, payload.as_bytes()).await {
                Ok(PushOutcome::Sent) => {}
                Ok(PushOutcome::Gone) => {
                    if let Err(e) = self.subscriptions.forget(&sub.endpoint).await {
                        tracing::warn!(error = %e, "removing stale push subscription failed");
                    }
                }
                Err(e) => tracing::warn!(error = %e, "push failed"),
            }
        }
    }
}
