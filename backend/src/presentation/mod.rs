pub mod auth;
pub mod error;

use std::sync::Arc;

use axum::routing::{get, post};
use axum::{Router, extract::State, http::StatusCode};
use sqlx::PgPool;
use tower_http::trace::TraceLayer;

use crate::application::auth::AuthService;
use crate::domain::auth::RateLimiter;
use crate::infrastructure::redis_store::RedisStore;
use auth::AdminUser;
use error::ApiError;

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub redis: RedisStore,
    pub auth: Arc<AuthService>,
    pub limiter: Arc<dyn RateLimiter>,
    pub trust_proxy: bool,
    pub secure_cookies: bool,
}

pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .route("/captcha", get(auth::captcha))
        .route("/auth/register", post(auth::register))
        .route("/auth/login", post(auth::login))
        .route("/auth/refresh", post(auth::refresh))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/forgot", post(auth::forgot_password))
        .route("/auth/reset", post(auth::reset_password))
        .route("/me", get(auth::me))
        .route("/admin/metrics", get(admin_metrics));

    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/readyz", get(readyz))
        .nest("/api/v1", api)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// Liveness is `/healthz` (process up); readiness also checks Postgres and Redis.
async fn readyz(State(s): State<AppState>) -> (StatusCode, &'static str) {
    if let Err(e) = sqlx::query("SELECT 1").execute(&s.db).await {
        tracing::warn!(error = %e, "readiness: database unavailable");
        return (StatusCode::SERVICE_UNAVAILABLE, "database unavailable");
    }
    if let Err(e) = s.redis.ping().await {
        tracing::warn!(error = %e, "readiness: redis unavailable");
        return (StatusCode::SERVICE_UNAVAILABLE, "redis unavailable");
    }
    (StatusCode::OK, "ready")
}

async fn admin_metrics(
    State(s): State<AppState>,
    _admin: AdminUser,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let users_total = s.auth.users.count().await?;
    Ok(axum::Json(
        serde_json::json!({ "users_total": users_total }),
    ))
}
