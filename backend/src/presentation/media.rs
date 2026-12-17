use axum::Json;
use axum::extract::{Multipart, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use uuid::Uuid;

use super::AppState;
use super::auth::AuthUser;
use super::error::{ApiError, ApiJson, ApiPath};
use crate::application::b64;
use crate::application::media::{LinkPreview, MAX_UPLOAD_BYTES, MediaDto, Upload, Variant};
use crate::domain::DomainError;
use crate::domain::events::Actor;

type ApiResult<T> = Result<T, ApiError>;

fn bad(msg: &str) -> ApiError {
    DomainError::Validation(msg.into()).into()
}

/// `multipart/form-data` with client-encrypted parts: `id`, `entry_id`, `mime`, `width`,
/// `height`, `original`, `thumb`, optional `caption_enc`.
pub async fn upload(
    State(s): State<AppState>,
    actor: Actor,
    mut form: Multipart,
) -> ApiResult<impl IntoResponse> {
    s.limiter
        .hit(&format!("upload:{}", actor.user_id), 200, 3600)
        .await?;
    let (mut id, mut entry_id, mut mime, mut width, mut height) = (None, None, None, None, None);
    let (mut caption_enc, mut original, mut thumb) = (None, None, None);
    while let Some(field) = form.next_field().await.map_err(|e| bad(&e.body_text()))? {
        let name = field.name().unwrap_or_default().to_owned();
        let bytes = field.bytes().await.map_err(|e| bad(&e.body_text()))?;
        let text = || String::from_utf8(bytes.to_vec()).map_err(|_| bad("field is not text"));
        match name.as_str() {
            "id" => {
                id = Some(
                    text()?
                        .trim()
                        .parse::<Uuid>()
                        .map_err(|_| bad("id is not a UUID"))?,
                )
            }
            "entry_id" => {
                entry_id = Some(
                    text()?
                        .trim()
                        .parse::<Uuid>()
                        .map_err(|_| bad("entry_id is not a UUID"))?,
                )
            }
            "mime" => mime = Some(text()?.trim().to_owned()),
            "width" => width = text()?.trim().parse::<i32>().ok(),
            "height" => height = text()?.trim().parse::<i32>().ok(),
            "caption_enc" => caption_enc = Some(bytes.to_vec()),
            "original" => {
                if bytes.len() > MAX_UPLOAD_BYTES {
                    return Err(bad("images are limited to 15 MB"));
                }
                original = Some(bytes.to_vec());
            }
            "thumb" => thumb = Some(bytes.to_vec()),
            _ => {}
        }
    }
    let upload = Upload {
        id: id.ok_or_else(|| bad("id is required"))?,
        entry_id: entry_id.ok_or_else(|| bad("entry_id is required"))?,
        mime: mime.ok_or_else(|| bad("mime is required"))?,
        width: width.ok_or_else(|| bad("width is required"))?,
        height: height.ok_or_else(|| bad("height is required"))?,
        caption_enc,
        original: original.ok_or_else(|| bad("original is required"))?,
        thumb: thumb.ok_or_else(|| bad("thumb is required"))?,
    };
    Ok((
        StatusCode::CREATED,
        Json(s.media.upload(&actor, upload).await?),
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
    #[serde(default, with = "b64::option")]
    caption_enc: Option<Vec<u8>>,
}

pub async fn set_caption(
    State(s): State<AppState>,
    actor: Actor,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(b): ApiJson<CaptionBody>,
) -> ApiResult<Json<MediaDto>> {
    Ok(Json(s.media.set_caption(&actor, id, b.caption_enc).await?))
}

pub async fn delete(
    State(s): State<AppState>,
    actor: Actor,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<StatusCode> {
    s.media.delete(&actor, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Encrypted bytes; the client decrypts into a Blob URL. A media id's content never changes,
/// so private clients may cache it for a long time.
pub async fn download(
    State(s): State<AppState>,
    user: AuthUser,
    ApiPath((id, variant)): ApiPath<(Uuid, String)>,
) -> ApiResult<Response> {
    let variant = Variant::parse(&variant).ok_or(DomainError::NotFound)?;
    let bytes = s.media.download(user.id, id, variant).await?;
    let mut res = bytes.into_response();
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=31536000, immutable"),
    );
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    Ok(res)
}

#[derive(Deserialize)]
pub struct PreviewBody {
    url: String,
}

/// Fetches title/description/image for a pasted URL. Nothing about the URL is stored.
pub async fn preview(
    State(s): State<AppState>,
    user: AuthUser,
    ApiJson(b): ApiJson<PreviewBody>,
) -> ApiResult<Json<LinkPreview>> {
    s.limiter
        .hit(&format!("links:{}", user.id), 60, 3600)
        .await?;
    Ok(Json(s.media.preview(&b.url).await?))
}
