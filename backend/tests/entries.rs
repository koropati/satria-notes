//! Notes/diary/labels/search over HTTP against real Postgres + Redis.
mod common;

use axum::http::Method;
use common::{Res, TestApp, app};
use serde_json::{Value, json};
use sqlx::PgPool;

struct User<'a> {
    t: &'a TestApp,
    bearer: String,
}

impl User<'_> {
    async fn req(&self, method: Method, uri: &str, body: Option<Value>) -> Res {
        self.t
            .call(method, uri, &[("authorization", &self.bearer)], body)
            .await
    }
    async fn search(&self, q: &str) -> Res {
        self.req(Method::GET, &format!("/api/v1/search?q={q}"), None)
            .await
    }
    async fn note(&self, body: Value) -> Value {
        let r = self.req(Method::POST, "/api/v1/entries", Some(body)).await;
        assert_eq!(r.status, 201, "{}", r.body);
        r.body
    }
}

async fn user<'a>(t: &'a TestApp, email: &str) -> User<'a> {
    let r = t.register(email, "password123").await;
    User {
        t,
        bearer: format!("Bearer {}", r.body["access_token"].as_str().unwrap()),
    }
}

fn titles(v: &Value) -> Vec<String> {
    let items = v.get("items").unwrap_or(v);
    items
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["title"].as_str().unwrap().to_owned())
        .collect()
}

#[sqlx::test]
async fn note_crud_versioning_and_ciphertext_at_rest(db: PgPool) {
    let t = app(db.clone()).await;
    let u = user(&t, "a@x.com").await;
    let n = u
        .note(json!({"kind": "note", "title": "Rahasia negara", "content": {"format": "markdown", "text": "kode **nuklir** 1234"}, "color": "teal"}))
        .await;
    let id = n["id"].as_str().unwrap();
    assert_eq!(n["version"], 1);
    assert_eq!(n["content"]["format"], "markdown");

    // Nothing readable reaches Postgres.
    let (title, body): (Vec<u8>, Vec<u8>) =
        sqlx::query_as("SELECT title_enc, body_enc FROM entries")
            .fetch_one(&db)
            .await
            .unwrap();
    for blob in [&title, &body] {
        let lossy = String::from_utf8_lossy(blob).to_lowercase();
        assert!(
            !lossy.contains("rahasia") && !lossy.contains("nuklir"),
            "plaintext leaked"
        );
    }

    let uri = format!("/api/v1/entries/{id}");
    let r = u
        .req(Method::PATCH, &uri, Some(json!({"title": "x"})))
        .await;
    assert_eq!(r.status, 422, "content edits need a version");
    let r = u
        .req(
            Method::PATCH,
            &uri,
            Some(json!({"version": 1, "title": "Rahasia umum"})),
        )
        .await;
    assert_eq!(r.status, 200);
    assert_eq!(r.body["version"], 2);
    let stale = u
        .req(
            Method::PATCH,
            &uri,
            Some(json!({"version": 1, "title": "lost update"})),
        )
        .await;
    assert_eq!(stale.status, 409);
    // Metadata-only changes apply on top of the latest version.
    let r = u
        .req(
            Method::PATCH,
            &uri,
            Some(json!({"pinned": true, "color": ""})),
        )
        .await;
    assert_eq!(
        (r.body["pinned"].as_bool(), r.body["color"].is_null()),
        (Some(true), true)
    );
    assert_eq!(
        u.req(Method::GET, &uri, None).await.body["title"],
        "Rahasia umum"
    );

    let bad = u
        .req(Method::PATCH, &uri, Some(json!({"color": "chartreuse"})))
        .await;
    assert_eq!(bad.status, 422);
    assert_eq!(
        u.req(Method::GET, "/api/v1/entries/not-a-uuid", None)
            .await
            .status,
        422
    );
}

#[sqlx::test]
async fn users_cannot_see_each_other(db: PgPool) {
    let t = app(db).await;
    let a = user(&t, "a@x.com").await;
    let b = user(&t, "b@x.com").await;
    let n = a
        .note(json!({"kind": "note", "title": "mine", "content": {"text": "kopi"}}))
        .await;
    let uri = format!("/api/v1/entries/{}", n["id"].as_str().unwrap());
    assert_eq!(b.req(Method::GET, &uri, None).await.status, 404);
    assert_eq!(
        b.req(Method::PATCH, &uri, Some(json!({"pinned": true})))
            .await
            .status,
        404
    );
    assert_eq!(b.req(Method::DELETE, &uri, None).await.status, 404);
    assert!(titles(&b.req(Method::GET, "/api/v1/entries", None).await.body).is_empty());
    assert!(titles(&b.req(Method::GET, "/api/v1/search?q=kopi", None).await.body).is_empty());
    assert_eq!(
        titles(&a.req(Method::GET, "/api/v1/search?q=kopi", None).await.body),
        ["mine"]
    );
}

#[sqlx::test]
async fn feed_order_pagination_archive_and_trash(db: PgPool) {
    let t = app(db).await;
    let u = user(&t, "p@x.com").await;
    let mut ids = vec![];
    for i in 0..5 {
        ids.push(
            u.note(json!({"kind": "note", "title": format!("n{i}")}))
                .await["id"]
                .as_str()
                .unwrap()
                .to_owned(),
        );
    }
    u.req(
        Method::PATCH,
        &format!("/api/v1/entries/{}", ids[0]),
        Some(json!({"pinned": true})),
    )
    .await;

    let p1 = u
        .req(Method::GET, "/api/v1/entries?limit=2", None)
        .await
        .body;
    assert_eq!(titles(&p1), ["n0", "n4"], "pinned first, then newest");
    let c = p1["next_cursor"].as_str().unwrap();
    let p2 = u
        .req(
            Method::GET,
            &format!("/api/v1/entries?limit=2&cursor={c}"),
            None,
        )
        .await
        .body;
    assert_eq!(titles(&p2), ["n3", "n2"]);
    let c = p2["next_cursor"].as_str().unwrap();
    let p3 = u
        .req(
            Method::GET,
            &format!("/api/v1/entries?limit=2&cursor={c}"),
            None,
        )
        .await
        .body;
    assert_eq!(titles(&p3), ["n1"]);
    assert!(p3["next_cursor"].is_null());
    assert_eq!(
        u.req(Method::GET, "/api/v1/entries?cursor=zzz", None)
            .await
            .status,
        422
    );

    u.req(
        Method::PATCH,
        &format!("/api/v1/entries/{}", ids[1]),
        Some(json!({"archived": true})),
    )
    .await;
    let trashed = u
        .req(Method::DELETE, &format!("/api/v1/entries/{}", ids[0]), None)
        .await
        .body;
    assert!(trashed["trashed_at"].is_string());
    assert_eq!(trashed["pinned"], false, "trashing unpins");
    let active = titles(&u.req(Method::GET, "/api/v1/entries", None).await.body);
    assert_eq!(active, ["n4", "n3", "n2"]);
    assert_eq!(
        titles(
            &u.req(Method::GET, "/api/v1/entries?view=archived", None)
                .await
                .body
        ),
        ["n1"]
    );
    assert_eq!(
        titles(
            &u.req(Method::GET, "/api/v1/entries?view=trash", None)
                .await
                .body
        ),
        ["n0"]
    );

    let edit = u
        .req(
            Method::PATCH,
            &format!("/api/v1/entries/{}", ids[0]),
            Some(json!({"pinned": true})),
        )
        .await;
    assert_eq!(edit.status, 422, "trashed entries are read-only");
    let purge_active = u
        .req(
            Method::DELETE,
            &format!("/api/v1/entries/{}/purge", ids[2]),
            None,
        )
        .await;
    assert_eq!(purge_active.status, 422, "only trash can be purged");
    u.req(
        Method::POST,
        &format!("/api/v1/entries/{}/restore", ids[0]),
        None,
    )
    .await;
    assert_eq!(
        titles(
            &u.req(Method::GET, "/api/v1/entries?view=trash", None)
                .await
                .body
        )
        .len(),
        0
    );

    u.req(Method::DELETE, &format!("/api/v1/entries/{}", ids[2]), None)
        .await;
    u.req(Method::DELETE, &format!("/api/v1/entries/{}", ids[3]), None)
        .await;
    let r = u
        .req(Method::POST, "/api/v1/entries/trash/empty", None)
        .await;
    assert_eq!(r.body["deleted"], 2);
    assert_eq!(
        u.req(Method::GET, &format!("/api/v1/entries/{}", ids[2]), None)
            .await
            .status,
        404
    );
}

#[sqlx::test]
async fn checklist_toggle(db: PgPool) {
    let t = app(db).await;
    let u = user(&t, "c@x.com").await;
    let n = u
        .note(json!({"kind": "note", "title": "Belanja", "content": {"format": "checklist", "items": [{"text": "telur"}, {"text": "susu"}]}}))
        .await;
    let item = n["content"]["items"][1]["id"].as_str().unwrap();
    assert_eq!(n["content"]["items"][1]["checked"], false);
    let uri = format!(
        "/api/v1/entries/{}/checklist/{item}/toggle",
        n["id"].as_str().unwrap()
    );
    let r = u.req(Method::POST, &uri, None).await;
    assert_eq!(r.body["content"]["items"][1]["checked"], true);
    assert_eq!(r.body["content"]["items"][0]["checked"], false);
    let r = u
        .req(Method::POST, &uri, Some(json!({"checked": true})))
        .await;
    assert_eq!(
        r.body["content"]["items"][1]["checked"], true,
        "explicit state is idempotent"
    );
    let missing = format!(
        "/api/v1/entries/{}/checklist/{}/toggle",
        n["id"].as_str().unwrap(),
        uuid::Uuid::now_v7()
    );
    assert_eq!(u.req(Method::POST, &missing, None).await.status, 404);
    // Checklist text is searchable.
    assert_eq!(
        titles(&u.req(Method::GET, "/api/v1/search?q=susu", None).await.body),
        ["Belanja"]
    );
}

#[sqlx::test]
async fn diary_range_and_validation(db: PgPool) {
    let t = app(db).await;
    let u = user(&t, "d@x.com").await;
    for (d, title) in [
        ("2026-12-01", "awal"),
        ("2026-12-14", "kemarin"),
        ("2026-12-15", "hari ini"),
        ("2027-01-02", "tahun baru"),
    ] {
        u.note(json!({"kind": "diary", "title": title, "entry_date": d, "content": {"format": "markdown", "text": "...", "mood": "happy"}})).await;
    }
    let r = u
        .req(
            Method::GET,
            "/api/v1/entries/diary?from=2026-12-01&to=2026-12-31",
            None,
        )
        .await;
    assert_eq!(titles(&r.body), ["hari ini", "kemarin", "awal"]);
    assert_eq!(r.body[0]["entry_date"], "2026-12-15");
    assert_eq!(r.body[0]["content"]["mood"], "happy");

    let bad = u
        .req(
            Method::POST,
            "/api/v1/entries",
            Some(json!({"kind": "diary", "title": "no date"})),
        )
        .await;
    assert_eq!(bad.status, 422);
    let bad = u
        .req(
            Method::GET,
            "/api/v1/entries/diary?from=2026-12-31&to=2026-12-01",
            None,
        )
        .await;
    assert_eq!(bad.status, 422);
    let notes_only = u.req(Method::GET, "/api/v1/entries?kind=note", None).await;
    assert!(titles(&notes_only.body).is_empty());
}

#[sqlx::test]
async fn labels_and_search(db: PgPool) {
    let t = app(db).await;
    let u = user(&t, "l@x.com").await;
    let work = u
        .req(
            Method::POST,
            "/api/v1/labels",
            Some(json!({"name": "Pekerjaan"})),
        )
        .await;
    assert_eq!(work.status, 201);
    let work_id = work.body["id"].as_str().unwrap().to_owned();
    let dup = u
        .req(
            Method::POST,
            "/api/v1/labels",
            Some(json!({"name": " pekerjaan "})),
        )
        .await;
    assert_eq!(dup.status, 409, "names are unique case-insensitively");

    let a = u.note(json!({"kind": "note", "title": "Rapat proyek", "content": {"text": "Bahas anggaran"}, "label_ids": [work_id]})).await;
    assert_eq!(a["label_ids"], json!([work_id]));
    u.note(json!({"kind": "note", "title": "Resep", "content": {"text": "anggur merah"}}))
        .await;

    let by_label = u
        .req(
            Method::GET,
            &format!("/api/v1/entries?label={work_id}"),
            None,
        )
        .await;
    assert_eq!(titles(&by_label.body), ["Rapat proyek"]);
    assert_eq!(
        titles(&u.search("angg").await.body).len(),
        2,
        "prefix matches both"
    );
    assert_eq!(
        titles(&u.search("ANGGARAN%20rapat").await.body),
        ["Rapat proyek"]
    );
    assert!(
        titles(&u.search("anggaran%20resep").await.body).is_empty(),
        "AND semantics"
    );

    // Edits re-index and invalidate the cached result.
    let id = a["id"].as_str().unwrap();
    u.req(
        Method::PATCH,
        &format!("/api/v1/entries/{id}"),
        Some(json!({"version": 1, "content": {"text": "Bahas jadwal"}})),
    )
    .await;
    assert!(titles(&u.search("anggaran").await.body).is_empty());
    assert_eq!(titles(&u.search("jadwal").await.body), ["Rapat proyek"]);

    let renamed = u
        .req(
            Method::PATCH,
            &format!("/api/v1/labels/{work_id}"),
            Some(json!({"name": "Kantor"})),
        )
        .await;
    assert_eq!(renamed.body["name"], "Kantor");
    let labels = u.req(Method::GET, "/api/v1/labels", None).await.body;
    assert_eq!(labels[0]["name"], "Kantor");
    assert_eq!(
        u.req(Method::DELETE, &format!("/api/v1/labels/{work_id}"), None)
            .await
            .status,
        204
    );
    assert_eq!(
        u.req(Method::GET, &format!("/api/v1/entries/{id}"), None)
            .await
            .body["label_ids"],
        json!([])
    );
}

/// Latency check for the encrypted search path (run with `cargo test -- --ignored --nocapture`).
/// Seeds 3,000 notes for one user, then times uncached and cached searches end to end.
#[sqlx::test]
#[ignore]
async fn search_latency(db: PgPool) {
    let t = app(db).await;
    let r = t.register("bench@x.com", "password123").await;
    let uid: uuid::Uuid = r.body["user"]["id"].as_str().unwrap().parse().unwrap();
    let words = [
        "kopi", "rapat", "anggaran", "liburan", "pantai", "proyek", "resep", "buku", "olahraga",
        "musik",
    ];
    for i in 0..3000 {
        let text = format!(
            "catatan {i} {} {} lorem ipsum dolor sit amet",
            words[i % 10],
            words[(i * 7) % 10]
        );
        let new = serde_json::from_value(
            json!({"kind": "note", "title": format!("judul {i}"), "content": {"text": text}}),
        )
        .unwrap();
        t.state
            .entries
            .create(&notes_server::domain::events::Actor::user(uid), new)
            .await
            .unwrap();
    }
    let bearer = format!("Bearer {}", r.body["access_token"].as_str().unwrap());
    for label in ["uncached", "cached"] {
        let start = std::time::Instant::now();
        let res = t
            .call(
                Method::GET,
                "/api/v1/search?q=anggaran%20pantai",
                &[("authorization", &bearer)],
                None,
            )
            .await;
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        println!(
            "search {label}: {ms:.1} ms, {} hits",
            res.body.as_array().unwrap().len()
        );
        assert!(ms < 50.0, "{label} search took {ms:.1} ms");
    }
}
