//! Per-instance WebSocket fan-out. One Redis connection pattern-subscribes to every user's
//! event channel; messages are forwarded to the sockets of that user open on this instance.
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures_util::StreamExt;
use tokio::sync::{broadcast, watch};
use uuid::Uuid;

/// Sent to clients when events may have been missed; they should refetch.
pub const RESYNC: &str = r#"{"type":"resync"}"#;
/// Buffered events per user before a slow socket is told to resync instead.
const PER_USER_BUFFER: usize = 64;

pub struct Hub {
    channels: Mutex<HashMap<Uuid, broadcast::Sender<Arc<str>>>>,
    ready: watch::Receiver<bool>,
}

impl Hub {
    /// Starts the background subscriber; it reconnects on its own if Redis drops.
    pub fn start(redis_url: &str, channel_prefix: String) -> Result<Arc<Self>, redis::RedisError> {
        let client = redis::Client::open(redis_url)?;
        let (ready_tx, ready) = watch::channel(false);
        let hub = Arc::new(Self {
            channels: Mutex::new(HashMap::new()),
            ready,
        });
        tokio::spawn(run(client, channel_prefix, Arc::downgrade(&hub), ready_tx));
        Ok(hub)
    }

    /// Resolves once the Redis subscription is active (startup ordering, tests).
    pub async fn wait_ready(&self) {
        let mut ready = self.ready.clone();
        let _ = ready.wait_for(|r| *r).await;
    }

    pub fn subscribe(&self, user_id: Uuid) -> broadcast::Receiver<Arc<str>> {
        self.channels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(user_id)
            .or_insert_with(|| broadcast::channel(PER_USER_BUFFER).0)
            .subscribe()
    }

    /// Call after a socket's receiver is dropped; frees the user's channel when it was the last.
    pub fn release(&self, user_id: Uuid) {
        let mut channels = self.channels.lock().unwrap_or_else(PoisonError::into_inner);
        if channels
            .get(&user_id)
            .is_some_and(|tx| tx.receiver_count() == 0)
        {
            channels.remove(&user_id);
        }
    }

    pub fn connections(&self) -> usize {
        self.channels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .map(broadcast::Sender::receiver_count)
            .sum()
    }

    fn dispatch(&self, user_id: Uuid, payload: Arc<str>) {
        let channels = self.channels.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(tx) = channels.get(&user_id) {
            // Err only means nobody is listening right now.
            let _ = tx.send(payload);
        }
    }

    fn resync_all(&self) {
        let channels = self.channels.lock().unwrap_or_else(PoisonError::into_inner);
        let msg: Arc<str> = Arc::from(RESYNC);
        for tx in channels.values() {
            let _ = tx.send(msg.clone());
        }
    }
}

async fn run(
    client: redis::Client,
    prefix: String,
    hub: std::sync::Weak<Hub>,
    ready: watch::Sender<bool>,
) {
    let pattern = format!("{prefix}*");
    let mut first = true;
    loop {
        match client.get_async_pubsub().await {
            Ok(mut pubsub) => match pubsub.psubscribe(&pattern).await {
                Ok(()) => {
                    let _ = ready.send(true);
                    if !first && let Some(hub) = hub.upgrade() {
                        hub.resync_all();
                    }
                    first = false;
                    let mut messages = pubsub.on_message();
                    while let Some(msg) = messages.next().await {
                        let Some(hub) = hub.upgrade() else { return };
                        let user = msg
                            .get_channel_name()
                            .strip_prefix(&prefix)
                            .and_then(|u| u.parse::<Uuid>().ok());
                        if let (Some(user), Ok(payload)) = (user, msg.get_payload::<String>()) {
                            hub.dispatch(user, Arc::from(payload));
                        }
                    }
                    tracing::warn!("realtime subscription ended, reconnecting");
                }
                Err(e) => tracing::warn!(error = %e, "realtime psubscribe failed"),
            },
            Err(e) => tracing::warn!(error = %e, "realtime redis connection failed"),
        }
        let _ = ready.send(false);
        if hub.strong_count() == 0 {
            return;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}
