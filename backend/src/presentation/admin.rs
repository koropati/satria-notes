//! `/api/v1/admin/*`: every handler takes `AdminUser`, so non-admins get 403 before any work.
use std::time::Instant;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Deserialize;
use uuid::Uuid;

use super::AppState;
use super::auth::AdminUser;
use super::error::{ApiError, ApiJson, ApiPath, ApiQuery};
use crate::application::admin::{AdminUserDto, UserPage};
use crate::domain::{DomainError, Role, UserStatus};

type ApiResult<T> = Result<T, ApiError>;

fn role(s: Option<&str>) -> Result<Option<Role>, DomainError> {
    s.map(|r| Role::parse(r).ok_or_else(|| DomainError::Validation("role is admin or user".into())))
        .transpose()
}

fn status(s: Option<&str>) -> Result<Option<UserStatus>, DomainError> {
    s.map(|v| {
        UserStatus::parse(v)
            .ok_or_else(|| DomainError::Validation("status is active or suspended".into()))
    })
    .transpose()
}

#[derive(Deserialize)]
pub struct ListParams {
    q: Option<String>,
    role: Option<String>,
    status: Option<String>,
    cursor: Option<String>,
    limit: Option<i64>,
}

pub async fn list_users(
    State(s): State<AppState>,
    _admin: AdminUser,
    ApiQuery(p): ApiQuery<ListParams>,
) -> ApiResult<Json<UserPage>> {
    Ok(Json(
        s.admin
            .list_users(
                p.q,
                role(p.role.as_deref())?,
                status(p.status.as_deref())?,
                p.cursor.as_deref(),
                p.limit,
            )
            .await?,
    ))
}

#[derive(Deserialize)]
pub struct UpdateBody {
    role: Option<String>,
    status: Option<String>,
}

pub async fn update_user(
    State(s): State<AppState>,
    AdminUser(admin): AdminUser,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(b): ApiJson<UpdateBody>,
) -> ApiResult<Json<AdminUserDto>> {
    Ok(Json(
        s.admin
            .update_user(
                admin.id,
                id,
                role(b.role.as_deref())?,
                status(b.status.as_deref())?,
            )
            .await?,
    ))
}

#[derive(Deserialize)]
pub struct InviteBody {
    name: String,
    email: String,
    role: Option<String>,
}

#[derive(serde::Serialize)]
pub struct Invited {
    user: AdminUserDto,
    /// Single-use, valid 7 days. Shown once to the admin to pass on.
    activation_link: String,
}

pub async fn invite(
    State(s): State<AppState>,
    AdminUser(admin): AdminUser,
    ApiJson(b): ApiJson<InviteBody>,
) -> ApiResult<(StatusCode, Json<Invited>)> {
    let role = role(b.role.as_deref())?.unwrap_or(Role::User);
    let (user, activation_link) = s.admin.invite(admin.id, &b.name, &b.email, role).await?;
    Ok((
        StatusCode::CREATED,
        Json(Invited {
            user,
            activation_link,
        }),
    ))
}

pub async fn reset_password(
    State(s): State<AppState>,
    AdminUser(admin): AdminUser,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<StatusCode> {
    s.admin.trigger_reset(admin.id, id).await?;
    Ok(StatusCode::ACCEPTED)
}

pub async fn delete_user(
    State(s): State<AppState>,
    AdminUser(admin): AdminUser,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<StatusCode> {
    s.admin.delete_user(admin.id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Counts and health only — no user content.
pub async fn metrics(
    State(s): State<AppState>,
    _admin: AdminUser,
) -> ApiResult<Json<serde_json::Value>> {
    let c = s.admin.counts().await?;
    let t = Instant::now();
    let db_ok = sqlx::query("SELECT 1").execute(&s.db).await.is_ok();
    let db_ms = t.elapsed().as_secs_f64() * 1000.0;
    let t = Instant::now();
    let redis_ok = s.redis.ping().await.is_ok();
    let redis_ms = t.elapsed().as_secs_f64() * 1000.0;
    Ok(Json(serde_json::json!({
        "users": {
            "total": c.total,
            "active": c.active,
            "suspended": c.suspended,
            "admins": c.admins,
        },
        "entries_total": c.entries,
        "storage_bytes": c.storage_bytes,
        "websocket_connections": s.hub.connections(),
        "health": {
            "database": { "ok": db_ok, "latency_ms": db_ms },
            "redis": { "ok": redis_ok, "latency_ms": redis_ms },
        },
        "version": env!("CARGO_PKG_VERSION"),
    })))
}
