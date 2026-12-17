//! Serving the built SPA and the HTTP hardening shared by every response.
use std::path::Path;

use axum::Router;
use axum::extract::Request;
use axum::http::{HeaderName, HeaderValue, header};
use axum::middleware::{self, Next};
use axum::response::Response;
use tower_http::compression::CompressionLayer;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;

/// `dir` holds the Vite build; unknown paths get `index.html` so client-side routes work.
pub fn spa(router: Router, dir: &Path) -> Router {
    let index = dir.join("index.html");
    router.fallback_service(ServeDir::new(dir).fallback(ServeFile::new(index)))
}

/// Hashed bundles never change → cache for a year; HTML and the service worker → always
/// revalidate so a release is picked up on the next load.
async fn cache_control(req: Request, next: Next) -> Response {
    let immutable = req.uri().path().starts_with("/assets/");
    let mut res = next.run(req).await;
    if res.headers().contains_key(header::CACHE_CONTROL) || !res.status().is_success() {
        return res;
    }
    let is_html = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/html") || v.contains("javascript"));
    let value = if immutable {
        Some("public, max-age=31536000, immutable")
    } else if is_html {
        Some("no-cache")
    } else {
        None
    };
    if let Some(v) = value {
        res.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static(v));
    }
    res
}

fn csp(public_url: &str) -> String {
    // Same-origin WebSocket is covered by 'self' in modern browsers; the explicit ws(s) origin
    // keeps older WebKit (iOS PWA) working.
    let ws = public_url
        .trim_end_matches('/')
        .replacen("https://", "wss://", 1)
        .replacen("http://", "ws://", 1);
    format!(
        // 'wasm-unsafe-eval' lets the browser compile Argon2id (WebAssembly) for E2EE key
        // derivation; it does not allow JavaScript eval.
        "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; \
         img-src 'self' data: blob:; font-src 'self'; connect-src 'self' {ws}; \
         worker-src 'self' blob:; manifest-src 'self'; object-src 'none'; base-uri 'self'; \
         form-action 'self'; frame-ancestors 'none'"
    )
}

/// Security headers (only where a handler has not set its own, e.g. media's sandbox CSP),
/// caching policy and br/gzip compression.
pub fn harden(router: Router, public_url: &str) -> Router {
    let mut headers: Vec<(HeaderName, String)> = vec![
        (header::CONTENT_SECURITY_POLICY, csp(public_url)),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".into()),
        (header::X_FRAME_OPTIONS, "DENY".into()),
        (header::REFERRER_POLICY, "no-referrer".into()),
        (
            HeaderName::from_static("permissions-policy"),
            "camera=(), microphone=(), geolocation=(), payment=(), usb=()".into(),
        ),
        (
            HeaderName::from_static("cross-origin-opener-policy"),
            "same-origin".into(),
        ),
    ];
    if public_url.starts_with("https://") {
        headers.push((
            header::STRICT_TRANSPORT_SECURITY,
            "max-age=31536000; includeSubDomains".into(),
        ));
    }
    let mut router = router
        .layer(middleware::from_fn(cache_control))
        .layer(CompressionLayer::new());
    for (name, value) in headers {
        if let Ok(v) = HeaderValue::from_str(&value) {
            router = router.layer(SetResponseHeaderLayer::if_not_present(name, v));
        }
    }
    router
}

#[cfg(test)]
mod tests {
    use super::csp;

    #[test]
    fn csp_allows_own_websocket_only() {
        let c = csp("https://notes.example.com/");
        assert!(c.contains("connect-src 'self' wss://notes.example.com;"));
        assert!(
            c.contains("script-src 'self' 'wasm-unsafe-eval';"),
            "no inline scripts or JS eval"
        );
        assert!(c.contains("frame-ancestors 'none'"));
    }
}
