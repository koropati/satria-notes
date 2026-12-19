//! Encrypted uploads (opaque to the server), owner-only downloads, cleanup, and the stateless
//! SSRF-guarded link preview.
mod common;

use axum::http::Method;
use common::{TestApp, app};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

fn multipart(fields: &[(&str, &[u8])]) -> (String, Vec<u8>) {
    let boundary = "----notes-test-boundary";
    let mut body = Vec::new();
    for (name, value) in fields {
        let filename = if matches!(*name, "original" | "thumb") {
            "; filename=\"blob\""
        } else {
            ""
        };
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"{filename}\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(value);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

async fn login(t: &TestApp, email: &str) -> String {
    let r = t.register(email, "password123").await;
    format!("Bearer {}", r.body["access_token"].as_str().unwrap())
}

async fn entry(t: &TestApp, bearer: &str) -> String {
    let body =
        json!({"id": Uuid::now_v7(), "kind": "note", "title_enc": "AQ==", "body_enc": "Ag=="});
    let r = t
        .call(
            Method::POST,
            "/api/v1/entries",
            &[("authorization", bearer)],
            Some(body),
        )
        .await;
    r.body["id"].as_str().unwrap().to_owned()
}

/// "Ciphertext" = any bytes; the server must store and return them untouched.
fn sealed(tag: u8, len: usize) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(31) ^ tag).collect()
}

async fn upload(t: &TestApp, bearer: &str, entry: &str, id: Uuid, original: &[u8]) -> (u16, Value) {
    let id = id.to_string();
    let (ct, body) = multipart(&[
        ("id", id.as_bytes()),
        ("entry_id", entry.as_bytes()),
        ("mime", b"image/jpeg"),
        ("width", b"1600"),
        ("height", b"900"),
        ("caption_enc", &sealed(9, 40)),
        ("original", original),
        ("thumb", &sealed(2, 512)),
    ]);
    let (status, _, bytes) = t
        .call_raw(
            Method::POST,
            "/api/v1/media",
            &[("authorization", bearer)],
            &ct,
            body,
        )
        .await;
    (
        status.as_u16(),
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn download(t: &TestApp, bearer: &str, id: &str, variant: &str) -> (u16, Vec<u8>) {
    let uri = format!("/api/v1/media/{id}/{variant}");
    let headers: Vec<(&str, &str)> = if bearer.is_empty() {
        vec![]
    } else {
        vec![("authorization", bearer)]
    };
    let (s, _, b) = t
        .call_raw(Method::GET, &uri, &headers, "text/plain", vec![])
        .await;
    (s.as_u16(), b)
}

#[sqlx::test]
async fn opaque_upload_and_owner_only_download(db: PgPool) {
    let t = app(db).await;
    let alice = login(&t, "a@x.com").await;
    let bob = login(&t, "b@x.com").await;
    let e = entry(&t, &alice).await;
    let original = sealed(1, 200_000);
    let id = Uuid::now_v7();
    let (status, m) = upload(&t, &alice, &e, id, &original).await;
    assert_eq!(status, 201, "{m}");
    assert_eq!(
        (m["width"].as_i64(), m["size_bytes"].as_i64()),
        (Some(1600), Some(200_000))
    );
    let id = id.to_string();

    assert_eq!(
        download(&t, &alice, &id, "original").await,
        (200, original.clone())
    );
    assert_eq!(
        download(&t, &alice, &id, "thumb").await,
        (200, sealed(2, 512))
    );
    assert_eq!(
        download(&t, &bob, &id, "original").await.0,
        404,
        "other users"
    );
    assert_eq!(download(&t, "", &id, "original").await.0, 401, "no session");
    assert_eq!(download(&t, &alice, &id, "raw").await.0, 404);

    // A repeated id is refused and never overwrites the stored file.
    let (status, _) = upload(&t, &alice, &e, id.parse().unwrap(), &sealed(7, 10)).await;
    assert_eq!(status, 409);
    assert_eq!(download(&t, &alice, &id, "original").await.1, original);

    let listed = t
        .call(
            Method::GET,
            &format!("/api/v1/entries/{e}/media"),
            &[("authorization", &alice)],
            None,
        )
        .await;
    assert_eq!(listed.body.as_array().unwrap().len(), 1);
}

#[sqlx::test]
async fn upload_validation_ownership_and_delete(db: PgPool) {
    let t = app(db).await;
    let alice = login(&t, "a@x.com").await;
    let bob = login(&t, "b@x.com").await;
    let e = entry(&t, &alice).await;

    let (ct, body) = multipart(&[
        ("id", Uuid::now_v7().to_string().as_bytes()),
        ("entry_id", e.as_bytes()),
        ("mime", b"image/svg+xml"),
        ("width", b"1"),
        ("height", b"1"),
        ("original", b"x"),
        ("thumb", b"x"),
    ]);
    let (s, _, _) = t
        .call_raw(
            Method::POST,
            "/api/v1/media",
            &[("authorization", &alice)],
            &ct,
            body,
        )
        .await;
    assert_eq!(s, 422, "only raster image types");
    let (ct, body) = multipart(&[
        ("id", Uuid::now_v7().to_string().as_bytes()),
        ("mime", b"image/png"),
    ]);
    let (s, _, _) = t
        .call_raw(
            Method::POST,
            "/api/v1/media",
            &[("authorization", &alice)],
            &ct,
            body,
        )
        .await;
    assert_eq!(s, 422, "missing fields");
    assert_eq!(
        upload(&t, &bob, &e, Uuid::now_v7(), b"x").await.0,
        404,
        "not bob's entry"
    );

    let id = Uuid::now_v7();
    upload(&t, &alice, &e, id, b"secret").await;
    let uri = format!("/api/v1/media/{id}");
    assert_eq!(
        t.call(Method::DELETE, &uri, &[("authorization", &bob)], None)
            .await
            .status,
        404
    );
    let r = t
        .call(
            Method::PATCH,
            &uri,
            &[("authorization", &alice)],
            Some(json!({"caption_enc": "AQID"})),
        )
        .await;
    assert_eq!(r.body["caption_enc"], "AQID");
    assert_eq!(
        t.call(Method::DELETE, &uri, &[("authorization", &alice)], None)
            .await
            .status,
        204
    );
    assert_eq!(download(&t, &alice, &id.to_string(), "thumb").await.0, 404);
}

#[sqlx::test]
async fn purged_entries_leave_no_files_after_gc(db: PgPool) {
    let t = app(db).await;
    let alice = login(&t, "a@x.com").await;
    let e = entry(&t, &alice).await;
    upload(&t, &alice, &e, Uuid::now_v7(), &sealed(1, 64)).await;
    assert_eq!(t.state.media.blobs.list().await.unwrap().len(), 2);

    let auth = [("authorization", alice.as_str())];
    t.call(Method::DELETE, &format!("/api/v1/entries/{e}"), &auth, None)
        .await;
    t.call(
        Method::DELETE,
        &format!("/api/v1/entries/{e}/purge"),
        &auth,
        None,
    )
    .await;
    let report = t
        .state
        .media
        .gc_older_than(time::Duration::ZERO)
        .await
        .unwrap();
    assert_eq!(report.blobs, 2);
    assert!(t.state.media.blobs.list().await.unwrap().is_empty());
}

#[sqlx::test]
async fn link_preview_refuses_internal_urls_and_stores_nothing(db: PgPool) {
    let t = app(db).await;
    let alice = login(&t, "a@x.com").await;
    // A real server on loopback: the preview must refuse instead of fetching it.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let app = axum::Router::new().route(
            "/",
            axum::routing::get(|| async { "<title>internal secret</title>" }),
        );
        axum::serve(listener, app).await.unwrap();
    });

    let auth = [("authorization", alice.as_str())];
    for url in [
        "file:///etc/passwd".to_owned(),
        format!("http://127.0.0.1:{port}/"),
        "http://localhost/".into(),
        "http://169.254.169.254/latest/meta-data".into(),
    ] {
        let r = t
            .call(
                Method::POST,
                "/api/v1/link-preview",
                &auth,
                Some(json!({"url": url})),
            )
            .await;
        assert_eq!(r.status, 422, "{url}: {}", r.body);
        assert!(!r.body.to_string().contains("internal secret"));
        assert!(
            !r.body.to_string().contains("127.0.0.1"),
            "URL not echoed into errors"
        );
    }
    let unauth = t
        .call(
            Method::POST,
            "/api/v1/link-preview",
            &[],
            Some(json!({"url": "https://example.com"})),
        )
        .await;
    assert_eq!(unauth.status, 401);
    let (tables,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM information_schema.tables WHERE table_name = 'link_previews'",
    )
    .fetch_one(&t.state.db)
    .await
    .unwrap();
    assert_eq!(tables, 0, "no server-side table for URLs");
}
