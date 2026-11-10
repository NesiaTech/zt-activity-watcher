// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! The local zerotier-one poller against a mock service: data matched by node ID, links of the local node,
//! and an unreachable service or unreadable token that only turn the local column into "n/a".

use axum::{Router, http::Uri, response::IntoResponse};
use std::{path::PathBuf, sync::Arc, time::Duration};
use zt_activity_watcher::{
    config::LocalAuth,
    db, poller, repo,
    secret::Secret,
    state::{AppState, Settings},
    web,
    zt::{central::Member, local::LocalClient},
};

const MEMBERS: &str = include_str!("fixtures/central_members.json");
const STATUS: &str = include_str!("fixtures/local_status.json");
const PEERS: &str = include_str!("fixtures/local_peers.json");

async fn mock_local() -> String {
    let app = Router::new().fallback(|uri: Uri| async move {
        let body = match uri.path() {
            "/status" => STATUS,
            "/peer" => PEERS,
            _ => "{}",
        };
        ([("content-type", "application/json")], body.to_string()).into_response()
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{addr}")
}

async fn seeded() -> db::Db {
    let db = db::open_memory().await.unwrap();
    let members: Vec<Member> = serde_json::from_str(MEMBERS).unwrap();
    repo::upsert_members(&db, members, repo::now()).await.unwrap();
    db
}

fn app(db: db::Db) -> Router {
    web::router(AppState {
        db,
        settings: Arc::new(Settings {
            default_max: Duration::from_secs(7200),
            default_lang: zt_activity_watcher::i18n::Lang::Es,
            credit: None,
            ..Settings::default()
        }),
    })
}

async fn nodes_html(app: &Router) -> String {
    use axum::{body::Body, http::Request};
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let r = app.clone().oneshot(Request::get("/nodes").header("host", "127.0.0.1:8080").body(Body::empty()).unwrap()).await.unwrap();
    String::from_utf8(r.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap()
}

#[tokio::test]
async fn matches_by_id_and_shows_the_local_data() {
    let db = seeded().await;
    let client = LocalClient::new(&mock_local().await).unwrap();
    let auth = LocalAuth::Env(Secret::new("fake-token".into()));
    let n = poller::poll_local_once(&db, &client, &auth).await.unwrap();
    assert_eq!(n, 3);
    let nodes = repo::list_nodes(&db).await.unwrap();
    let laptop = nodes.iter().find(|n| n.device_id == "b2c3d4e5f6").unwrap();
    assert_eq!(laptop.local_seen, Some(1_762_790_100));
    let camera = nodes.iter().find(|n| n.device_id == "d4e5f6a7b8").unwrap();
    assert_eq!(camera.local_seen, None);
    let html = nodes_html(&app(db)).await;
    assert!(!html.contains(">n/d<"), "a healthy service must not produce n/a: {html}");
}

#[tokio::test]
async fn stores_the_local_node_links() {
    let db = seeded().await;
    let client = LocalClient::new(&mock_local().await).unwrap();
    let auth = LocalAuth::Env(Secret::new("fake-token".into()));
    poller::poll_local_once(&db, &client, &auth).await.unwrap();
    let (node, links) = repo::local_links(&db).await.unwrap();
    assert_eq!(node.as_deref(), Some("a1b2c3d4e5"));
    // The PLANET root (ffffffffff) is not a node of the network.
    let ids: Vec<_> = links.iter().map(|l| l.device_id.as_str()).collect();
    assert_eq!(ids, ["b2c3d4e5f6", "c3d4e5f6a7"]);
    assert!(links[0].direct);
    assert_eq!(links[0].latency_ms, Some(23));
    assert_eq!(links[0].last_receive, Some(1_762_790_100));
    // Peer without paths and with latency -1: no direct path and no latency.
    assert!(!links[1].direct);
    assert_eq!(links[1].latency_ms, None);
}

#[tokio::test]
async fn unreachable_service_shows_na_and_the_app_keeps_working() {
    let db = seeded().await;
    let client = LocalClient::new("http://127.0.0.1:9").unwrap();
    let auth = LocalAuth::Env(Secret::new("t".into()));
    assert!(poller::poll_local_once(&db, &client, &auth).await.is_err());
    let html = nodes_html(&app(db)).await;
    assert!(html.contains("n/d"));
    assert!(html.contains("server-one"), "the Central table keeps showing");
}

#[tokio::test]
async fn without_a_local_poll_it_is_also_na() {
    let html = nodes_html(&app(seeded().await)).await;
    assert!(html.contains("n/d"));
}

#[tokio::test]
async fn missing_token_file_does_not_break_or_leak() {
    let db = seeded().await;
    let client = LocalClient::new(&mock_local().await).unwrap();
    let auth = LocalAuth::File(PathBuf::from("/path/that/does/not/exist/authtoken.secret"));
    let err = poller::poll_local_once(&db, &client, &auth).await.unwrap_err();
    assert_eq!(err, "token_unreadable:NotFound");
    let st = repo::poll_state(&db, poller::SOURCE_LOCAL).await.unwrap().unwrap();
    assert!(!st.healthy());
}

#[tokio::test]
async fn file_token_is_read_at_runtime() {
    let dir = std::env::temp_dir().join(format!("zt-aw-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("authtoken.secret");
    std::fs::write(&f, "fake-token\n").unwrap();
    let db = seeded().await;
    let client = LocalClient::new(&mock_local().await).unwrap();
    assert!(poller::poll_local_once(&db, &client, &LocalAuth::File(f)).await.is_ok());
    std::fs::remove_dir_all(dir).unwrap();
}
