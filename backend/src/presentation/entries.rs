use axum::extract::State;
use axum::http::StatusCode;
use axum::{Json, response::IntoResponse};
use serde::Deserialize;
use time::Date;
use uuid::Uuid;

use super::AppState;
use super::auth::AuthUser;
use super::error::{ApiError, ApiJson, ApiPath, ApiQuery};
use crate::application::entries::{EntryDto, EntryPatch, LabelDto, NewEntry, Page, iso_date};
use crate::domain::DomainError;
use crate::domain::entry::{EntryKind, EntryView};
use crate::domain::events::Actor;

type ApiResult<T> = Result<T, ApiError>;

fn kind(s: Option<&str>) -> Result<Option<EntryKind>, DomainError> {
    s.map(|k| {
        EntryKind::parse(k).ok_or_else(|| DomainError::Validation("kind is note or diary".into()))
    })
    .transpose()
}

#[derive(Deserialize)]
pub struct ListParams {
    kind: Option<String>,
    view: Option<String>,
    label: Option<Uuid>,
    cursor: Option<String>,
    limit: Option<i64>,
}

pub async fn list(
    State(s): State<AppState>,
    user: AuthUser,
    ApiQuery(p): ApiQuery<ListParams>,
) -> ApiResult<Json<Page>> {
    let view = match p.view.as_deref() {
        None => EntryView::Active,
        Some(v) => EntryView::parse(v)
            .ok_or_else(|| DomainError::Validation("view is active, archived or trash".into()))?,
    };
    Ok(Json(
        s.entries
            .list(
                user.id,
                kind(p.kind.as_deref())?,
                view,
                p.label,
                p.cursor.as_deref(),
                p.limit,
            )
            .await?,
    ))
}

pub async fn create(
    State(s): State<AppState>,
    actor: Actor,
    ApiJson(new): ApiJson<NewEntry>,
) -> ApiResult<impl IntoResponse> {
    Ok((
        StatusCode::CREATED,
        Json(s.entries.create(&actor, new).await?),
    ))
}

#[derive(Deserialize)]
pub struct DiaryParams {
    #[serde(with = "iso_date")]
    from: Date,
    #[serde(with = "iso_date")]
    to: Date,
}

pub async fn diary(
    State(s): State<AppState>,
    user: AuthUser,
    ApiQuery(p): ApiQuery<DiaryParams>,
) -> ApiResult<Json<Vec<EntryDto>>> {
    Ok(Json(s.entries.diary(user.id, p.from, p.to).await?))
}

pub async fn get(
    State(s): State<AppState>,
    user: AuthUser,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<Json<EntryDto>> {
    Ok(Json(s.entries.get(user.id, id).await?))
}

pub async fn update(
    State(s): State<AppState>,
    actor: Actor,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(patch): ApiJson<EntryPatch>,
) -> ApiResult<Json<EntryDto>> {
    Ok(Json(s.entries.update(&actor, id, patch).await?))
}

/// `DELETE /entries/{id}` moves to trash (restorable); `/purge` deletes for good.
pub async fn trash(
    State(s): State<AppState>,
    actor: Actor,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<Json<EntryDto>> {
    Ok(Json(s.entries.trash(&actor, id).await?))
}

pub async fn restore(
    State(s): State<AppState>,
    actor: Actor,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<Json<EntryDto>> {
    Ok(Json(s.entries.restore(&actor, id).await?))
}

pub async fn purge(
    State(s): State<AppState>,
    actor: Actor,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<StatusCode> {
    s.entries.purge(&actor, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn empty_trash(
    State(s): State<AppState>,
    actor: Actor,
) -> ApiResult<Json<serde_json::Value>> {
    let ids = s.entries.empty_trash(&actor).await?;
    Ok(Json(serde_json::json!({ "deleted": ids.len() })))
}

#[derive(Deserialize, Default)]
pub struct ToggleBody {
    checked: Option<bool>,
}

pub async fn toggle_item(
    State(s): State<AppState>,
    actor: Actor,
    ApiPath((id, item_id)): ApiPath<(Uuid, Uuid)>,
    body: Option<Json<ToggleBody>>,
) -> ApiResult<Json<EntryDto>> {
    let checked = body.and_then(|b| b.0.checked);
    Ok(Json(
        s.entries.toggle_item(&actor, id, item_id, checked).await?,
    ))
}

#[derive(Deserialize)]
pub struct LabelsBody {
    label_ids: Vec<Uuid>,
}

pub async fn set_labels(
    State(s): State<AppState>,
    actor: Actor,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(b): ApiJson<LabelsBody>,
) -> ApiResult<Json<EntryDto>> {
    Ok(Json(s.entries.set_labels(&actor, id, b.label_ids).await?))
}

#[derive(Deserialize)]
pub struct SearchParams {
    q: String,
    kind: Option<String>,
}

pub async fn search(
    State(s): State<AppState>,
    user: AuthUser,
    ApiQuery(p): ApiQuery<SearchParams>,
) -> ApiResult<Json<Vec<EntryDto>>> {
    Ok(Json(
        s.entries
            .search(user.id, &p.q, kind(p.kind.as_deref())?)
            .await?,
    ))
}

pub async fn list_labels(
    State(s): State<AppState>,
    user: AuthUser,
) -> ApiResult<Json<Vec<LabelDto>>> {
    Ok(Json(s.entries.list_labels(user.id).await?))
}

#[derive(Deserialize)]
pub struct LabelBody {
    name: String,
}

pub async fn create_label(
    State(s): State<AppState>,
    actor: Actor,
    ApiJson(b): ApiJson<LabelBody>,
) -> ApiResult<impl IntoResponse> {
    Ok((
        StatusCode::CREATED,
        Json(s.entries.create_label(&actor, &b.name).await?),
    ))
}

pub async fn rename_label(
    State(s): State<AppState>,
    actor: Actor,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(b): ApiJson<LabelBody>,
) -> ApiResult<Json<LabelDto>> {
    Ok(Json(s.entries.rename_label(&actor, id, &b.name).await?))
}

pub async fn delete_label(
    State(s): State<AppState>,
    actor: Actor,
    ApiPath(id): ApiPath<Uuid>,
) -> ApiResult<StatusCode> {
    s.entries.delete_label(&actor, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
