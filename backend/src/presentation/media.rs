use axum::Json;
use axum::extract::{Multipart, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use uuid::Uuid;

use super::AppState;
use super::auth::AuthUser;
use super::error::{ApiError, ApiJson, ApiPath, ApiQuery};
use crate::application::media::{LinkDto, MAX_UPLOAD_BYTES, MediaDto, Variant};
use crate::domain::DomainError;
use crate::domain::events::Actor;

type ApiResult<T> = Result<T, ApiError>;

fn bad(msg: &str) -> ApiError {
    DomainError::Validation(msg.into()).into()
}

/// `multipart/form-data`: `entry_id`, `file`, optional `caption`.
pub async fn upload(
    State(s): State<AppState>,
    actor: Actor,
    mut form: Multipart,
) -> ApiResult<impl IntoResponse> {
    s.limiter
        .hit(&format!("upload:{}", actor.user_id), 200, 3600)
        .await?;
    let (mut entry_id, mut caption, mut file) = (None, None, None);
    while let Some(field) = form.next_field().await.map_err(|e| bad(&e.body_text()))? {
        match field.name() {
            Some("entry_id") => {
                let text = field.text().await.map_err(|e| bad(&e.body_text()))?;
                entry_id = Some(
                    text.trim()
                        .parse::<Uuid>()
                        .map_err(|_| bad("entry_id is not a UUID"))?,
                );
            }
            Some("caption") => caption = Some(field.text().await.map_err(|e| bad(&e.body_text()))?),
            Some("file") => {
                let bytes = field.bytes().await.map_err(|e| bad(&e.body_text()))?;
                if bytes.len() > MAX_UPLOAD_BYTES {
                    return Err(bad("images are limited to 15 MB"));
                }
                file = Some(bytes.to_vec());
            }
            _ => {}
        }
    }
    let entry_id = entry_id.ok_or_else(|| bad("entry_id is required"))?;
    let file = file.ok_or_else(|| bad("file is required"))?;
    Ok((
        StatusCode::CREATED,
        Json(s.media.upload(&actor, entry_id, caption, file).await?),
    ))
}

pub async fn list(
    State(s): State<AppState>,
    user: AuthUser,
    ApiPath(entry_id): ApiPath<Uuid>,
) -> ApiResult<Json<Vec<MediaDto>>> {
    Ok(Json(s.media.list(user.id, entry_id).await?))
}

#[derive(Deserialize)]
pub struct CaptionBody {
    caption: Option<String>,
}

pub async fn set_caption(
    State(s): State<AppState>,
    actor: Actor,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(b): ApiJson<CaptionBody>,
) -> ApiResult<Json<MediaDto>> {
    Ok(Json(s.media.set_caption(&actor, id, b.caption).await?))
}

pub async fn delete(
    State(s): State<AppState>,
    actor: Actor,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<StatusCode> {
    s.media.delete(&actor, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct Signed {
    exp: i64,
    sig: String,
}

/// Unauthenticated by design (for `<img src>`); the HMAC signature in the query authorizes.
pub async fn serve(
    State(s): State<AppState>,
    ApiPath((id, variant)): ApiPath<(Uuid, String)>,
    ApiQuery(q): ApiQuery<Signed>,
) -> ApiResult<Response> {
    let variant = Variant::parse(&variant).ok_or(DomainError::NotFound)?;
    let served = s.media.serve(id, variant, q.exp, &q.sig).await?;
    let mut res = served.bytes.into_response();
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&served.mime)
            .unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=3600"),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    h.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("inline"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    Ok(res)
}

#[derive(Deserialize)]
pub struct LinkBody {
    url: String,
}

pub async fn add_link(
    State(s): State<AppState>,
    actor: Actor,
    ApiPath(entry_id): ApiPath<Uuid>,
    ApiJson(b): ApiJson<LinkBody>,
) -> ApiResult<impl IntoResponse> {
    s.limiter
        .hit(&format!("links:{}", actor.user_id), 60, 3600)
        .await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(s.media.add_link(&actor, entry_id, &b.url).await?),
    ))
}

pub async fn list_links(
    State(s): State<AppState>,
    user: AuthUser,
    ApiPath(entry_id): ApiPath<Uuid>,
) -> ApiResult<Json<Vec<LinkDto>>> {
    Ok(Json(s.media.list_links(user.id, entry_id).await?))
}

pub async fn delete_link(
    State(s): State<AppState>,
    actor: Actor,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<StatusCode> {
    s.media.delete_link(&actor, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
