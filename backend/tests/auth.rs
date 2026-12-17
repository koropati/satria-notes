//! Auth flow end to end over HTTP: Postgres + Redis + real Argon2/JWT/ALTCHA.
mod common;

use axum::http::{Method, header};
use common::{Res, TestApp, app, auth_key, b64, fake_keys};

async fn register_raw(t: &TestApp, kdf: serde_json::Value, auth: String) -> Res {
    let captcha = t.captcha().await;
    t.call(
        Method::POST,
        "/api/v1/auth/register",
        &[],
        Some(
            json!({"name": "W", "email": "w@x.com", "auth_key": auth, "kdf": kdf,
                    "keys": fake_keys(1), "captcha": captcha}),
        ),
    )
    .await
}

async fn reset_with(t: &TestApp, check: String, token: &str) -> Res {
    t.call(
        Method::POST,
        "/api/v1/auth/reset",
        &[],
        Some(json!({
            "token": token,
            "auth_key": auth_key("brand-new-pass"),
            "kdf": {"salt": b64(&[9; 16]), "m": 65536, "t": 3, "p": 1},
            "wrapped_key": b64(&[7; 93]),
            "key_check": check,
        })),
    )
    .await
}
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::PgPool;

#[sqlx::test]
async fn register_me_refresh_logout(db: PgPool) {
    let t = app(db).await;
    let res = t.register("Ana@Example.com", "password123").await;
    assert_eq!(res.status, 201, "{}", res.body);
    assert_eq!(res.body["user"]["email"], "ana@example.com");
    assert!(
        res.body.get("refresh_token").is_none(),
        "web clients get the cookie only"
    );
    let set_cookie = res
        .headers
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap();
    for attr in ["HttpOnly", "SameSite=Strict", "Secure", "Path=/api/v1/auth"] {
        assert!(set_cookie.contains(attr), "{set_cookie} lacks {attr}");
    }
    let access = res.body["access_token"].as_str().unwrap().to_owned();
    let cookie1 = res.refresh_cookie().unwrap();

    let me = t.get_auth("/api/v1/me", &access).await;
    assert_eq!(me.status, 200);
    assert_eq!(me.body["role"], "user");
    assert_eq!(
        t.call(Method::GET, "/api/v1/me", &[], None).await.status,
        401
    );
    assert_eq!(t.get_auth("/api/v1/me", "garbage").await.status, 401);

    let r = t.refresh_with_cookie(&cookie1).await;
    assert_eq!(r.status, 200);
    let cookie2 = r.refresh_cookie().unwrap();
    assert_ne!(cookie1, cookie2, "rotated");
    // Replaying the old token inside the grace window: rejected, family kept.
    assert_eq!(t.refresh_with_cookie(&cookie1).await.status, 401);
    let r = t.refresh_with_cookie(&cookie2).await;
    assert_eq!(r.status, 200, "family survives a grace-window replay");
    let cookie3 = r.refresh_cookie().unwrap();

    let c = format!("notes_refresh={cookie3}");
    let out = t
        .call(Method::POST, "/api/v1/auth/logout", &[("cookie", &c)], None)
        .await;
    assert_eq!(out.status, 204);
    assert!(
        out.headers
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("Max-Age=0")
    );
    assert_eq!(t.refresh_with_cookie(&cookie3).await.status, 401);
}

#[sqlx::test]
async fn native_clients_get_refresh_token_in_body(db: PgPool) {
    let t = app(db).await;
    t.register("n@x.com", "password123").await;
    let captcha = t.captcha().await;
    let res = t
        .call(
            Method::POST,
            "/api/v1/auth/login",
            &[("x-client", "native")],
            Some(json!({"email": "n@x.com", "auth_key": auth_key("password123"), "captcha": captcha})),
        )
        .await;
    assert_eq!(res.status, 200);
    assert!(res.headers.get(header::SET_COOKIE).is_none());
    let rt = res.body["refresh_token"].as_str().unwrap();
    let r = t
        .call(
            Method::POST,
            "/api/v1/auth/refresh",
            &[("x-client", "native")],
            Some(json!({"refresh_token": rt})),
        )
        .await;
    assert_eq!(r.status, 200);
    assert_ne!(r.body["refresh_token"].as_str().unwrap(), rt);
}

#[sqlx::test]
async fn refresh_token_theft_revokes_family(db: PgPool) {
    let t = app(db).await;
    let cookie1 = t
        .register("r@x.com", "password123")
        .await
        .refresh_cookie()
        .unwrap();
    let cookie2 = t
        .refresh_with_cookie(&cookie1)
        .await
        .refresh_cookie()
        .unwrap();

    // Pretend the rotation happened long ago so the replay is outside the grace window.
    let key = format!(
        "{}rtu:{}",
        t.prefix,
        hex::encode(Sha256::digest(cookie1.as_bytes()))
    );
    let mut con = redis::Client::open(common::test_config().redis_url)
        .unwrap()
        .get_multiplexed_async_connection()
        .await
        .unwrap();
    let v: String = redis::cmd("GET")
        .arg(&key)
        .query_async(&mut con)
        .await
        .unwrap();
    let family = v.split(':').next().unwrap().to_owned();
    let _: () = redis::cmd("SET")
        .arg(&key)
        .arg(format!("{family}:0"))
        .query_async(&mut con)
        .await
        .unwrap();

    assert_eq!(t.refresh_with_cookie(&cookie1).await.status, 401);
    assert_eq!(
        t.refresh_with_cookie(&cookie2).await.status,
        401,
        "whole family revoked"
    );
}

#[sqlx::test]
async fn captcha_is_required_and_single_use(db: PgPool) {
    let t = app(db).await;
    t.register("c@x.com", "password123").await;
    let login = |captcha: String| {
        t.call(
            Method::POST,
            "/api/v1/auth/login",
            &[],
            Some(json!({"email": "c@x.com", "auth_key": auth_key("password123"), "captcha": captcha})),
        )
    };
    let bad = login("bm90IGEgcGF5bG9hZA==".into()).await;
    assert_eq!(bad.status, 400);
    assert_eq!(
        bad.headers[header::CONTENT_TYPE],
        "application/problem+json"
    );
    let captcha = t.captcha().await;
    assert_eq!(login(captcha.clone()).await.status, 200);
    assert_eq!(login(captcha).await.status, 400, "replayed solution");
}

#[sqlx::test]
async fn wrong_password_and_login_rate_limit(db: PgPool) {
    let t = app(db).await;
    t.register("l@x.com", "password123").await;
    assert_eq!(t.login("l@x.com", "wrong-password").await.status, 401);
    assert_eq!(t.login("nobody@x.com", "password123").await.status, 401);
    // 5 attempts per email per 15 min; the limit applies before CAPTCHA work.
    for _ in 0..4 {
        let r = t
            .call(
                Method::POST,
                "/api/v1/auth/login",
                &[],
                Some(json!({"email": "L@x.com", "auth_key": auth_key("x"), "captcha": "x"})),
            )
            .await;
        assert_eq!(r.status, 400);
    }
    let r = t
        .call(
            Method::POST,
            "/api/v1/auth/login",
            &[],
            Some(json!({"email": "l@x.com", "auth_key": auth_key("x"), "captcha": "x"})),
        )
        .await;
    assert_eq!(r.status, 429);
    assert!(r.headers.contains_key(header::RETRY_AFTER));
}

#[sqlx::test]
async fn validation_and_duplicates(db: PgPool) {
    let t = app(db).await;
    assert_eq!(t.register("not-an-email", "password123").await.status, 422);
    assert_eq!(t.register("v@x.com", "password123").await.status, 201);
    assert_eq!(t.register("V@x.com", "password123").await.status, 409);
    let weak = json!({"salt": b64(&[1; 16]), "m": 1024, "t": 1, "p": 1});
    assert_eq!(
        register_raw(&t, weak, auth_key("p")).await.status,
        422,
        "KDF cannot be weakened"
    );
    let ok_kdf = json!({"salt": b64(&[1; 16]), "m": 65536, "t": 3, "p": 1});
    assert_eq!(
        register_raw(&t, ok_kdf, b64(&[1; 8])).await.status,
        422,
        "auth_key must be 32 bytes"
    );
    let r = t
        .call(
            Method::POST,
            "/api/v1/auth/login",
            &[],
            Some(json!({"email": 1})),
        )
        .await;
    assert_eq!(r.status, 422, "malformed JSON body is a problem response");
}

#[sqlx::test]
async fn rbac_admin_routes(db: PgPool) {
    let t = app(db).await;
    assert!(
        t.state
            .auth
            .seed_admin("Root", "root@x.com", "admin-pass-1")
            .await
            .unwrap()
    );
    let user = t.register("u@x.com", "password123").await;
    let user_token = user.body["access_token"].as_str().unwrap();
    let admin = t.login_seeded("root@x.com", "admin-pass-1").await;
    assert_eq!(
        admin.body["user"]["has_keys"], false,
        "keys are set up in the browser"
    );
    assert_eq!(admin.body["user"]["role"], "admin");
    let admin_token = admin.body["access_token"].as_str().unwrap();

    assert_eq!(
        t.call(Method::GET, "/api/v1/admin/metrics", &[], None)
            .await
            .status,
        401
    );
    assert_eq!(
        t.get_auth("/api/v1/admin/metrics", user_token).await.status,
        403
    );
    let m = t.get_auth("/api/v1/admin/metrics", admin_token).await;
    assert_eq!(m.status, 200);
    assert_eq!(m.body["users"]["total"], 2);
}

#[sqlx::test]
async fn forgot_and_reset_password_revokes_sessions(db: PgPool) {
    let t = app(db).await;
    let reg = t.register("f@x.com", "password123").await;
    let old_access = reg.body["access_token"].as_str().unwrap().to_owned();
    let old_cookie = reg.refresh_cookie().unwrap();

    let captcha = t.captcha().await;
    let unknown = t
        .call(
            Method::POST,
            "/api/v1/auth/forgot",
            &[],
            Some(json!({"email": "ghost@x.com", "captcha": captcha})),
        )
        .await;
    assert_eq!(unknown.status, 202, "same answer for unknown accounts");
    let captcha = t.captcha().await;
    let res = t
        .call(
            Method::POST,
            "/api/v1/auth/forgot",
            &[],
            Some(json!({"email": "F@x.com", "captcha": captcha})),
        )
        .await;
    assert_eq!(res.status, 202);

    let mut mail = None;
    for _ in 0..50 {
        if let Some(m) = t.outbox.0.lock().unwrap().first().cloned() {
            mail = Some(m);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let (to, body) = mail.expect("reset email sent");
    assert_eq!(to, "f@x.com");
    assert_eq!(
        t.outbox.0.lock().unwrap().len(),
        1,
        "nothing sent for the unknown email"
    );
    let token = body
        .split("token=")
        .nth(1)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .to_owned();

    // Revocation granularity is one second (JWT `iat`).
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    let info = t
        .call(
            Method::POST,
            "/api/v1/auth/reset/info",
            &[],
            Some(json!({"token": token})),
        )
        .await;
    assert_eq!(info.status, 200);
    assert_eq!(info.body["recovery_wrapped_key"], b64(&[2; 93]));
    let check = info.body["key_check"].as_str().unwrap().to_owned();
    let wrong = reset_with(&t, b64(&[0; 32]), &token).await;
    assert_eq!(wrong.status, 422, "wrong recovery key");
    assert_eq!(
        reset_with(&t, check.clone(), &token).await.status,
        204,
        "link survived the typo"
    );
    assert_eq!(
        reset_with(&t, check, &token).await.status,
        422,
        "single use"
    );

    assert_eq!(
        t.get_auth("/api/v1/me", &old_access).await.status,
        401,
        "old access token revoked"
    );
    assert_eq!(
        t.refresh_with_cookie(&old_cookie).await.status,
        401,
        "old sessions revoked"
    );
    assert_eq!(t.login("f@x.com", "password123").await.status, 401);
    let back = t.login("f@x.com", "brand-new-pass").await;
    assert_eq!(back.status, 200);
    assert_eq!(
        back.body["wrapped_key"],
        b64(&[7; 93]),
        "same content key, new wrap"
    );
}
