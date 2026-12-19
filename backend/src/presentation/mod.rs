pub mod admin;
pub mod auth;
pub mod entries;
pub mod error;
pub mod media;
pub mod push;
pub mod web;
pub mod ws;

use std::sync::Arc;

use axum::extract::DefaultBodyLimit;
use axum::routing::{delete, get, post, put};
use axum::{Router, extract::State, http::StatusCode};
use sqlx::PgPool;
use tower_http::trace::TraceLayer;

use crate::application::admin::AdminService;
use crate::application::auth::AuthService;
use crate::application::entries::EntryService;
use crate::application::media::{MAX_UPLOAD_BYTES, MediaService};
use crate::application::profile::{MAX_AVATAR_BYTES, ProfileService};
use crate::domain::DomainError;
use crate::domain::auth::RateLimiter;
use crate::infrastructure::realtime::Hub;
use crate::infrastructure::redis_store::RedisStore;
use error::ApiError;

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub redis: RedisStore,
    pub auth: Arc<AuthService>,
    pub admin: Arc<AdminService>,
    pub entries: Arc<EntryService>,
    pub media: Arc<MediaService>,
    pub profile: Arc<ProfileService>,
    pub reminders: Arc<crate::application::reminders::ReminderService>,
    pub hub: Arc<Hub>,
    pub limiter: Arc<dyn RateLimiter>,
    pub trust_proxy: bool,
    pub secure_cookies: bool,
    pub public_url: String,
    /// Built frontend to serve (`STATIC_DIR`); `None` = API only (dev with Vite's server).
    pub static_dir: Option<std::path::PathBuf>,
}

pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .route("/captcha", get(auth::captcha))
        .route("/auth/prelogin", post(auth::prelogin))
        .route("/auth/register", post(auth::register))
        .route("/auth/login", post(auth::login))
        .route("/auth/refresh", post(auth::refresh))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/forgot", post(auth::forgot_password))
        .route("/auth/reset", post(auth::reset_password))
        .route("/auth/reset/info", post(auth::reset_info))
        .route("/me", get(auth::me).patch(auth::update_profile))
        .route(
            "/me/avatar",
            get(auth::get_avatar)
                .put(auth::put_avatar)
                .delete(auth::delete_avatar)
                .layer(DefaultBodyLimit::max(MAX_AVATAR_BYTES + 1024)),
        )
        .route("/me/keys", get(auth::my_keys).post(auth::init_keys))
        .route("/me/password", post(auth::change_password))
        .route("/entries", get(entries::list).post(entries::create))
        .route("/entries/diary", get(entries::diary))
        .route("/entries/trash/empty", post(entries::empty_trash))
        .route(
            "/entries/{id}",
            get(entries::get)
                .patch(entries::update)
                .delete(entries::trash),
        )
        .route("/entries/{id}/restore", post(entries::restore))
        .route("/entries/{id}/purge", delete(entries::purge))
        .route("/entries/{id}/labels", put(entries::set_labels))
        .route(
            "/labels",
            get(entries::list_labels).post(entries::create_label),
        )
        .route(
            "/labels/{id}",
            axum::routing::patch(entries::rename_label).delete(entries::delete_label),
        )
        .route("/search", post(entries::search))
        .route("/push/key", get(push::key))
        .route(
            "/push/subscriptions",
            post(push::subscribe).delete(push::unsubscribe),
        )
        .route("/ws/ticket", post(ws::ticket))
        .route(
            "/media",
            post(media::upload).layer(DefaultBodyLimit::max(MAX_UPLOAD_BYTES + 64 * 1024)),
        )
        .route(
            "/media/{id}",
            axum::routing::patch(media::set_caption).delete(media::delete),
        )
        .route("/media/{id}/{variant}", get(media::download))
        .route("/entries/{id}/media", get(media::list))
        .route("/link-preview", post(media::preview))
        .route("/admin/metrics", get(admin::metrics))
        .route("/admin/users", get(admin::list_users))
        .route("/admin/users/invite", post(admin::invite))
        .route(
            "/admin/users/{id}",
            axum::routing::patch(admin::update_user).delete(admin::delete_user),
        )
        .route(
            "/admin/users/{id}/reset-password",
            post(admin::reset_password),
        )
        // Unknown API paths are a JSON 404, never the SPA's index.html.
        .fallback(|| async { ApiError(DomainError::NotFound) });

    let public_url = state.public_url.clone();
    let static_dir = state.static_dir.clone();
    let app = Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/readyz", get(readyz))
        .route("/ws", get(ws::connect))
        .nest("/api/v1", api)
        .with_state(state);
    let app = match static_dir {
        Some(dir) => web::spa(app, &dir),
        None => app,
    };
    web::harden(app, &public_url).layer(TraceLayer::new_for_http())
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
