//! Shared harness: real Postgres (`#[sqlx::test]` pool) + real Redis (`REDIS_URL`) with a
//! random key prefix per test, and an in-memory outbox instead of SMTP.
#![allow(dead_code)]

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use notes_server::config::Config;
use notes_server::domain::DomainError;
use notes_server::domain::auth::Mailer;
use notes_server::infrastructure::captcha::solve;
use notes_server::presentation::{AppState, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use zeroize::Zeroizing;

#[derive(Default)]
pub struct Outbox(pub Mutex<Vec<(String, String)>>);

#[async_trait]
impl Mailer for Outbox {
    async fn send(&self, to: &str, _subject: &str, body: &str) -> Result<(), DomainError> {
        self.0.lock().unwrap().push((to.into(), body.into()));
        Ok(())
    }
}

pub struct TestApp {
    pub router: Router,
    pub state: AppState,
    pub outbox: Arc<Outbox>,
    pub prefix: String,
}

pub fn test_config() -> Config {
    Config {
        port: 0,
        database_url: String::new(),
        redis_url: std::env::var("REDIS_URL").expect("REDIS_URL must point at a test Redis/Valkey"),
        master_key: Zeroizing::new([7; 32]),
        jwt_secret: Zeroizing::new("test-jwt-secret-that-is-long-enough-123".into()),
        public_url: "https://notes.test".into(),
        trust_proxy: false,
        allow_registration: true,
        admin_seed: None,
        smtp: None,
        static_dir: None,
        media_dir: std::env::temp_dir()
            .join(format!("notes-media-{}", uuid::Uuid::now_v7()))
            .to_string_lossy()
            .into_owned(),
    }
}

pub async fn app(db: PgPool) -> TestApp {
    app_with_prefix(db, format!("test:{}:", uuid::Uuid::now_v7())).await
}

/// Two `TestApp`s sharing a prefix behave like two server instances behind one Redis.
pub async fn app_with_prefix(db: PgPool, prefix: String) -> TestApp {
    let outbox = Arc::new(Outbox::default());
    let state = notes_server::wire(&test_config(), db, &prefix, Some(outbox.clone()))
        .await
        .unwrap();
    TestApp {
        router: router(state.clone()),
        state,
        outbox,
        prefix,
    }
}

pub struct Res {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Value,
}

impl Res {
    /// Value of the refresh cookie set by this response, if any.
    pub fn refresh_cookie(&self) -> Option<String> {
        self.headers
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|c| c.strip_prefix("notes_refresh="))
            .map(|c| c.split(';').next().unwrap_or_default().to_owned())
    }
}

impl TestApp {
    pub async fn call(
        &self,
        method: Method,
        uri: &str,
        headers: &[(&str, &str)],
        body: Option<Value>,
    ) -> Res {
        let mut req = Request::builder().method(method).uri(uri);
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let req = match body {
            Some(b) => req
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(b.to_string())),
            None => req.body(Body::empty()),
        }
        .unwrap();
        let res = self.router.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let bytes = to_bytes(res.into_body(), 1 << 20).await.unwrap();
        let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        Res {
            status,
            headers,
            body,
        }
    }

    pub async fn call_raw(
        &self,
        method: Method,
        uri: &str,
        headers: &[(&str, &str)],
        content_type: &str,
        body: Vec<u8>,
    ) -> (StatusCode, HeaderMap, Vec<u8>) {
        let mut req = Request::builder().method(method).uri(uri);
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let req = req
            .header(header::CONTENT_TYPE, content_type)
            .body(Body::from(body))
            .unwrap();
        let res = self.router.clone().oneshot(req).await.unwrap();
        let (status, headers) = (res.status(), res.headers().clone());
        let bytes = to_bytes(res.into_body(), 64 << 20).await.unwrap();
        (status, headers, bytes.to_vec())
    }

    /// Fetches and solves a CAPTCHA like the browser widget would.
    pub async fn captcha(&self) -> String {
        let res = self.call(Method::GET, "/api/v1/captcha", &[], None).await;
        assert_eq!(res.status, 200);
        solve(&res.body).expect("captcha solvable")
    }

    pub async fn register(&self, email: &str, password: &str) -> Res {
        let captcha = self.captcha().await;
        self.call(
            Method::POST,
            "/api/v1/auth/register",
            &[],
            Some(json!({"name": "Test", "email": email, "password": password, "captcha": captcha})),
        )
        .await
    }

    pub async fn login(&self, email: &str, password: &str) -> Res {
        let captcha = self.captcha().await;
        self.call(
            Method::POST,
            "/api/v1/auth/login",
            &[],
            Some(json!({"email": email, "password": password, "captcha": captcha})),
        )
        .await
    }

    pub async fn get_auth(&self, uri: &str, access_token: &str) -> Res {
        let bearer = format!("Bearer {access_token}");
        self.call(Method::GET, uri, &[("authorization", &bearer)], None)
            .await
    }

    pub async fn refresh_with_cookie(&self, cookie: &str) -> Res {
        let c = format!("notes_refresh={cookie}");
        self.call(
            Method::POST,
            "/api/v1/auth/refresh",
            &[("cookie", &c)],
            None,
        )
        .await
    }
}
