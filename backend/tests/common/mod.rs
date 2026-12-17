//! Shared harness: real Postgres (`#[sqlx::test]` pool) + real Redis (`REDIS_URL`) with a
//! random key prefix per test, and an in-memory outbox instead of SMTP.
#![allow(dead_code)]

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use base64::{Engine, engine::general_purpose::STANDARD};
use notes_server::config::Config;
use notes_server::domain::DomainError;
use notes_server::domain::KdfParams;
use notes_server::domain::auth::Mailer;
use notes_server::infrastructure::captcha::solve;
use notes_server::infrastructure::client_kdf::derive_auth_key;
use notes_server::presentation::{AppState, router};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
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

pub fn b64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

/// Stand-in for the client's Argon2id+HKDF output: any 32 bytes work, the server only hashes it.
pub fn auth_key(password: &str) -> String {
    b64(&Sha256::digest(password.as_bytes()))
}

/// Shape-valid wrapped keys (the server cannot and does not open them).
pub fn fake_keys(tag: u8) -> Value {
    json!({
        "wrapped_key": b64(&[tag; 93]),
        "recovery_wrapped_key": b64(&[tag + 1; 93]),
        "key_check": b64(&[tag + 2; 32]),
    })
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

    /// Registers like the web client would: derived auth key + wrapped keys (opaque here).
    pub async fn register(&self, email: &str, password: &str) -> Res {
        let captcha = self.captcha().await;
        self.call(
            Method::POST,
            "/api/v1/auth/register",
            &[],
            Some(json!({
                "name": "Test",
                "email": email,
                "auth_key": auth_key(password),
                "kdf": {"salt": b64(&[3; 16]), "m": 65536, "t": 3, "p": 1},
                "keys": fake_keys(1),
                "captcha": captcha,
            })),
        )
        .await
    }

    pub async fn login(&self, email: &str, password: &str) -> Res {
        let captcha = self.captcha().await;
        self.call(
            Method::POST,
            "/api/v1/auth/login",
            &[],
            Some(json!({"email": email, "auth_key": auth_key(password), "captcha": captcha})),
        )
        .await
    }

    /// Logs in an account seeded server-side: fetch its KDF, derive exactly like the browser.
    pub async fn login_seeded(&self, email: &str, password: &str) -> Res {
        let kdf = self
            .call(
                Method::POST,
                "/api/v1/auth/prelogin",
                &[],
                Some(json!({"email": email})),
            )
            .await
            .body;
        let params = KdfParams {
            salt: STANDARD.decode(kdf["salt"].as_str().unwrap()).unwrap(),
            m: kdf["m"].as_i64().unwrap() as i32,
            t: kdf["t"].as_i64().unwrap() as i32,
            p: kdf["p"].as_i64().unwrap() as i32,
        };
        let key = derive_auth_key(password, &params).unwrap();
        let captcha = self.captcha().await;
        self.call(
            Method::POST,
            "/api/v1/auth/login",
            &[],
            Some(json!({"email": email, "auth_key": b64(&key), "captcha": captcha})),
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
