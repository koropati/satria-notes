//! Uploads, signed serving, encryption at rest, cleanup and link previews.
mod common;

use std::io::Cursor;

use axum::http::Method;
use common::{TestApp, app};
use serde_json::{Value, json};
use sqlx::PgPool;

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbImage::from_fn(w, h, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, 90])
    });
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

fn multipart(fields: &[(&str, &[u8])]) -> (String, Vec<u8>) {
    let boundary = "----notes-test-boundary";
    let mut body = Vec::new();
    for (name, value) in fields {
        let filename = if *name == "file" {
            "; filename=\"x.png\""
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

async fn note(t: &TestApp, bearer: &str) -> String {
    let r = t
        .call(
            Method::POST,
            "/api/v1/entries",
            &[("authorization", bearer)],
            Some(json!({"kind": "note", "title": "foto"})),
        )
        .await;
    r.body["id"].as_str().unwrap().to_owned()
}

async fn upload(t: &TestApp, bearer: &str, fields: &[(&str, &[u8])]) -> (u16, Value) {
    let (ct, body) = multipart(fields);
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

async fn get(t: &TestApp, uri: &str) -> (u16, Option<String>, Vec<u8>) {
    let (s, h, b) = t
        .call_raw(Method::GET, uri, &[], "text/plain", vec![])
        .await;
    let ct = h
        .get("content-type")
        .map(|v| v.to_str().unwrap().to_owned());
    (s.as_u16(), ct, b)
}

#[sqlx::test]
async fn upload_serve_and_encryption_at_rest(db: PgPool) {
    let t = app(db).await;
    let alice = login(&t, "a@x.com").await;
    let entry = note(&t, &alice).await;
    let original = png(1600, 900);
    let (status, m) = upload(
        &t,
        &alice,
        &[
            ("entry_id", entry.as_bytes()),
            ("caption", b"Pantai Kuta"),
            ("file", &original),
        ],
    )
    .await;
    assert_eq!(status, 201, "{m}");
    assert_eq!(
        (
            m["mime"].as_str(),
            m["width"].as_i64(),
            m["height"].as_i64()
        ),
        (Some("image/png"), Some(1600), Some(900))
    );
    assert_eq!(m["caption"], "Pantai Kuta");

    let (s, ct, thumb) = get(&t, m["thumb_url"].as_str().unwrap()).await;
    assert_eq!((s, ct.as_deref()), (200, Some("image/webp")));
    let decoded = image::load_from_memory(&thumb).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (480, 270));
    let (s, ct, bytes) = get(&t, m["url"].as_str().unwrap()).await;
    assert_eq!((s, ct.as_deref()), (200, Some("image/png")));
    assert_eq!(bytes, original, "original returned byte-for-byte");

    // On disk the file is ciphertext, not a PNG.
    let key = sqlx::query_scalar::<_, String>("SELECT storage_key FROM media WHERE id = $1::uuid")
        .bind(m["id"].as_str().unwrap())
        .fetch_one(&t.state.db)
        .await
        .unwrap();
    let stored = t.state.media.blobs.get(&key).await.unwrap().unwrap();
    assert!(!stored.starts_with(b"\x89PNG"), "blob must be encrypted");
    assert_ne!(stored.len(), original.len());

    // Tampered or expired signatures are refused.
    let url = m["url"].as_str().unwrap();
    let tampered = format!("{}0", &url[..url.len() - 1]);
    assert_eq!(get(&t, &tampered).await.0, 403);
    let expired = format!(
        "/api/v1/media/{}/original?exp=1000&sig=00",
        m["id"].as_str().unwrap()
    );
    assert_eq!(get(&t, &expired).await.0, 403);
    let other_variant = url.replace("/original?", "/thumb?");
    assert_eq!(
        get(&t, &other_variant).await.0,
        403,
        "signature is bound to the variant"
    );

    let listed = t
        .call(
            Method::GET,
            &format!("/api/v1/entries/{entry}/media"),
            &[("authorization", &alice)],
            None,
        )
        .await;
    assert_eq!(listed.body.as_array().unwrap().len(), 1);
}

#[sqlx::test]
async fn upload_validation_and_ownership(db: PgPool) {
    let t = app(db).await;
    let alice = login(&t, "a@x.com").await;
    let bob = login(&t, "b@x.com").await;
    let entry = note(&t, &alice).await;
    let img = png(32, 32);

    assert_eq!(
        upload(
            &t,
            &alice,
            &[
                ("entry_id", entry.as_bytes()),
                ("file", b"<svg onload=alert(1)>")
            ]
        )
        .await
        .0,
        422
    );
    assert_eq!(
        upload(&t, &alice, &[("file", &img)]).await.0,
        422,
        "entry_id required"
    );
    assert_eq!(
        upload(&t, &bob, &[("entry_id", entry.as_bytes()), ("file", &img)])
            .await
            .0,
        404,
        "not bob's entry"
    );
    assert_eq!(
        upload(
            &t,
            "Bearer nope",
            &[("entry_id", entry.as_bytes()), ("file", &img)]
        )
        .await
        .0,
        401
    );

    let (_, m) = upload(
        &t,
        &alice,
        &[("entry_id", entry.as_bytes()), ("file", &img)],
    )
    .await;
    let id = m["id"].as_str().unwrap();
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
            Some(json!({"caption": "baru"})),
        )
        .await;
    assert_eq!(r.body["caption"], "baru");
    assert_eq!(
        t.call(Method::DELETE, &uri, &[("authorization", &alice)], None)
            .await
            .status,
        204
    );
    assert_eq!(
        get(&t, m["thumb_url"].as_str().unwrap()).await.0,
        404,
        "gone after delete"
    );
}

#[sqlx::test]
async fn purged_entries_leave_no_files_after_gc(db: PgPool) {
    let t = app(db).await;
    let alice = login(&t, "a@x.com").await;
    let entry = note(&t, &alice).await;
    upload(
        &t,
        &alice,
        &[("entry_id", entry.as_bytes()), ("file", &png(64, 64))],
    )
    .await;
    assert_eq!(t.state.media.blobs.list().await.unwrap().len(), 2);

    t.call(
        Method::DELETE,
        &format!("/api/v1/entries/{entry}"),
        &[("authorization", &alice)],
        None,
    )
    .await;
    t.call(
        Method::DELETE,
        &format!("/api/v1/entries/{entry}/purge"),
        &[("authorization", &alice)],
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
async fn link_previews_refuse_internal_urls(db: PgPool) {
    let t = app(db).await;
    let alice = login(&t, "a@x.com").await;
    let entry = note(&t, &alice).await;
    // A real server on loopback: the preview must fail instead of fetching it.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let app = axum::Router::new().route(
            "/",
            axum::routing::get(|| async { "<title>internal secret</title>" }),
        );
        axum::serve(listener, app).await.unwrap();
    });

    let uri = format!("/api/v1/entries/{entry}/links");
    let bad = t
        .call(
            Method::POST,
            &uri,
            &[("authorization", &alice)],
            Some(json!({"url": "file:///etc/passwd"})),
        )
        .await;
    assert_eq!(bad.status, 422);
    for url in [
        format!("http://127.0.0.1:{port}/"),
        "http://localhost/".into(),
        "http://169.254.169.254/latest/meta-data".into(),
    ] {
        let r = t
            .call(
                Method::POST,
                &uri,
                &[("authorization", &alice)],
                Some(json!({"url": url})),
            )
            .await;
        assert_eq!(r.status, 202);
        assert_eq!(r.body["status"], "pending");
    }
    let mut links = Value::Null;
    for _ in 0..100 {
        links = t
            .call(Method::GET, &uri, &[("authorization", &alice)], None)
            .await
            .body;
        if links
            .as_array()
            .unwrap()
            .iter()
            .all(|l| l["status"] != "pending")
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    for l in links.as_array().unwrap() {
        assert_eq!(l["status"], "failed", "{l}");
        assert!(l["title"].is_null(), "nothing fetched from {}", l["url"]);
    }
    let id = links[0]["id"].as_str().unwrap();
    let del = t
        .call(
            Method::DELETE,
            &format!("/api/v1/links/{id}"),
            &[("authorization", &alice)],
            None,
        )
        .await;
    assert_eq!(del.status, 204);
    assert_eq!(
        t.call(Method::GET, &uri, &[("authorization", &alice)], None)
            .await
            .body
            .as_array()
            .unwrap()
            .len(),
        2
    );
}
