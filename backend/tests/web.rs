//! Serving the built SPA: fallback routing, cache policy, security headers, compression.
mod common;

use axum::body::{Body, to_bytes};
use axum::http::{Request, header};
use notes_server::presentation::router;
use sqlx::PgPool;
use tower::ServiceExt;

#[sqlx::test]
async fn spa_static_files_headers_and_api_404(db: PgPool) {
    let t = common::app(db).await;
    let dir = std::env::temp_dir().join(format!("notes-web-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    let html = format!(
        "<!doctype html><title>Satria Notes</title>{}",
        "<p>x</p>".repeat(400)
    );
    std::fs::write(dir.join("index.html"), &html).unwrap();
    std::fs::write(dir.join("assets/app-abc123.js"), "console.log(1)").unwrap();
    let mut state = t.state.clone();
    state.static_dir = Some(dir.clone());
    let app = router(state);
    let get = |uri: &str, enc: Option<&str>| {
        let mut r = Request::get(uri);
        if let Some(e) = enc {
            r = r.header(header::ACCEPT_ENCODING, e);
        }
        app.clone().oneshot(r.body(Body::empty()).unwrap())
    };

    let res = get("/", None).await.unwrap();
    assert_eq!(res.status(), 200);
    let h = res.headers().clone();
    assert_eq!(h[header::CACHE_CONTROL], "no-cache");
    let csp = h[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
    assert!(
        csp.contains("script-src 'self' 'wasm-unsafe-eval';")
            && csp.contains("frame-ancestors 'none'")
    );
    assert_eq!(h[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(
        h["strict-transport-security"],
        "max-age=31536000; includeSubDomains"
    );

    // Client-side routes get index.html.
    let deep = get("/label/123?note=abc", None).await.unwrap();
    assert_eq!(deep.status(), 200);
    let body = to_bytes(deep.into_body(), 1 << 20).await.unwrap();
    assert!(String::from_utf8_lossy(&body).contains("Satria Notes"));

    let asset = get("/assets/app-abc123.js", None).await.unwrap();
    assert_eq!(
        asset.headers()[header::CACHE_CONTROL],
        "public, max-age=31536000, immutable"
    );

    // Unknown API paths stay JSON 404s.
    let api = get("/api/v1/does-not-exist", None).await.unwrap();
    assert_eq!(api.status(), 404);
    assert_eq!(
        api.headers()[header::CONTENT_TYPE],
        "application/problem+json"
    );

    let br = get("/", Some("br")).await.unwrap();
    assert_eq!(br.headers()[header::CONTENT_ENCODING], "br");

    // Media needs a session (E2EE: ciphertext only for its owner), never the SPA fallback.
    let media = get(
        "/api/v1/media/00000000-0000-0000-0000-000000000000/thumb",
        None,
    )
    .await
    .unwrap();
    assert_eq!(media.status(), 401);
    let _ = std::fs::remove_dir_all(dir);
}
