//! Own profile (name/email, encrypted photo), password change keeping this device signed in,
//! and admin invitations activated through the reset link.
mod common;

use std::time::Duration;

use axum::http::Method;
use common::{TestApp, app, auth_key, b64, fake_keys};
use serde_json::json;
use sqlx::PgPool;

async fn bearer(t: &TestApp, email: &str) -> String {
    let r = t.register(email, "password123").await;
    assert_eq!(r.status, 201, "{}", r.body);
    format!("Bearer {}", r.body["access_token"].as_str().unwrap())
}

async fn send(
    t: &TestApp,
    m: Method,
    uri: &str,
    who: &str,
    body: serde_json::Value,
) -> common::Res {
    t.call(m, uri, &[("authorization", who)], Some(body)).await
}

#[sqlx::test]
async fn edit_name_and_email(db: PgPool) {
    let t = app(db).await;
    let me = bearer(&t, "p@x.com").await;
    bearer(&t, "taken@x.com").await;

    let r = send(
        &t,
        Method::PATCH,
        "/api/v1/me",
        &me,
        json!({"name": "  Dewa  ", "email": "p@x.com"}),
    )
    .await;
    assert_eq!(
        (r.status.as_u16(), r.body["name"].as_str()),
        (200, Some("Dewa"))
    );
    let r = send(
        &t,
        Method::PATCH,
        "/api/v1/me",
        &me,
        json!({"name": "Dewa", "email": "new@x.com"}),
    )
    .await;
    assert_eq!(r.status, 422, "email change needs the current password");
    let r = send(
        &t,
        Method::PATCH,
        "/api/v1/me",
        &me,
        json!({"name": "Dewa", "email": "new@x.com", "current_auth_key": auth_key("nope")}),
    )
    .await;
    assert_eq!(r.status, 401);
    let r = send(&t, Method::PATCH, "/api/v1/me", &me, json!({"name": "Dewa", "email": "Taken@x.com", "current_auth_key": auth_key("password123")})).await;
    assert_eq!(r.status, 409);
    let r = send(
        &t,
        Method::PATCH,
        "/api/v1/me",
        &me,
        json!({"name": "Dewa", "email": "New@x.com", "current_auth_key": auth_key("password123")}),
    )
    .await;
    assert_eq!(
        (r.status.as_u16(), r.body["email"].as_str()),
        (200, Some("new@x.com"))
    );
    assert_eq!(t.login("new@x.com", "password123").await.status, 200);
    assert_eq!(
        send(
            &t,
            Method::PATCH,
            "/api/v1/me",
            &me,
            json!({"name": "", "email": "new@x.com"})
        )
        .await
        .status,
        422
    );
}

#[sqlx::test]
async fn change_password_keeps_this_device_only(db: PgPool) {
    let t = app(db).await;
    let reg = t.register("c@x.com", "password123").await;
    let old = format!("Bearer {}", reg.body["access_token"].as_str().unwrap());
    let old_cookie = reg.refresh_cookie().unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;

    let r = t
        .call(
            Method::POST,
            "/api/v1/me/password",
            &[("authorization", &old)],
            Some(json!({
                "current_auth_key": auth_key("password123"),
                "auth_key": auth_key("password456"),
                "kdf": {"salt": b64(&[5; 16]), "m": 65536, "t": 3, "p": 1},
                "wrapped_key": b64(&[8; 93]),
            })),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["wrapped_key"], b64(&[8; 93]));
    let new = r.body["access_token"].as_str().unwrap().to_owned();
    let new_cookie = r.refresh_cookie().expect("fresh refresh cookie");

    assert_eq!(t.get_auth("/api/v1/me", &new).await.status, 200);
    assert_eq!(
        t.call(Method::GET, "/api/v1/me", &[("authorization", &old)], None)
            .await
            .status,
        401
    );
    assert_eq!(t.refresh_with_cookie(&old_cookie).await.status, 401);
    assert_eq!(t.refresh_with_cookie(&new_cookie).await.status, 200);
    assert_eq!(t.login("c@x.com", "password456").await.status, 200);
}

#[sqlx::test]
async fn avatar_round_trip_limits_and_gc(db: PgPool) {
    let t = app(db).await;
    let me = bearer(&t, "a@x.com").await;
    let other = bearer(&t, "b@x.com").await;
    let auth = [("authorization", me.as_str())];
    let put = |bytes: Vec<u8>| {
        t.call_raw(
            Method::PUT,
            "/api/v1/me/avatar",
            &auth,
            "application/octet-stream",
            bytes,
        )
    };

    let (s, _, _) = t
        .call_raw(
            Method::GET,
            "/api/v1/me/avatar",
            &auth,
            "text/plain",
            vec![],
        )
        .await;
    assert_eq!(s, 404);
    let (s, _, body) = put(vec![1; 1000]).await;
    assert_eq!(s, 200);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&body).unwrap()["avatar_version"],
        1
    );
    let (s, _, body) = put(vec![2; 2000]).await;
    assert_eq!(s, 200);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&body).unwrap()["avatar_version"],
        2
    );
    assert_eq!(put(vec![3; 600 * 1024]).await.0, 413, "too large");
    assert_eq!(put(vec![]).await.0, 422);

    t.state
        .media
        .gc_older_than(time::Duration::ZERO)
        .await
        .unwrap();
    let (s, _, got) = t
        .call_raw(
            Method::GET,
            "/api/v1/me/avatar",
            &auth,
            "text/plain",
            vec![],
        )
        .await;
    assert_eq!(
        (s.as_u16(), got),
        (200, vec![2; 2000]),
        "GC keeps live avatars"
    );
    assert_eq!(
        t.call(Method::GET, "/api/v1/me", &auth, None).await.body["avatar_version"],
        2
    );

    let (s, _, _) = t
        .call_raw(
            Method::GET,
            "/api/v1/me/avatar",
            &[("authorization", &other)],
            "text/plain",
            vec![],
        )
        .await;
    assert_eq!(s, 404, "each user only sees their own photo");

    assert_eq!(
        t.call(Method::DELETE, "/api/v1/me/avatar", &auth, None)
            .await
            .status,
        204
    );
    assert!(t.call(Method::GET, "/api/v1/me", &auth, None).await.body["avatar_version"].is_null());
    assert_eq!(
        t.call_raw(
            Method::GET,
            "/api/v1/me/avatar",
            &auth,
            "text/plain",
            vec![]
        )
        .await
        .0,
        404
    );
}

#[sqlx::test]
async fn admin_invite_is_activated_by_link(db: PgPool) {
    let t = app(db).await;
    t.state
        .auth
        .seed_admin("Root", "root@x.com", "admin-pass-1")
        .await
        .unwrap();
    let r = t.login_seeded("root@x.com", "admin-pass-1").await;
    let admin = format!("Bearer {}", r.body["access_token"].as_str().unwrap());
    let user = bearer(&t, "u@x.com").await;

    assert_eq!(
        send(
            &t,
            Method::POST,
            "/api/v1/admin/users/invite",
            &user,
            json!({"name": "W", "email": "w@x.com"})
        )
        .await
        .status,
        403
    );
    let r = send(
        &t,
        Method::POST,
        "/api/v1/admin/users/invite",
        &admin,
        json!({"name": "Wife", "email": "W@x.com"}),
    )
    .await;
    assert_eq!(r.status, 201, "{}", r.body);
    assert_eq!(r.body["user"]["email"], "w@x.com");
    assert_eq!(r.body["user"]["role"], "user");
    assert_eq!(r.body["user"]["activated"], false);
    let link = r.body["activation_link"].as_str().unwrap();
    assert!(link.starts_with("https://notes.test/reset-password?token="));
    let token = link.split("token=").nth(1).unwrap();
    assert_eq!(
        send(
            &t,
            Method::POST,
            "/api/v1/admin/users/invite",
            &admin,
            json!({"name": "X", "email": "w@x.com"})
        )
        .await
        .status,
        409
    );
    assert_eq!(
        t.login("w@x.com", "anything-1").await.status,
        401,
        "no usable password yet"
    );

    let info = t
        .call(
            Method::POST,
            "/api/v1/auth/reset/info",
            &[],
            Some(json!({"token": token})),
        )
        .await;
    assert_eq!(info.status, 200);
    assert!(
        info.body["recovery_wrapped_key"].is_null(),
        "setup, not recovery"
    );
    let r = t
        .call(
            Method::POST,
            "/api/v1/auth/reset",
            &[],
            Some(json!({
                "token": token,
                "auth_key": auth_key("wife-pass-1"),
                "kdf": {"salt": b64(&[4; 16]), "m": 65536, "t": 3, "p": 1},
                "new_keys": fake_keys(30),
            })),
        )
        .await;
    assert_eq!(r.status, 204, "{}", r.body);
    let r = t.login("w@x.com", "wife-pass-1").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.body["wrapped_key"], b64(&[30; 93]));

    let list = t
        .call(
            Method::GET,
            "/api/v1/admin/users?q=w%40x",
            &[("authorization", &admin)],
            None,
        )
        .await;
    assert_eq!(list.body["items"][0]["activated"], true);
}
