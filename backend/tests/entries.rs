//! Notes/diary/labels/search over HTTP against real Postgres + Redis. Under E2EE the server sees
//! only ciphertext and client-made search tokens; here readable bytes stand in for ciphertext
//! (the server must treat them as opaque) and SHA-256 of a word stands in for its HMAC token.
mod common;

use axum::http::Method;
use base64::{Engine, engine::general_purpose::STANDARD};
use common::{Res, TestApp, app, b64};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

/// Fake "token" for a word (the real client uses HMAC under the user's index key).
fn tok(word: &str) -> String {
    b64(&Sha256::digest(word.as_bytes())[..16])
}

/// New-note body: ciphertext stand-ins carry the title so tests can read order back.
fn note(title: &str, words: &[&str]) -> Value {
    json!({
        "id": Uuid::now_v7(),
        "kind": "note",
        "title_enc": b64(title.as_bytes()),
        "body_enc": b64(format!("body:{title}").as_bytes()),
        "tokens": words.iter().map(|w| tok(w)).collect::<Vec<_>>(),
    })
}

fn with(mut base: Value, extra: Value) -> Value {
    for (k, v) in extra.as_object().unwrap() {
        base[k] = v.clone();
    }
    base
}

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
    async fn search(&self, words: &[&str]) -> Res {
        let tokens: Vec<String> = words.iter().map(|w| tok(w)).collect();
        self.req(
            Method::POST,
            "/api/v1/search",
            Some(json!({ "tokens": tokens })),
        )
        .await
    }
    async fn create(&self, body: Value) -> Value {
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
        .map(|e| {
            String::from_utf8(STANDARD.decode(e["title_enc"].as_str().unwrap()).unwrap()).unwrap()
        })
        .collect()
}

#[sqlx::test]
async fn ciphertext_round_trip_and_versioning(db: PgPool) {
    let t = app(db.clone()).await;
    let u = user(&t, "a@x.com").await;
    let ciphertext: Vec<u8> = (0..=255u8).collect();
    let body = with(
        note("x", &["kopi"]),
        json!({"title_enc": b64(&ciphertext), "color": "teal"}),
    );
    let n = u.create(body).await;
    let id = n["id"].as_str().unwrap().to_owned();
    assert_eq!(n["version"], 1);
    assert_eq!(
        n["title_enc"],
        b64(&ciphertext),
        "stored and returned byte-for-byte"
    );
    let (stored,): (Vec<u8>,) = sqlx::query_as("SELECT title_enc FROM entries")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(
        stored, ciphertext,
        "the server keeps exactly what the client encrypted"
    );

    let uri = format!("/api/v1/entries/{id}");
    let content = json!({"title_enc": b64(b"v2"), "body_enc": b64(b"b2"), "tokens": [tok("teh")]});
    let r = u.req(Method::PATCH, &uri, Some(content.clone())).await;
    assert_eq!(r.status, 422, "content edits need a version");
    let partial = u
        .req(
            Method::PATCH,
            &uri,
            Some(json!({"version": 1, "title_enc": b64(b"v2")})),
        )
        .await;
    assert_eq!(
        partial.status, 422,
        "title, body and tokens travel together"
    );
    let r = u
        .req(
            Method::PATCH,
            &uri,
            Some(with(content.clone(), json!({"version": 1}))),
        )
        .await;
    assert_eq!(
        (r.status.as_u16(), r.body["version"].as_i64()),
        (200, Some(2))
    );
    let stale = u
        .req(
            Method::PATCH,
            &uri,
            Some(with(content, json!({"version": 1}))),
        )
        .await;
    assert_eq!(stale.status, 409);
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
        titles(&json!([u.req(Method::GET, &uri, None).await.body])),
        ["v2"]
    );

    let dup = u
        .req(
            Method::POST,
            "/api/v1/entries",
            Some(with(note("y", &[]), json!({"id": id}))),
        )
        .await;
    assert_eq!(dup.status, 409, "client ids are unique");
    let empty = u
        .req(
            Method::POST,
            "/api/v1/entries",
            Some(with(note("y", &[]), json!({"body_enc": ""}))),
        )
        .await;
    assert_eq!(empty.status, 422);
    let bad_tok = u
        .req(
            Method::POST,
            "/api/v1/entries",
            Some(with(note("y", &[]), json!({"tokens": [b64(b"short")]}))),
        )
        .await;
    assert_eq!(bad_tok.status, 422);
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
    let n = a.create(note("mine", &["kopi"])).await;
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
    assert!(titles(&b.search(&["kopi"]).await.body).is_empty());
    assert_eq!(titles(&a.search(&["kopi"]).await.body), ["mine"]);
}

#[sqlx::test]
async fn feed_order_pagination_archive_and_trash(db: PgPool) {
    let t = app(db).await;
    let u = user(&t, "p@x.com").await;
    let mut ids = vec![];
    for i in 0..5 {
        ids.push(
            u.create(note(&format!("n{i}"), &[])).await["id"]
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
    assert_eq!(
        titles(&u.req(Method::GET, "/api/v1/entries", None).await.body),
        ["n4", "n3", "n2"]
    );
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
    assert!(
        titles(
            &u.req(Method::GET, "/api/v1/entries?view=trash", None)
                .await
                .body
        )
        .is_empty()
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
async fn diary_range_and_validation(db: PgPool) {
    let t = app(db).await;
    let u = user(&t, "d@x.com").await;
    for (d, title) in [
        ("2026-12-01", "awal"),
        ("2026-12-14", "kemarin"),
        ("2026-12-15", "hari ini"),
        ("2027-01-02", "tahun baru"),
    ] {
        u.create(with(
            note(title, &[]),
            json!({"kind": "diary", "entry_date": d}),
        ))
        .await;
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

    let bad = u
        .req(
            Method::POST,
            "/api/v1/entries",
            Some(with(note("x", &[]), json!({"kind": "diary"}))),
        )
        .await;
    assert_eq!(bad.status, 422, "diary needs a date");
    let bad = u
        .req(
            Method::GET,
            "/api/v1/entries/diary?from=2026-12-31&to=2026-12-01",
            None,
        )
        .await;
    assert_eq!(bad.status, 422);
    assert!(
        titles(
            &u.req(Method::GET, "/api/v1/entries?kind=note", None)
                .await
                .body
        )
        .is_empty()
    );
}

#[sqlx::test]
async fn labels_and_search(db: PgPool) {
    let t = app(db).await;
    let u = user(&t, "l@x.com").await;
    let label_id = Uuid::now_v7();
    let label = |id: Uuid, name: &[u8], bidx: u8| json!({"id": id, "name_enc": b64(name), "name_bidx": b64(&[bidx; 16])});
    let work = u
        .req(
            Method::POST,
            "/api/v1/labels",
            Some(label(label_id, b"enc(Kerja)", 5)),
        )
        .await;
    assert_eq!(work.status, 201);
    let dup = u
        .req(
            Method::POST,
            "/api/v1/labels",
            Some(label(Uuid::now_v7(), b"enc(kerja)", 5)),
        )
        .await;
    assert_eq!(
        dup.status, 409,
        "same blind index = same name, whatever the ciphertext"
    );

    let a = u
        .create(with(
            note("Rapat proyek", &["rapat", "proyek", "anggaran"]),
            json!({"label_ids": [label_id]}),
        ))
        .await;
    assert_eq!(a["label_ids"], json!([label_id]));
    u.create(note("Resep", &["resep", "anggur"])).await;
    let by_label = u
        .req(
            Method::GET,
            &format!("/api/v1/entries?label={label_id}"),
            None,
        )
        .await;
    assert_eq!(titles(&by_label.body), ["Rapat proyek"]);

    assert_eq!(
        titles(&u.search(&["anggaran", "rapat"]).await.body),
        ["Rapat proyek"]
    );
    assert!(
        titles(&u.search(&["anggaran", "resep"]).await.body).is_empty(),
        "AND semantics"
    );
    assert!(u.search(&[]).await.body.as_array().unwrap().is_empty());

    // Content edits replace the index and invalidate cached results.
    let id = a["id"].as_str().unwrap();
    u.req(
        Method::PATCH,
        &format!("/api/v1/entries/{id}"),
        Some(
            json!({"version": 1, "title_enc": b64(b"Rapat proyek"), "body_enc": b64(b"x"),
                    "tokens": [tok("jadwal")]}),
        ),
    )
    .await;
    assert!(titles(&u.search(&["anggaran"]).await.body).is_empty());
    assert_eq!(titles(&u.search(&["jadwal"]).await.body), ["Rapat proyek"]);

    let renamed = u
        .req(
            Method::PATCH,
            &format!("/api/v1/labels/{label_id}"),
            Some(json!({"name_enc": b64(b"enc(Kantor)"), "name_bidx": b64(&[6; 16])})),
        )
        .await;
    assert_eq!(renamed.body["name_enc"], b64(b"enc(Kantor)"));
    let labels = u.req(Method::GET, "/api/v1/labels", None).await.body;
    assert_eq!(labels[0]["name_enc"], b64(b"enc(Kantor)"));
    assert_eq!(
        u.req(Method::DELETE, &format!("/api/v1/labels/{label_id}"), None)
            .await
            .status,
        204
    );
    let entry = u
        .req(Method::GET, &format!("/api/v1/entries/{id}"), None)
        .await
        .body;
    assert_eq!(entry["label_ids"], json!([]));
}

/// Latency check for the blind-index search path (run with `cargo test -- --ignored --nocapture`).
/// Seeds 3,000 notes (~40 tokens each) for one user, then times uncached and cached searches.
#[sqlx::test]
#[ignore]
async fn search_latency(db: PgPool) {
    let t = app(db).await;
    let u = user(&t, "bench@x.com").await;
    let words = [
        "kopi", "rapat", "anggaran", "liburan", "pantai", "proyek", "resep", "buku", "olahraga",
        "musik",
    ];
    for i in 0..3000 {
        let mut toks: Vec<String> = vec![
            words[i % 10].into(),
            words[(i * 7) % 10].into(),
            format!("catatan{i}"),
        ];
        toks.extend((0..37).map(|j| format!("w{}", (i * 31 + j) % 5000)));
        let refs: Vec<&str> = toks.iter().map(String::as_str).collect();
        u.create(note(&format!("judul {i}"), &refs)).await;
    }
    for label in ["uncached", "cached"] {
        let start = std::time::Instant::now();
        let res = u.search(&["anggaran", "pantai"]).await;
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        println!(
            "search {label}: {ms:.1} ms, {} hits",
            res.body.as_array().unwrap().len()
        );
        assert!(ms < 50.0, "{label} search took {ms:.1} ms");
    }
}
