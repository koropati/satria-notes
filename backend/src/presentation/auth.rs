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
use crate::application::auth::{AuthTokens, Credentials, ResetMode, UserView};
use crate::application::b64;
use crate::domain::events::Actor;
use crate::domain::{DomainError, KdfParams, Role, WrappedKeys};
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
    /// Content key wrapped by the password-derived key (absent until keys are set up).
    #[serde(with = "b64::option")]
    wrapped_key: Option<Vec<u8>>,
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
        wrapped_key: t.wrapped_key,
        refresh_token: native.then_some(t.refresh_token),
    };
    (status, jar, axum::Json(body))
}

/// Wire form of `KdfParams`.
#[derive(Deserialize, serde::Serialize)]
pub struct KdfJson {
    #[serde(with = "b64")]
    salt: Vec<u8>,
    m: i32,
    t: i32,
    p: i32,
}

impl From<KdfJson> for KdfParams {
    fn from(k: KdfJson) -> Self {
        KdfParams {
            salt: k.salt,
            m: k.m,
            t: k.t,
            p: k.p,
        }
    }
}

impl From<KdfParams> for KdfJson {
    fn from(k: KdfParams) -> Self {
        KdfJson {
            salt: k.salt,
            m: k.m,
            t: k.t,
            p: k.p,
        }
    }
}

/// Wire form of `WrappedKeys`.
#[derive(Deserialize)]
pub struct KeysJson {
    #[serde(with = "b64")]
    wrapped_key: Vec<u8>,
    #[serde(with = "b64")]
    recovery_wrapped_key: Vec<u8>,
    #[serde(with = "b64")]
    key_check: Vec<u8>,
}

impl From<KeysJson> for WrappedKeys {
    fn from(k: KeysJson) -> Self {
        WrappedKeys {
            wrapped_key: k.wrapped_key,
            recovery_wrapped_key: k.recovery_wrapped_key,
            key_check: k.key_check,
        }
    }
}

pub async fn captcha(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
) -> Result<impl IntoResponse, ApiError> {
    state.limiter.hit(&format!("captcha:{ip}"), 30, 60).await?;
    Ok(axum::Json(state.auth.captcha.challenge()?))
}

#[derive(Deserialize)]
pub struct PreloginRequest {
    email: String,
}

/// KDF parameters for an email, so the client can derive its auth key before logging in.
pub async fn prelogin(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    ApiJson(req): ApiJson<PreloginRequest>,
) -> Result<axum::Json<KdfJson>, ApiError> {
    state.limiter.hit(&format!("prelogin:{ip}"), 30, 60).await?;
    Ok(axum::Json(state.auth.prelogin(&req.email).await?.into()))
}

#[derive(Deserialize)]
pub struct RegisterRequest {
    name: String,
    email: String,
    #[serde(with = "b64")]
    auth_key: Vec<u8>,
    kdf: KdfJson,
    keys: KeysJson,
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
    let creds = Credentials {
        auth_key: req.auth_key,
        kdf: req.kdf.into(),
    };
    let tokens = state
        .auth
        .register(&req.name, &req.email, creds, req.keys.into(), &req.captcha)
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
    #[serde(with = "b64")]
    auth_key: Vec<u8>,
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
        .login(&req.email, &req.auth_key, &req.captcha)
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
pub struct ResetInfoRequest {
    token: String,
}

#[derive(serde::Serialize)]
struct ResetInfoResponse {
    #[serde(with = "b64::option")]
    recovery_wrapped_key: Option<Vec<u8>>,
    #[serde(with = "b64::option")]
    key_check: Option<Vec<u8>>,
}

/// Recovery-wrapped key for the reset page (the token stays valid).
pub async fn reset_info(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    ApiJson(req): ApiJson<ResetInfoRequest>,
) -> Result<impl IntoResponse, ApiError> {
    state.limiter.hit(&format!("auth:{ip}"), 10, 60).await?;
    let (recovery_wrapped_key, key_check) = state.auth.reset_info(&req.token).await?;
    Ok(axum::Json(ResetInfoResponse {
        recovery_wrapped_key,
        key_check,
    }))
}

#[derive(Deserialize)]
pub struct ResetRequest {
    token: String,
    #[serde(with = "b64")]
    auth_key: Vec<u8>,
    kdf: KdfJson,
    /// With the recovery key: the same content key re-wrapped for the new password.
    #[serde(default, with = "b64::option")]
    wrapped_key: Option<Vec<u8>>,
    #[serde(default, with = "b64::option")]
    key_check: Option<Vec<u8>>,
    /// Without it: brand-new keys, and every entry is deleted.
    #[serde(default)]
    new_keys: Option<KeysJson>,
}

pub async fn reset_password(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    ApiJson(req): ApiJson<ResetRequest>,
) -> Result<StatusCode, ApiError> {
    state.limiter.hit(&format!("auth:{ip}"), 10, 60).await?;
    let mode = match (req.wrapped_key, req.key_check, req.new_keys) {
        (Some(wrapped_key), Some(key_check), None) => ResetMode::Recover {
            wrapped_key,
            key_check,
        },
        (None, None, Some(keys)) => ResetMode::Wipe { keys: keys.into() },
        _ => {
            return Err(DomainError::Validation(
                "send wrapped_key + key_check (recovery) or new_keys (start over)".into(),
            )
            .into());
        }
    };
    let creds = Credentials {
        auth_key: req.auth_key,
        kdf: req.kdf.into(),
    };
    state.auth.reset_password(&req.token, creds, mode).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn me(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<axum::Json<UserView>, ApiError> {
    Ok(axum::Json(state.auth.me(user.id).await?))
}

#[derive(serde::Serialize)]
struct MyKeys {
    kdf: KdfJson,
    #[serde(with = "b64::option")]
    wrapped_key: Option<Vec<u8>>,
}

/// For unlocking on a device that has a session but no cached key.
pub async fn my_keys(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<impl IntoResponse, ApiError> {
    let (kdf, wrapped_key) = state.auth.my_keys(user.id).await?;
    Ok(axum::Json(MyKeys {
        kdf: kdf.into(),
        wrapped_key,
    }))
}

/// First-time key setup (the seeded admin's first login).
pub async fn init_keys(
    State(state): State<AppState>,
    user: AuthUser,
    ApiJson(keys): ApiJson<KeysJson>,
) -> Result<StatusCode, ApiError> {
    state.auth.init_keys(user.id, keys.into()).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct ChangePasswordRequest {
    #[serde(with = "b64")]
    current_auth_key: Vec<u8>,
    #[serde(with = "b64")]
    auth_key: Vec<u8>,
    kdf: KdfJson,
    #[serde(with = "b64")]
    wrapped_key: Vec<u8>,
}

/// Answers with a fresh session (like login): every other device is signed out.
pub async fn change_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    jar: CookieJar,
    user: AuthUser,
    ApiJson(req): ApiJson<ChangePasswordRequest>,
) -> Result<impl IntoResponse, ApiError> {
    state
        .limiter
        .hit(&format!("password:{}", user.id), 5, 15 * 60)
        .await?;
    let creds = Credentials {
        auth_key: req.auth_key,
        kdf: req.kdf.into(),
    };
    let t = state
        .auth
        .change_password(user.id, &req.current_auth_key, creds, req.wrapped_key)
        .await?;
    Ok(token_response(&state, &headers, jar, StatusCode::OK, t))
}

#[derive(Deserialize)]
pub struct ProfileRequest {
    name: String,
    email: String,
    /// Required only when the email changes.
    #[serde(default, with = "b64::option")]
    current_auth_key: Option<Vec<u8>>,
}

pub async fn update_profile(
    State(state): State<AppState>,
    user: AuthUser,
    ApiJson(req): ApiJson<ProfileRequest>,
) -> Result<axum::Json<UserView>, ApiError> {
    if req.current_auth_key.is_some() {
        state
            .limiter
            .hit(&format!("password:{}", user.id), 5, 15 * 60)
            .await?;
    }
    Ok(axum::Json(
        state
            .auth
            .update_profile(
                user.id,
                &req.name,
                &req.email,
                req.current_auth_key.as_deref(),
            )
            .await?,
    ))
}

/// Raw encrypted bytes (`application/octet-stream`), max 512 KB.
pub async fn put_avatar(
    State(state): State<AppState>,
    user: AuthUser,
    body: axum::body::Bytes,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    let v = state.profile.set_avatar(user.id, &body).await?;
    Ok(axum::Json(serde_json::json!({ "avatar_version": v })))
}

pub async fn get_avatar(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<impl IntoResponse, ApiError> {
    let bytes = state.profile.avatar(user.id).await?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream"),
            (header::CACHE_CONTROL, "private, no-store"),
        ],
        bytes,
    ))
}

pub async fn delete_avatar(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<StatusCode, ApiError> {
    state.profile.delete_avatar(user.id).await?;
    Ok(StatusCode::NO_CONTENT)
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
