//! Reminders: set/clear/list, firing exactly once (and again after re-arming), push
//! subscriptions restricted to real push services.
mod common;

use axum::http::Method;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use common::{TestApp, app, b64};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

async fn bearer(t: &TestApp, email: &str) -> String {
    let r = t.register(email, "password123").await;
    assert_eq!(r.status, 201, "{}", r.body);
    format!("Bearer {}", r.body["access_token"].as_str().unwrap())
}

async fn req(t: &TestApp, who: &str, m: Method, uri: &str, body: Option<Value>) -> common::Res {
    t.call(m, uri, &[("authorization", who)], body).await
}

fn note(reminder_at: Option<&str>) -> Value {
    json!({
        "id": Uuid::now_v7(), "kind": "note", "title_enc": b64(b"t"), "body_enc": b64(b"b"),
        "reminder_at": reminder_at,
    })
}

fn titles(v: &Value) -> Vec<String> {
    v["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["id"].as_str().unwrap().to_owned())
        .collect()
}

#[sqlx::test]
async fn set_list_clear_and_fire_once(db: PgPool) {
    let t = app(db).await;
    let me = bearer(&t, "r@x.com").await;
    let future = req(
        &t,
        &me,
        Method::POST,
        "/api/v1/entries",
        Some(note(Some("2099-01-02T03:04:05Z"))),
    )
    .await;
    assert_eq!(future.status, 201, "{}", future.body);
    assert_eq!(future.body["reminder_at"], "2099-01-02T03:04:05Z");
    let past = req(&t, &me, Method::POST, "/api/v1/entries", Some(note(None)))
        .await
        .body;
    let plain = req(&t, &me, Method::POST, "/api/v1/entries", Some(note(None)))
        .await
        .body;
    let pid = past["id"].as_str().unwrap();

    let r = req(
        &t,
        &me,
        Method::PATCH,
        &format!("/api/v1/entries/{pid}"),
        Some(json!({"reminder_at": "2020-01-01T00:00:00+07:00"})),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["reminder_at"], "2019-12-31T17:00:00Z");

    let list = req(&t, &me, Method::GET, "/api/v1/entries?view=reminders", None).await;
    let ids = titles(&list.body);
    assert_eq!(ids.len(), 2);
    assert!(!ids.contains(&plain["id"].as_str().unwrap().to_owned()));

    assert_eq!(
        t.state.reminders.tick().await.unwrap(),
        1,
        "only the due one"
    );
    assert_eq!(t.state.reminders.tick().await.unwrap(), 0, "never twice");

    // An unrelated edit keeps it fired; a new time re-arms it.
    req(
        &t,
        &me,
        Method::PATCH,
        &format!("/api/v1/entries/{pid}"),
        Some(json!({"pinned": true})),
    )
    .await;
    assert_eq!(t.state.reminders.tick().await.unwrap(), 0);
    req(
        &t,
        &me,
        Method::PATCH,
        &format!("/api/v1/entries/{pid}"),
        Some(json!({"reminder_at": "2021-01-01T00:00:00Z"})),
    )
    .await;
    assert_eq!(t.state.reminders.tick().await.unwrap(), 1);

    // Trashed entries do not fire.
    req(
        &t,
        &me,
        Method::PATCH,
        &format!("/api/v1/entries/{pid}"),
        Some(json!({"reminder_at": "2022-01-01T00:00:00Z"})),
    )
    .await;
    req(
        &t,
        &me,
        Method::DELETE,
        &format!("/api/v1/entries/{pid}"),
        None,
    )
    .await;
    assert_eq!(t.state.reminders.tick().await.unwrap(), 0);

    let fid = future.body["id"].as_str().unwrap();
    let r = req(
        &t,
        &me,
        Method::PATCH,
        &format!("/api/v1/entries/{fid}"),
        Some(json!({"reminder_at": null})),
    )
    .await;
    assert!(r.body["reminder_at"].is_null());
    let r = req(
        &t,
        &me,
        Method::PATCH,
        &format!("/api/v1/entries/{fid}"),
        Some(json!({"reminder_at": "1900-01-01T00:00:00Z"})),
    )
    .await;
    assert_eq!(r.status, 422);
    let list = req(&t, &me, Method::GET, "/api/v1/entries?view=reminders", None).await;
    assert!(titles(&list.body).is_empty());
}

#[sqlx::test]
async fn push_subscriptions_only_for_push_services(db: PgPool) {
    let t = app(db).await;
    let me = bearer(&t, "p@x.com").await;
    let key = req(&t, &me, Method::GET, "/api/v1/push/key", None).await;
    let raw = URL_SAFE_NO_PAD
        .decode(key.body["key"].as_str().unwrap())
        .unwrap();
    assert_eq!((raw.len(), raw[0]), (65, 4), "uncompressed P-256 point");

    let mut p256dh = vec![4u8];
    p256dh.extend([7u8; 64]);
    let sub = |endpoint: &str| {
        json!({
            "endpoint": endpoint,
            "keys": {"p256dh": URL_SAFE_NO_PAD.encode(&p256dh), "auth": URL_SAFE_NO_PAD.encode([1u8; 16])},
        })
    };
    let post = |b| req(&t, &me, Method::POST, "/api/v1/push/subscriptions", Some(b));
    assert_eq!(post(sub("https://169.254.169.254/x")).await.status, 422);
    assert_eq!(
        post(sub("https://fcm.googleapis.com.evil.com/x"))
            .await
            .status,
        422
    );
    assert_eq!(
        post(sub("https://fcm.googleapis.com/fcm/send/abc"))
            .await
            .status,
        204
    );
    assert_eq!(
        post(sub("https://fcm.googleapis.com/fcm/send/abc"))
            .await
            .status,
        204,
        "idempotent"
    );
    let n: (i64,) = sqlx::query_as("SELECT count(*) FROM push_subscriptions")
        .fetch_one(&t.state.db)
        .await
        .unwrap();
    assert_eq!(n.0, 1);
    let r = req(
        &t,
        &me,
        Method::DELETE,
        "/api/v1/push/subscriptions",
        Some(json!({"endpoint": "https://fcm.googleapis.com/fcm/send/abc"})),
    )
    .await;
    assert_eq!(r.status, 204);
    assert_eq!(
        t.call(Method::GET, "/api/v1/push/key", &[], None)
            .await
            .status,
        401
    );
}
