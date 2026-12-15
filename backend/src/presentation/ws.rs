//! `GET /ws?ticket=…`: one socket per tab/device. Server → client: event JSON, `hello`,
//! `pong`, `resync`. Client → server: `{"type":"ping"}` only (all writes go through REST).
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::extract::ws::{Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use serde::Deserialize;
use time::OffsetDateTime;
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

use super::AppState;
use super::auth::AuthUser;
use super::error::{ApiError, ApiQuery};
use crate::domain::DomainError;
use crate::infrastructure::realtime::RESYNC;
use crate::infrastructure::redis_store::WS_TICKET_TTL_SECS;

const HEARTBEAT: Duration = Duration::from_secs(30);

pub async fn ticket(
    State(s): State<AppState>,
    user: AuthUser,
) -> Result<Json<serde_json::Value>, ApiError> {
    let ticket = s.auth.sessions.issue_ws_ticket(user.id).await?;
    Ok(Json(
        serde_json::json!({ "ticket": ticket, "expires_in": WS_TICKET_TTL_SECS }),
    ))
}

#[derive(Deserialize)]
pub struct ConnectParams {
    ticket: String,
}

pub async fn connect(
    State(s): State<AppState>,
    ApiQuery(p): ApiQuery<ConnectParams>,
    ws: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    let user = s
        .auth
        .sessions
        .consume_ws_ticket(&p.ticket)
        .await?
        .ok_or(DomainError::Unauthorized)?;
    Ok(ws
        .max_message_size(4 * 1024)
        .on_upgrade(move |socket| session(s, user, socket)))
}

fn text(s: &str) -> Message {
    Message::Text(Utf8Bytes::from(s))
}

/// Revoked after the socket opened (password reset, suspension, logout everywhere)?
async fn revoked(s: &AppState, user: Uuid, opened_at: i64) -> bool {
    matches!(s.auth.sessions.min_iat(user).await, Ok(Some(min)) if min > opened_at)
}

async fn session(s: AppState, user: Uuid, mut socket: WebSocket) {
    let opened_at = OffsetDateTime::now_utc().unix_timestamp();
    let mut events = s.hub.subscribe(user);
    let mut heartbeat = tokio::time::interval(HEARTBEAT);
    heartbeat.tick().await;

    if socket.send(text(r#"{"type":"hello"}"#)).await.is_ok() {
        loop {
            tokio::select! {
                event = events.recv() => {
                    let msg = match event {
                        Ok(payload) => text(&payload),
                        Err(RecvError::Lagged(_)) => text(RESYNC),
                        Err(RecvError::Closed) => break,
                    };
                    if socket.send(msg).await.is_err() {
                        break;
                    }
                }
                incoming = socket.recv() => match incoming {
                    Some(Ok(Message::Text(t))) if t.contains("\"ping\"") => {
                        if socket.send(text(r#"{"type":"pong"}"#)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                    Some(Ok(_)) => {}
                },
                _ = heartbeat.tick() => {
                    if revoked(&s, user, opened_at).await {
                        let _ = socket.send(Message::Close(None)).await;
                        break;
                    }
                    if socket.send(Message::Ping(Default::default())).await.is_err() {
                        break;
                    }
                }
            }
        }
    }
    drop(events);
    s.hub.release(user);
}
