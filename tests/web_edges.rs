// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

use axum::{
    Router,
    body::Body,
    http::{Request, Uri},
    response::IntoResponse,
};
use http_body_util::BodyExt;
use std::{sync::Arc, time::Duration};
use tower::ServiceExt;
use zt_activity_watcher::{
    config::LocalAuth,
    db::{self, Db},
    poller, repo,
    secret::Secret,
    state::{AppState, Settings},
    web,
    zt::{central::Member, local::LocalClient},
};

const MEMBERS: &str = include_str!("fixtures/central_members.json");
const STATUS: &str = include_str!("fixtures/local_status.json");
const PEERS: &str = include_str!("fixtures/local_peers.json");

async fn mock_local(status: &'static str) -> String {
    let app = Router::new().fallback(move |uri: Uri| async move {
        let body = match uri.path() {
            "/status" => status,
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

async fn setup() -> (Router, Db) {
    setup_with(true).await
}

async fn setup_with(local_enabled: bool) -> (Router, Db) {
    let db = db::open_memory().await.unwrap();
    let members: Vec<Member> = serde_json::from_str(MEMBERS).unwrap();
    repo::upsert_members(&db, members, repo::now()).await.unwrap();
    let app = web::router(AppState {
        db: db.clone(),
        settings: Arc::new(Settings {
            default_max: Duration::from_secs(7200),
            default_lang: zt_activity_watcher::i18n::Lang::Es,
            credit: None,
            local_enabled,
            ..Settings::default()
        }),
    });
    (app, db)
}

async fn poll(db: &Db, url: &str) {
    let client = LocalClient::new(url).unwrap();
    poller::poll_local_once(db, &client, &LocalAuth::Env(Secret::new("fake-token".into()))).await.unwrap();
}

async fn get(app: &Router, uri: &str) -> String {
    let r = app.clone().oneshot(Request::get(uri).header("host", "127.0.0.1:8080").body(Body::empty()).unwrap()).await.unwrap();
    String::from_utf8(r.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap()
}

fn count(html: &str, needle: &str) -> usize {
    html.matches(needle).count()
}

#[tokio::test]
async fn draws_edges_from_the_local_node_styled_by_route() {
    let (app, db) = setup().await;
    poll(&db, &mock_local(STATUS).await).await;
    let html = get(&app, "/graph?max=2h").await;
    // One peer with a direct path and another without; the PLANET root is not drawn.
    assert_eq!(count(&html, r#"class="edge e-direct""#), 2, "one in the drawing and one in the legend");
    assert_eq!(count(&html, r#"class="edge e-relay""#), 2, "one in the drawing and one in the legend");
    assert_eq!(count(&html, r#"class="hub""#), 2, "one ring on the local node and one in the legend");
    assert!(html.contains("2 conexiones desde el nodo local"));
    assert!(html.contains("Ocultar conexiones"));
    // Each node's card explains its route.
    assert!(html.contains("directa · 23 ms"));
    assert!(html.contains("sin ruta directa"));
    assert!(html.contains("este es el nodo local"));
}

#[tokio::test]
async fn edges_can_be_hidden_and_the_choice_persists_in_fragments() {
    let (app, db) = setup().await;
    poll(&db, &mock_local(STATUS).await).await;
    let html = get(&app, "/graph?max=2h&edges=0").await;
    assert_eq!(count(&html, r#"class="edge"#), 0);
    assert!(html.contains("Mostrar conexiones") && html.contains("Conexiones ocultas"));
    assert!(
        html.contains(r#"hx-post="/groups?max=2h&#38;edges=0""#) || html.contains(r#"hx-post="/groups?max=2h&amp;edges=0""#),
        "the forms keep the preference"
    );
    assert!(html.contains(r#"name="edges" value="0""#));

    let r = app
        .clone()
        .oneshot(
            Request::post("/groups?max=2h&edges=0")
                .header("host", "127.0.0.1:8080")
                .header("origin", "http://127.0.0.1:8080")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from("name=First&color=blue"))
                .unwrap(),
        )
        .await
        .unwrap();
    let frag = String::from_utf8(r.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    assert_eq!(count(&frag, r#"class="edge"#), 0);
    assert!(frag.contains("First"));
}

#[tokio::test]
async fn no_local_data_means_no_edges_and_says_why() {
    let (app, _db) = setup().await;
    let html = get(&app, "/graph").await;
    assert_eq!(count(&html, r#"class="edge"#), 0);
    assert!(html.contains("no hay datos recientes del zerotier-one local"));
}

#[tokio::test]
async fn when_the_local_poll_fails_later_old_edges_are_hidden() {
    let (app, db) = setup().await;
    poll(&db, &mock_local(STATUS).await).await;
    assert!(get(&app, "/graph").await.contains(r#"class="edge e-direct""#));
    let broken = LocalClient::new("http://127.0.0.1:9").unwrap();
    assert!(poller::poll_local_once(&db, &broken, &LocalAuth::Env(Secret::new("fake-token".into()))).await.is_err());
    let html = get(&app, "/graph").await;
    assert_eq!(count(&html, r#"class="edge"#), 0, "links from a previous query are not drawn");
    assert!(html.contains("no hay datos recientes del zerotier-one local"));
}

#[tokio::test]
async fn an_unreadable_local_token_does_not_say_the_service_is_down() {
    let (app, db) = setup().await;
    let client = LocalClient::new("http://127.0.0.1:9").unwrap();
    let missing = std::env::temp_dir().join(format!("zt-aw-no-such-token-{}", std::process::id()));
    let err = poller::poll_local_once(&db, &client, &LocalAuth::File(missing)).await.unwrap_err();
    assert_eq!(err, "token_unreadable:NotFound");
    let html = get(&app, "/graph").await;
    assert_eq!(count(&html, r#"class="edge"#), 0);
    assert!(html.contains("no existe el fichero del token local"), "the status line gives the cause");
    assert!(html.contains("no hay datos recientes del zerotier-one local"));
    assert!(!html.contains("no responde"));
}

#[tokio::test]
async fn no_edges_when_the_local_node_is_not_a_member() {
    let (app, db) = setup().await;
    let other: &'static str = r#"{"address":"0123456789","online":true,"version":"1.14.2"}"#;
    poll(&db, &mock_local(other).await).await;
    let html = get(&app, "/graph").await;
    assert_eq!(count(&html, r#"class="edge"#), 0);
    assert!(html.contains("el nodo local no es miembro de esta red"));
}

/// Content of the interactive `<a class="hot">` block of a node, from its opening tag to its closing one.
fn hot_block<'a>(html: &'a str, id: &str) -> &'a str {
    let start = html.find(&format!(r#"<a class="hot" href="/nodes/{id}?"#)).unwrap_or_else(|| panic!("missing node {id}"));
    let end = html[start..].find("</a>").unwrap() + start;
    &html[start..end]
}

#[tokio::test]
async fn each_node_carries_a_hidden_copy_of_its_own_edges_for_the_hover_highlight() {
    let (app, db) = setup().await;
    poll(&db, &mock_local(STATUS).await).await;
    let html = get(&app, "/graph?max=2h").await;
    let hl = |id: &str| count(hot_block(&html, id), "edge-hl");
    // The local node (a1b2c3d4e5) owns both edges, each peer owns its own, an unlinked node has none.
    assert_eq!(hl("a1b2c3d4e5"), 2);
    assert_eq!(hl("b2c3d4e5f6"), 1);
    assert_eq!(hl("c3d4e5f6a7"), 1);
    assert_eq!(hl("d4e5f6a7b8"), 0);
    // The copy has the same route as the edge in the drawing.
    let direct = hot_block(&html, "b2c3d4e5f6");
    let d = direct.split(r#" d=""#).nth(1).unwrap().split('"').next().unwrap();
    assert!(html.matches(&format!(r#" d="{d}""#)).count() >= 3, "drawing, peer and local node share the route");
    assert!(direct.contains("e-direct") && hot_block(&html, "c3d4e5f6a7").contains("e-relay"));
    // CSS: dimming is progressive enhancement (:has) and the highlight works without it.
    let css = get(&app, "/static/app.css").await;
    assert!(css.contains(".edge-hl") && css.contains("svg.graph:has(a.hot:hover)"));
}

#[tokio::test]
async fn hidden_edges_leave_no_highlight_copies() {
    let (app, db) = setup().await;
    poll(&db, &mock_local(STATUS).await).await;
    let html = get(&app, "/graph?max=2h&edges=0").await;
    assert_eq!(count(&html, r#"class="edge"#), 0);
    assert_eq!(count(&html, r#"edge-hl""#), 0, "no path copies in the markup");
}

#[tokio::test]
async fn with_the_local_poller_disabled_old_local_data_is_shown_as_disabled() {
    let (app, db) = setup_with(false).await;
    // Data persisted by an earlier run that had the local poller enabled.
    poll(&db, &mock_local(STATUS).await).await;
    let graph = get(&app, "/graph?max=2h").await;
    assert_eq!(count(&graph, r#"class="edge"#), 0, "no edges from old local data");
    assert!(graph.contains("la consulta al zerotier-one local está desactivada"));
    assert!(!graph.contains("directa · 23 ms") && !graph.contains("este es el nodo local"));
    let table = get(&app, "/nodes?max=2h").await;
    assert!(table.contains("zerotier-one local: desactivado en esta ejecución (ZTAW_LOCAL_ENABLED=false)"), "{table}");
    assert!(table.contains("<td>desactivado</td>"), "the local column says disabled");
    let detail = get(&app, "/nodes/b2c3d4e5f6").await;
    assert!(detail.contains("<dd>desactivado</dd>"), "{detail}");
}

#[tokio::test]
async fn the_local_node_is_named_in_the_seen_by_this_node_column() {
    let (app, db) = setup().await;
    poll(&db, &mock_local(STATUS).await).await;
    let table = get(&app, "/nodes?max=2h").await;
    let row = &table[table.find(r#"<a id="node-a1b2c3d4e5""#).unwrap()..];
    let row = &row[..row.find("</tr>").unwrap()];
    assert!(row.contains("<td>este es el nodo local</td>"), "{row}");
    let other = &table[table.find(r#"<a id="node-b2c3d4e5f6""#).unwrap()..];
    assert!(!other[..other.find("</tr>").unwrap()].contains("este es el nodo local"));
    assert!(get(&app, "/nodes/a1b2c3d4e5").await.contains("<dd>este es el nodo local</dd>"));
    // The graph card says it once, in the same row; there is no route from the node to itself.
    let graph = get(&app, "/graph?max=2h").await;
    let desc = graph.split(r#"<desc id="nd-a1b2c3d4e5">"#).nth(1).unwrap().split("</desc>").next().unwrap();
    assert!(desc.contains("Visto por este nodo: este es el nodo local.") && !desc.contains("Ruta desde el nodo local"), "{desc}");
    assert_eq!(count(&graph, "este es el nodo local"), 2, "the description and the card row");
}
