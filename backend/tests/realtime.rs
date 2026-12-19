//! WebSocket sync over real sockets: ticket auth, fan-out to a user's tabs, isolation between
//! users, and cross-instance delivery through Redis Pub/Sub.
mod common;

use std::net::SocketAddr;
use std::time::Duration;

use axum::http::Method;
use common::{TestApp, app, app_with_prefix};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn serve(t: &TestApp) -> SocketAddr {
    t.state.hub.wait_ready().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = t
        .router
        .clone()
        .into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    addr
}

async fn bearer(t: &TestApp, email: &str) -> String {
    let r = t.register(email, "password123").await;
    format!("Bearer {}", r.body["access_token"].as_str().unwrap())
}

async fn ticket(t: &TestApp, bearer: &str) -> String {
    let r = t
        .call(
            Method::POST,
            "/api/v1/ws/ticket",
            &[("authorization", bearer)],
            None,
        )
        .await;
    assert_eq!(r.status, 200);
    r.body["ticket"].as_str().unwrap().to_owned()
}

async fn open(addr: SocketAddr, ticket: &str) -> Ws {
    let (mut ws, _) = connect_async(format!("ws://{addr}/ws?ticket={ticket}"))
        .await
        .unwrap();
    assert_eq!(next(&mut ws).await["type"], "hello");
    ws
}

/// Next JSON text frame, skipping control frames; panics after 5 s.
async fn next(ws: &mut Ws) -> Value {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match ws.next().await.unwrap().unwrap() {
                Message::Text(t) => return serde_json::from_str(&t).unwrap(),
                _ => continue,
            }
        }
    })
    .await
    .expect("no event within 5 s")
}

async fn silent(ws: &mut Ws) -> bool {
    tokio::time::timeout(Duration::from_millis(400), ws.next())
        .await
        .is_err()
}

#[sqlx::test]
async fn tabs_receive_deltas_and_other_users_do_not(db: PgPool) {
    let t = app(db).await;
    let addr = serve(&t).await;
    let alice = bearer(&t, "alice@x.com").await;
    let bob = bearer(&t, "bob@x.com").await;
    let mut tab_a = open(addr, &ticket(&t, &alice).await).await;
    let mut tab_b = open(addr, &ticket(&t, &alice).await).await;
    let mut bob_ws = open(addr, &ticket(&t, &bob).await).await;

    let created = t
        .call(
            Method::POST,
            "/api/v1/entries",
            &[("authorization", &alice), ("x-client-id", "tab-a")],
            Some(
                json!({"id": uuid::Uuid::now_v7(), "kind": "note", "title_enc": "c2VhbGVk",
                        "body_enc": "c2VhbGVk", "tokens": []}),
            ),
        )
        .await;
    let id = created.body["id"].as_str().unwrap();

    for ws in [&mut tab_a, &mut tab_b] {
        let e = next(ws).await;
        assert_eq!(
            (e["type"].as_str(), e["id"].as_str()),
            (Some("entry.created"), Some(id))
        );
        assert_eq!(e["origin"], "tab-a", "lets tab A ignore its own echo");
        assert!(
            !e.to_string().contains("c2VhbGVk"),
            "events carry no content, not even ciphertext"
        );
    }
    assert!(silent(&mut bob_ws).await, "bob sees nothing of alice");

    // A content edit (e.g. ticking a checklist item, re-encrypted on the client) from tab B.
    t.call(
        Method::PATCH,
        &format!("/api/v1/entries/{id}"),
        &[("authorization", &alice), ("x-client-id", "tab-b")],
        Some(json!({"version": 1, "title_enc": "bmV3", "body_enc": "bmV3", "tokens": []})),
    )
    .await;
    let e = next(&mut tab_a).await;
    assert_eq!(e["type"], "entry.updated");
    assert_eq!(
        e["patch"]["content_changed"], true,
        "tells clients to refetch"
    );
    assert_eq!(e["origin"], "tab-b");
    assert_eq!(e["version"], 2);

    t.call(
        Method::DELETE,
        &format!("/api/v1/entries/{id}"),
        &[("authorization", &alice)],
        None,
    )
    .await;
    assert_eq!(next(&mut tab_b).await["type"], "entry.updated");
    let e = next(&mut tab_b).await;
    assert_eq!(e["type"], "entry.trashed");
    assert!(e.get("origin").is_none(), "no X-Client-Id → no origin");

    tab_a
        .send(Message::Text(r#"{"type":"ping"}"#.into()))
        .await
        .unwrap();
    assert_eq!(next(&mut tab_a).await["type"], "entry.trashed");
    assert_eq!(next(&mut tab_a).await["type"], "pong");
}

#[sqlx::test]
async fn tickets_are_single_use_and_required(db: PgPool) {
    let t = app(db).await;
    let addr = serve(&t).await;
    let alice = bearer(&t, "alice@x.com").await;
    let tk = ticket(&t, &alice).await;
    let _ws = open(addr, &tk).await;
    for bad in [tk.as_str(), "forged", ""] {
        let err = connect_async(format!("ws://{addr}/ws?ticket={bad}"))
            .await
            .unwrap_err();
        let status = match err {
            tokio_tungstenite::tungstenite::Error::Http(res) => res.status().as_u16(),
            e => panic!("unexpected {e}"),
        };
        assert_eq!(status, 401, "ticket {bad:?}");
    }
    assert_eq!(
        t.call(Method::POST, "/api/v1/ws/ticket", &[], None)
            .await
            .status,
        401
    );
}

#[sqlx::test]
async fn events_cross_instances_through_redis(db: PgPool) {
    let prefix = format!("test:{}:", uuid::Uuid::now_v7());
    let one = app_with_prefix(db.clone(), prefix.clone()).await;
    let two = app_with_prefix(db, prefix).await;
    let addr_two = serve(&two).await;
    one.state.hub.wait_ready().await;

    let alice = bearer(&one, "alice@x.com").await;
    let mut ws = open(addr_two, &ticket(&two, &alice).await).await;
    // Write on instance one, receive on a socket held by instance two.
    let r = one
        .call(
            Method::POST,
            "/api/v1/labels",
            &[("authorization", &alice)],
            Some(json!({"id": uuid::Uuid::now_v7(), "name_enc": "c2VhbGVk",
                        "name_bidx": "AAAAAAAAAAAAAAAAAAAAAA=="})),
        )
        .await;
    let e = next(&mut ws).await;
    assert_eq!(
        (e["type"].as_str(), e["id"].as_str()),
        (Some("labels.changed"), r.body["id"].as_str())
    );
    assert_eq!(two.state.hub.connections(), 1);
    drop(ws);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        two.state.hub.connections(),
        0,
        "closed sockets are released"
    );
}
