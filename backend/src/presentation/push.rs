//! `/api/v1/push/*`: Web Push subscriptions for reminder notifications.
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Deserialize;

use super::AppState;
use super::auth::AuthUser;
use super::error::{ApiError, ApiJson};
use crate::application::b64;
use crate::domain::push::PushSubscription;

/// The VAPID public key, base64url as `PushManager.subscribe` expects it.
pub async fn key(State(s): State<AppState>, _user: AuthUser) -> Json<serde_json::Value> {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    Json(serde_json::json!({ "key": URL_SAFE_NO_PAD.encode(s.reminders.public_key()) }))
}

/// `PushSubscription.toJSON()` from the browser.
#[derive(Deserialize)]
pub struct SubscriptionJson {
    endpoint: String,
    keys: KeysJson,
}

#[derive(Deserialize)]
struct KeysJson {
    #[serde(with = "b64::url")]
    p256dh: Vec<u8>,
    #[serde(with = "b64::url")]
    auth: Vec<u8>,
}

pub async fn subscribe(
    State(s): State<AppState>,
    user: AuthUser,
    ApiJson(b): ApiJson<SubscriptionJson>,
) -> Result<StatusCode, ApiError> {
    s.reminders
        .subscribe(PushSubscription {
            endpoint: b.endpoint,
            user_id: user.id,
            p256dh: b.keys.p256dh,
            auth: b.keys.auth,
        })
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct EndpointJson {
    endpoint: String,
}

pub async fn unsubscribe(
    State(s): State<AppState>,
    user: AuthUser,
    ApiJson(b): ApiJson<EndpointJson>,
) -> Result<StatusCode, ApiError> {
    s.reminders.unsubscribe(user.id, &b.endpoint).await?;
    Ok(StatusCode::NO_CONTENT)
}
