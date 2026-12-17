//! Admin API: RBAC, user search/filter/pagination, suspend/role changes revoking sessions,
//! last-admin protection (including a concurrent race), reset links, deletion, metrics.
mod common;

use std::time::Duration;

use axum::http::Method;
use common::{Res, TestApp, app};
use notes_server::domain::{DomainError, Role};
use serde_json::{Value, json};
use sqlx::PgPool;

async fn token(t: &TestApp, email: &str, password: &str) -> String {
    let r = t.login(email, password).await;
    assert_eq!(r.status, 200, "{}", r.body);
    format!("Bearer {}", r.body["access_token"].as_str().unwrap())
}

async fn setup(t: &TestApp) -> String {
    assert!(
        t.state
            .auth
            .seed_admin("Root", "root@x.com", "admin-pass-1")
            .await
            .unwrap()
    );
    let r = t.login_seeded("root@x.com", "admin-pass-1").await;
    assert_eq!(r.status, 200, "{}", r.body);
    format!("Bearer {}", r.body["access_token"].as_str().unwrap())
}

async fn as_admin(
    t: &TestApp,
    bearer: &str,
    method: Method,
    uri: &str,
    body: Option<Value>,
) -> Res {
    t.call(method, uri, &[("authorization", bearer)], body)
        .await
}

fn emails(v: &Value) -> Vec<String> {
    v["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u["email"].as_str().unwrap().to_owned())
        .collect()
}

#[sqlx::test]
async fn non_admins_are_forbidden(db: PgPool) {
    let t = app(db).await;
    setup(&t).await;
    let user = t.register("u@x.com", "password123").await;
    let bearer = format!("Bearer {}", user.body["access_token"].as_str().unwrap());
    let id = user.body["user"]["id"].as_str().unwrap();
    for (m, uri) in [
        (Method::GET, "/api/v1/admin/users".to_owned()),
        (Method::GET, "/api/v1/admin/metrics".to_owned()),
        (Method::PATCH, format!("/api/v1/admin/users/{id}")),
        (Method::DELETE, format!("/api/v1/admin/users/{id}")),
        (
            Method::POST,
            format!("/api/v1/admin/users/{id}/reset-password"),
        ),
    ] {
        let r = as_admin(&t, &bearer, m.clone(), &uri, Some(json!({"role": "admin"}))).await;
        assert_eq!(r.status, 403, "{m} {uri}");
    }
}

#[sqlx::test]
async fn list_search_filter_and_paginate(db: PgPool) {
    let t = app(db).await;
    let admin = setup(&t).await;
    for e in ["budi@x.com", "sari@x.com", "made_ayu@x.com", "wayan@x.com"] {
        t.register(e, "password123").await;
    }
    let p1 = as_admin(&t, &admin, Method::GET, "/api/v1/admin/users?limit=2", None).await;
    assert_eq!(
        emails(&p1.body),
        ["wayan@x.com", "made_ayu@x.com"],
        "newest first"
    );
    let c = p1.body["next_cursor"].as_str().unwrap();
    let p2 = as_admin(
        &t,
        &admin,
        Method::GET,
        &format!("/api/v1/admin/users?limit=2&cursor={c}"),
        None,
    )
    .await;
    assert_eq!(emails(&p2.body), ["sari@x.com", "budi@x.com"]);
    let c = p2.body["next_cursor"].as_str().unwrap();
    let p3 = as_admin(
        &t,
        &admin,
        Method::GET,
        &format!("/api/v1/admin/users?limit=2&cursor={c}"),
        None,
    )
    .await;
    assert_eq!(emails(&p3.body), ["root@x.com"]);
    assert!(p3.body["next_cursor"].is_null());

    let q = |s: &str| format!("/api/v1/admin/users?{s}");
    assert_eq!(
        emails(
            &as_admin(&t, &admin, Method::GET, &q("q=BUD"), None)
                .await
                .body
        ),
        ["budi@x.com"]
    );
    assert_eq!(
        emails(
            &as_admin(&t, &admin, Method::GET, &q("q=e_a"), None)
                .await
                .body
        ),
        ["made_ayu@x.com"],
        "_ is literal"
    );
    assert!(
        emails(
            &as_admin(&t, &admin, Method::GET, &q("q=%25"), None)
                .await
                .body
        )
        .is_empty(),
        "% is literal"
    );
    assert_eq!(
        emails(
            &as_admin(&t, &admin, Method::GET, &q("role=admin"), None)
                .await
                .body
        ),
        ["root@x.com"]
    );
    assert_eq!(
        as_admin(&t, &admin, Method::GET, &q("role=god"), None)
            .await
            .status,
        422
    );
    let u = &as_admin(&t, &admin, Method::GET, &q("q=sari"), None)
        .await
        .body["items"][0];
    assert_eq!(
        (
            u["role"].as_str(),
            u["status"].as_str(),
            u["storage_bytes"].as_i64()
        ),
        (Some("user"), Some("active"), Some(0))
    );
    assert!(u.get("password_hash").is_none() && u.get("key_salt").is_none());
}

#[sqlx::test]
async fn suspension_revokes_sessions_and_blocks_login(db: PgPool) {
    let t = app(db).await;
    let admin = setup(&t).await;
    let reg = t.register("s@x.com", "password123").await;
    let id = reg.body["user"]["id"].as_str().unwrap().to_owned();
    let user_token = reg.body["access_token"].as_str().unwrap().to_owned();
    let cookie = reg.refresh_cookie().unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await; // revocation granularity: 1 s

    let r = as_admin(
        &t,
        &admin,
        Method::PATCH,
        &format!("/api/v1/admin/users/{id}"),
        Some(json!({"status": "suspended"})),
    )
    .await;
    assert_eq!(r.status, 200);
    assert_eq!(r.body["status"], "suspended");
    assert_eq!(
        t.get_auth("/api/v1/me", &user_token).await.status,
        401,
        "access token revoked at once"
    );
    assert_eq!(t.refresh_with_cookie(&cookie).await.status, 401);
    assert_eq!(t.login("s@x.com", "password123").await.status, 403);
    let filtered = as_admin(
        &t,
        &admin,
        Method::GET,
        "/api/v1/admin/users?status=suspended",
        None,
    )
    .await;
    assert_eq!(emails(&filtered.body), ["s@x.com"]);

    as_admin(
        &t,
        &admin,
        Method::PATCH,
        &format!("/api/v1/admin/users/{id}"),
        Some(json!({"status": "active"})),
    )
    .await;
    assert_eq!(t.login("s@x.com", "password123").await.status, 200);
}

#[sqlx::test]
async fn roles_self_protection_and_last_admin(db: PgPool) {
    let t = app(db).await;
    let root = setup(&t).await;
    let root_id = t
        .get_auth("/api/v1/me", root.trim_start_matches("Bearer "))
        .await
        .body["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let reg = t.register("p@x.com", "password123").await;
    let pid = reg.body["user"]["id"].as_str().unwrap().to_owned();

    let me = as_admin(
        &t,
        &root,
        Method::PATCH,
        &format!("/api/v1/admin/users/{root_id}"),
        Some(json!({"role": "user"})),
    )
    .await;
    assert_eq!(me.status, 403, "no self-demotion");
    let empty = as_admin(
        &t,
        &root,
        Method::PATCH,
        &format!("/api/v1/admin/users/{pid}"),
        Some(json!({})),
    )
    .await;
    assert_eq!(empty.status, 422);
    let promoted = as_admin(
        &t,
        &root,
        Method::PATCH,
        &format!("/api/v1/admin/users/{pid}"),
        Some(json!({"role": "admin"})),
    )
    .await;
    assert_eq!(promoted.body["role"], "admin");
    let second = token(&t, "p@x.com", "password123").await;

    // Repository-level guard: the only active admin can never be demoted.
    let only = sqlx::query_scalar::<_, uuid::Uuid>("SELECT id FROM users WHERE email = 'p@x.com'")
        .fetch_one(&t.state.db)
        .await
        .unwrap();
    sqlx::query("UPDATE users SET role = 'user' WHERE email = 'root@x.com'")
        .execute(&t.state.db)
        .await
        .unwrap();
    let err = t
        .state
        .admin
        .users
        .update_guarded(only, Some(Role::User), None)
        .await
        .unwrap_err();
    assert!(matches!(err, DomainError::Conflict(_)));
    assert!(matches!(
        t.state.admin.users.delete_guarded(only).await.unwrap_err(),
        DomainError::Conflict(_)
    ));
    sqlx::query("UPDATE users SET role = 'admin' WHERE email = 'root@x.com'")
        .execute(&t.state.db)
        .await
        .unwrap();

    // Two admins demoting each other at the same instant: at most one can win.
    let (uri_p, uri_root) = (
        format!("/api/v1/admin/users/{pid}"),
        format!("/api/v1/admin/users/{root_id}"),
    );
    let (a, b) = tokio::join!(
        as_admin(
            &t,
            &root,
            Method::PATCH,
            &uri_p,
            Some(json!({"role": "user"}))
        ),
        as_admin(
            &t,
            &second,
            Method::PATCH,
            &uri_root,
            Some(json!({"role": "user"}))
        ),
    );
    assert!(
        !(a.status == 200 && b.status == 200),
        "both demotions succeeded: {} {}",
        a.status,
        b.status
    );
    let (admins,): (i64,) =
        sqlx::query_as("SELECT count(*) FROM users WHERE role = 'admin' AND status = 'active'")
            .fetch_one(&t.state.db)
            .await
            .unwrap();
    assert_eq!(admins, 1);
}

#[sqlx::test]
async fn reset_link_and_delete(db: PgPool) {
    let t = app(db).await;
    let admin = setup(&t).await;
    let root_id = t
        .get_auth("/api/v1/me", admin.trim_start_matches("Bearer "))
        .await
        .body["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let reg = t.register("d@x.com", "password123").await;
    let id = reg.body["user"]["id"].as_str().unwrap().to_owned();
    let bearer = format!("Bearer {}", reg.body["access_token"].as_str().unwrap());
    t.call(
        Method::POST,
        "/api/v1/entries",
        &[("authorization", &bearer)],
        Some(json!({"kind": "note", "title": "x"})),
    )
    .await;

    let r = as_admin(
        &t,
        &admin,
        Method::POST,
        &format!("/api/v1/admin/users/{id}/reset-password"),
        None,
    )
    .await;
    assert_eq!(r.status, 202);
    for _ in 0..50 {
        if !t.outbox.0.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(t.outbox.0.lock().unwrap()[0].0, "d@x.com");

    assert_eq!(
        as_admin(
            &t,
            &admin,
            Method::DELETE,
            &format!("/api/v1/admin/users/{root_id}"),
            None
        )
        .await
        .status,
        403
    );
    assert_eq!(
        as_admin(
            &t,
            &admin,
            Method::DELETE,
            &format!("/api/v1/admin/users/{id}"),
            None
        )
        .await
        .status,
        204
    );
    assert_eq!(
        as_admin(
            &t,
            &admin,
            Method::DELETE,
            &format!("/api/v1/admin/users/{id}"),
            None
        )
        .await
        .status,
        404
    );
    let (left,): (i64,) = sqlx::query_as("SELECT count(*) FROM entries")
        .fetch_one(&t.state.db)
        .await
        .unwrap();
    assert_eq!(left, 0, "user data deleted with the account");
    assert_eq!(t.login("d@x.com", "password123").await.status, 401);
    let gone = as_admin(
        &t,
        &admin,
        Method::POST,
        &format!("/api/v1/admin/users/{id}/reset-password"),
        None,
    )
    .await;
    assert_eq!(gone.status, 404);
}

#[sqlx::test]
async fn metrics_report_counts_and_health(db: PgPool) {
    let t = app(db).await;
    let admin = setup(&t).await;
    t.register("m@x.com", "password123").await;
    let m = as_admin(&t, &admin, Method::GET, "/api/v1/admin/metrics", None).await;
    assert_eq!(m.status, 200);
    assert_eq!(
        m.body["users"],
        json!({"total": 2, "active": 2, "suspended": 0, "admins": 1})
    );
    assert_eq!(m.body["entries_total"], 0);
    assert_eq!(m.body["health"]["database"]["ok"], true);
    assert_eq!(m.body["health"]["redis"]["ok"], true);
    assert!(m.body["version"].is_string());
}
