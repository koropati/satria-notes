//! Runs against a real Postgres: `#[sqlx::test]` creates a throwaway database per test from
//! `DATABASE_URL` and applies `migrations/` first.
mod common;

use axum::http::Method;
use sqlx::PgPool;
use uuid::Uuid;

async fn insert_user(db: &PgPool, email: &str) -> Result<Uuid, sqlx::Error> {
    let id = Uuid::now_v7();
    sqlx::query("INSERT INTO users (id, email, name, password_hash, kdf_salt) VALUES ($1, $2, 'T', 'x', $3)")
        .bind(id)
        .bind(email)
        .bind(vec![0u8; 16])
        .execute(db)
        .await?;
    Ok(id)
}

#[sqlx::test]
async fn constraints_hold(db: PgPool) {
    assert!(
        insert_user(&db, "Upper@Example.com").await.is_err(),
        "email must be stored lowercase"
    );
    let uid = insert_user(&db, "a@example.com").await.unwrap();
    assert!(
        insert_user(&db, "a@example.com").await.is_err(),
        "email unique"
    );
    let half_keys = sqlx::query("UPDATE users SET wrapped_key = '\\x01' WHERE id = $1")
        .bind(uid)
        .execute(&db)
        .await;
    assert!(
        half_keys.is_err(),
        "wrapped/recovery/check keys are set together or not at all"
    );

    let entry = |kind: &'static str, date: Option<&'static str>| {
        sqlx::query(
            "INSERT INTO entries (id, user_id, kind, title_enc, body_enc, entry_date)
             VALUES ($1, $2, $3::entry_kind, '\\x00', '\\x00', $4::date)",
        )
        .bind(Uuid::now_v7())
        .bind(uid)
        .bind(kind)
        .bind(date)
        .execute(&db)
    };
    assert!(entry("note", None).await.is_ok());
    assert!(entry("diary", Some("2026-12-15")).await.is_ok());
    assert!(entry("diary", None).await.is_err(), "diary needs a date");
    assert!(
        entry("note", Some("2026-12-15")).await.is_err(),
        "notes have no date"
    );
}

#[sqlx::test]
async fn deleting_a_user_cascades(db: PgPool) {
    let uid = insert_user(&db, "b@example.com").await.unwrap();
    let eid = Uuid::now_v7();
    sqlx::query("INSERT INTO entries (id, user_id, kind, title_enc, body_enc) VALUES ($1, $2, 'note', '\\x00', '\\x00')")
        .bind(eid).bind(uid).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO search_tokens (user_id, token, entry_id) VALUES ($1, $2, $3)")
        .bind(uid)
        .bind(vec![1u8; 16])
        .bind(eid)
        .execute(&db)
        .await
        .unwrap();

    sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(uid)
        .execute(&db)
        .await
        .unwrap();
    let (left,): (i64,) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM entries) + (SELECT count(*) FROM search_tokens)",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(left, 0);
}

#[sqlx::test]
async fn readyz_reports_database(db: PgPool) {
    let t = common::app(db.clone()).await;
    assert_eq!(t.call(Method::GET, "/readyz", &[], None).await.status, 200);
    db.close().await;
    assert_eq!(t.call(Method::GET, "/readyz", &[], None).await.status, 503);
}
