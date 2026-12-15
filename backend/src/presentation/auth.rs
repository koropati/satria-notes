use std::net::{IpAddr, SocketAddr};

use axum::extract::{ConnectInfo, FromRequestParts, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use serde::Deserialize;
use uuid::Uuid;

use super::AppState;
use super::error::{ApiError, ApiJson};
use crate::application::auth::{AuthTokens, UserView};
use crate::domain::events::Actor;
use crate::domain::{DomainError, Role};
use crate::infrastructure::redis_store::REFRESH_TTL_SECS;

const REFRESH_COOKIE: &str = "notes_refresh";
const REFRESH_PATH: &str = "/api/v1/auth";

/// Authenticated caller (valid, unrevoked access JWT). Also applies the per-user API rate limit.
#[derive(Debug, Clone, Copy)]
pub struct AuthUser {
    pub id: Uuid,
    pub role: Role,
    pub session: Uuid,
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let token = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .ok_or(DomainError::Unauthorized)?;
        let claims = state.auth.authenticate(token.trim()).await?;
        state
            .limiter
            .hit(&format!("api:{}", claims.user_id), 300, 60)
            .await?;
        Ok(Self {
            id: claims.user_id,
            role: claims.role,
            session: claims.session,
        })
    }
}

/// `AuthUser` with the `admin` role; everyone else gets 403.
#[derive(Debug, Clone, Copy)]
pub struct AdminUser(pub AuthUser);

impl FromRequestParts<AppState> for AdminUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let user = AuthUser::from_request_parts(parts, state).await?;
        if user.role != Role::Admin {
            return Err(DomainError::Forbidden("admin only").into());
        }
        Ok(Self(user))
    }
}

/// Peer address, or the visitor address from Cloudflare / a proxy when `TRUST_PROXY` is set.
pub struct ClientIp(pub String);

impl FromRequestParts<AppState> for ClientIp {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let forwarded = || {
            let h = &parts.headers;
            h.get("cf-connecting-ip")
                .and_then(|v| v.to_str().ok())
                .or_else(|| {
                    h.get("x-forwarded-for")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.split(',').next())
                })
                .and_then(|v| v.trim().parse::<IpAddr>().ok())
        };
        let peer = || {
            parts
                .extensions
                .get::<ConnectInfo<SocketAddr>>()
                .map(|c| c.0.ip())
        };
        let ip = if state.trust_proxy {
            forwarded().or_else(peer)
        } else {
            peer()
        };
        Ok(Self(
            ip.map_or_else(|| "unknown".into(), |ip| ip.to_string()),
        ))
    }
}

/// Tauri/mobile clients cannot use the SameSite cookie, so they get the refresh token in the body.
fn is_native(headers: &HeaderMap) -> bool {
    headers
        .get("x-client")
        .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"native"))
}

fn refresh_cookie(state: &AppState, value: String, max_age_secs: i64) -> Cookie<'static> {
    Cookie::build((REFRESH_COOKIE, value))
        .http_only(true)
        .secure(state.secure_cookies)
        .same_site(SameSite::Strict)
        .path(REFRESH_PATH)
        .max_age(time::Duration::seconds(max_age_secs))
        .build()
}

#[derive(serde::Serialize)]
struct TokenResponse {
    access_token: String,
    token_type: &'static str,
    expires_in: u64,
    user: UserView,
    #[serde(skip_serializing_if = "Option::is_none")]
    refresh_token: Option<String>,
}

fn token_response(
    state: &AppState,
    headers: &HeaderMap,
    jar: CookieJar,
    status: StatusCode,
    t: AuthTokens,
) -> impl IntoResponse + use<> {
    let native = is_native(headers);
    let jar = if native {
        jar
    } else {
        jar.add(refresh_cookie(
            state,
            t.refresh_token.clone(),
            REFRESH_TTL_SECS as i64,
        ))
    };
    let body = TokenResponse {
        access_token: t.access_token,
        token_type: "Bearer",
        expires_in: t.expires_in,
        user: t.user,
        refresh_token: native.then_some(t.refresh_token),
    };
    (status, jar, axum::Json(body))
}

pub async fn captcha(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
) -> Result<impl IntoResponse, ApiError> {
    state.limiter.hit(&format!("captcha:{ip}"), 30, 60).await?;
    Ok(axum::Json(state.auth.captcha.challenge()?))
}

#[derive(Deserialize)]
pub struct RegisterRequest {
    name: String,
    email: String,
    password: String,
    captcha: String,
}

pub async fn register(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    jar: CookieJar,
    ApiJson(req): ApiJson<RegisterRequest>,
) -> Result<impl IntoResponse, ApiError> {
    state.limiter.hit(&format!("auth:{ip}"), 10, 60).await?;
    let tokens = state
        .auth
        .register(&req.name, &req.email, &req.password, &req.captcha)
        .await?;
    Ok(token_response(
        &state,
        &headers,
        jar,
        StatusCode::CREATED,
        tokens,
    ))
}

#[derive(Deserialize)]
pub struct LoginRequest {
    email: String,
    password: String,
    captcha: String,
}

pub async fn login(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    jar: CookieJar,
    ApiJson(req): ApiJson<LoginRequest>,
) -> Result<impl IntoResponse, ApiError> {
    state.limiter.hit(&format!("auth:{ip}"), 10, 60).await?;
    let email_key = req.email.trim().to_lowercase();
    state
        .limiter
        .hit(&format!("login:{email_key}"), 5, 15 * 60)
        .await?;
    let tokens = state
        .auth
        .login(&req.email, &req.password, &req.captcha)
        .await?;
    Ok(token_response(
        &state,
        &headers,
        jar,
        StatusCode::OK,
        tokens,
    ))
}

#[derive(Deserialize, Default)]
pub struct RefreshRequest {
    refresh_token: Option<String>,
}

fn presented_refresh(jar: &CookieJar, body: Option<RefreshRequest>) -> Option<String> {
    body.and_then(|b| b.refresh_token)
        .or_else(|| jar.get(REFRESH_COOKIE).map(|c| c.value().to_owned()))
        .filter(|t| !t.is_empty())
}

pub async fn refresh(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    jar: CookieJar,
    body: Option<axum::Json<RefreshRequest>>,
) -> Result<impl IntoResponse, ApiError> {
    state.limiter.hit(&format!("refresh:{ip}"), 60, 60).await?;
    let token = presented_refresh(&jar, body.map(|b| b.0)).ok_or(DomainError::Unauthorized)?;
    let tokens = state.auth.refresh(&token).await?;
    Ok(token_response(
        &state,
        &headers,
        jar,
        StatusCode::OK,
        tokens,
    ))
}

pub async fn logout(
    State(state): State<AppState>,
    jar: CookieJar,
    body: Option<axum::Json<RefreshRequest>>,
) -> Result<impl IntoResponse, ApiError> {
    if let Some(token) = presented_refresh(&jar, body.map(|b| b.0)) {
        state.auth.logout(&token).await?;
    }
    let jar = jar.remove(refresh_cookie(&state, String::new(), 0));
    Ok((StatusCode::NO_CONTENT, jar))
}

#[derive(Deserialize)]
pub struct ForgotRequest {
    email: String,
    captcha: String,
}

pub async fn forgot_password(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    ApiJson(req): ApiJson<ForgotRequest>,
) -> Result<StatusCode, ApiError> {
    state
        .limiter
        .hit(&format!("forgot:{ip}"), 5, 15 * 60)
        .await?;
    state.auth.forgot_password(&req.email, &req.captcha).await?;
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
pub struct ResetRequest {
    token: String,
    password: String,
}

pub async fn reset_password(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    ApiJson(req): ApiJson<ResetRequest>,
) -> Result<StatusCode, ApiError> {
    state.limiter.hit(&format!("auth:{ip}"), 10, 60).await?;
    state.auth.reset_password(&req.token, &req.password).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn me(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<axum::Json<UserView>, ApiError> {
    Ok(axum::Json(state.auth.me(user.id).await?))
}

/// Authenticated writer plus the client id (`X-Client-Id`) used to tag real-time events.
impl FromRequestParts<AppState> for Actor {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let user = AuthUser::from_request_parts(parts, state).await?;
        let origin = parts
            .headers
            .get("x-client-id")
            .and_then(|v| v.to_str().ok())
            .filter(|v| {
                (1..=64).contains(&v.len())
                    && v.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            })
            .map(str::to_owned);
        Ok(Actor {
            user_id: user.id,
            origin,
        })
    }
}
