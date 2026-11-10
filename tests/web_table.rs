// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

use axum::{body::Body, http::Request};
use http_body_util::BodyExt;
use std::{sync::Arc, time::Duration};
use tower::ServiceExt;
use zt_activity_watcher::{
    db, repo,
    state::{AppState, Settings},
    web,
    zt::central::Member,
};

async fn app_with(members_json: &str) -> axum::Router {
    let db = db::open_memory().await.unwrap();
    let members: Vec<Member> = serde_json::from_str(members_json).unwrap();
    repo::upsert_members(&db, members, repo::now()).await.unwrap();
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

async fn get(app: &axum::Router, uri: &str) -> (u16, String) {
    let resp = app.clone().oneshot(Request::get(uri).header("host", "127.0.0.1:8080").body(Body::empty()).unwrap()).await.unwrap();
    let status = resp.status().as_u16();
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(body.to_vec()).unwrap())
}

const FIXTURE: &str = include_str!("fixtures/central_members.json");

#[tokio::test]
async fn full_page_with_table_and_htmx_refresh() {
    let app = app_with(FIXTURE).await;
    let (status, html) = get(&app, "/").await;
    assert_eq!(status, 200);
    assert!(html.contains("<!doctype html>"));
    assert!(html.contains(r#"hx-get="/nodes?max=2h""#));
    assert!(html.contains(r#"hx-trigger="every 30s""#));
    assert!(html.contains("server-one"));
    assert!(html.contains("192.0.2.10"));
    assert!(html.contains("v1.16.2"));
    assert!(html.contains("sin dato"), "the node without lastSeenTime must show «sin dato»");
    assert!(html.contains("lastSeenTime"), "the notice that explains what «last seen» means");
}

#[tokio::test]
async fn fragment_is_table_only() {
    let app = app_with(FIXTURE).await;
    let (status, html) = get(&app, "/nodes?max=2h").await;
    assert_eq!(status, 200);
    assert!(html.contains("<table>"));
    assert!(!html.contains("<!doctype html>"));
    assert!(html.contains("camera-four"));
}

#[tokio::test]
async fn invalid_threshold_uses_the_default() {
    let app = app_with(FIXTURE).await;
    let (_, html) = get(&app, "/?max=basura").await;
    assert!(html.contains(r#"hx-get="/nodes?max=2h""#));
    let (_, html) = get(&app, "/?max=30m").await;
    assert!(html.contains(r#"hx-get="/nodes?max=30m""#));
}

#[tokio::test]
async fn names_are_escaped() {
    let json = r#"[{"deviceId":"a1b2c3d4e5","name":"<script>alert(1)</script>","status":"authorized"}]"#;
    let app = app_with(json).await;
    let (_, html) = get(&app, "/nodes").await;
    assert!(!html.contains("<script>alert(1)"));
    assert!(html.contains("&#60;script&#62;") || html.contains("&lt;script&gt;"), "{html}");
}

#[tokio::test]
async fn serves_htmx_locally() {
    let app = app_with("[]").await;
    let (status, js) = get(&app, "/static/htmx.min.js").await;
    assert_eq!(status, 200);
    assert!(js.contains("htmx"));
}

#[tokio::test]
async fn node_detail_with_history() {
    let app = app_with(FIXTURE).await;
    let (status, html) = get(&app, "/nodes/a1b2c3d4e5?max=2h").await;
    assert_eq!(status, 200);
    assert!(html.contains("server-one"));
    assert!(html.contains("Últimas 24 h"));
    assert!(html.contains("Últimos 7 d"));
    assert!(html.contains("1 de 1") || html.contains("0 de 1"));
    assert!(html.contains("Central"));
    // The table links to the detail.
    let (_, table) = get(&app, "/nodes?max=30m").await;
    assert!(table.contains(r#"href="/nodes/a1b2c3d4e5?max=30m""#));
}

#[tokio::test]
async fn detail_validates_the_id() {
    let app = app_with(FIXTURE).await;
    assert_eq!(get(&app, "/nodes/not-an-id").await.0, 404);
    assert_eq!(get(&app, "/nodes/0000000000").await.0, 404);
    assert_eq!(get(&app, "/nodes/%3Cscript%3E").await.0, 404);
}

#[tokio::test]
async fn the_automatic_refresh_can_be_paused_and_resumed_from_the_server() {
    let app = app_with(FIXTURE).await;
    let unescape = |s: &str| s.replace("&#38;", "&").replace("&amp;", "&");
    let running = unescape(&get(&app, "/?max=30m").await.1);
    assert!(running.contains(r#"hx-trigger="every 30s""#));
    assert!(running.contains(r#"<a href="/?max=30m&refresh=off&lang=es">"#), "the pause link keeps the threshold and the language");
    let (status, paused) = get(&app, "/?max=30m&refresh=off").await;
    assert_eq!(status, 200);
    let paused = unescape(&paused);
    assert!(!paused.contains("hx-get=\"/nodes") && !paused.contains("hx-trigger=\"every"), "no polling attributes");
    assert!(paused.contains(r#"<div id="nodes">"#) && paused.contains("server-one"));
    assert!(paused.contains(r#"<a href="/?max=30m&lang=es">"#), "resume link");
    // The preference survives the threshold form, the shortcuts, the menu and the node links.
    assert!(paused.contains(r#"<input type="hidden" name="refresh" value="off">"#));
    assert!(paused.contains(r#"href="/?max=2h&refresh=off""#));
    assert!(paused.contains(r#"href="/graph?max=30m&refresh=off""#));
    assert!(paused.contains(r#"href="/nodes/a1b2c3d4e5?max=30m&refresh=off""#));
}

#[tokio::test]
async fn hidden_edges_survive_switching_view_and_language() {
    let app = app_with(FIXTURE).await;
    let (_, graph) = get(&app, "/graph?max=30m&edges=0").await;
    let unescape = |s: &str| s.replace("&#38;", "&").replace("&amp;", "&");
    let graph = unescape(&graph);
    assert!(graph.contains(r#"<a href="/?max=30m&edges=0""#), "menu link to the table");
    assert!(graph.contains(r#"<a href="?max=30m&edges=0&lang=en""#), "language link");
    assert!(graph.contains(r#"href="/license?max=30m&edges=0""#));
    let (_, table) = get(&app, "/?max=30m&edges=0").await;
    let table = unescape(&table);
    assert!(table.contains(r#"<a href="/graph?max=30m&edges=0""#), "and back to the graph");
    assert!(table.contains(r#"hx-get="/nodes?max=30m&edges=0""#));
    let (_, detail) = get(&app, "/nodes/a1b2c3d4e5?max=30m&edges=0").await;
    assert!(unescape(&detail).contains(r#"<a href="/graph?max=30m&edges=0""#));
}

#[tokio::test]
async fn freshness_is_spoken_and_cells_have_their_headers() {
    let now = repo::now();
    let json = format!(r#"[{{"deviceId":"a1b2c3d4e5","name":"server-one","status":"authorized","lastSeenTime":{}}}]"#, now - 600);
    let app = app_with(&json).await;
    let (_, table) = get(&app, "/nodes?max=2h").await;
    assert!(table.contains(r#"<span class="sr">dentro del umbral: </span>hace 10 min"#), "{table}");
    assert!(table.contains(r#"<th scope="row">server-one</th>"#));
    // The accessible name of the ID link starts with the visible text.
    assert!(table.contains(r#"aria-label="a1b2c3d4e5, detalle de server-one""#));
    let (_, detail) = get(&app, "/nodes/a1b2c3d4e5?max=5m").await;
    assert!(detail.contains(r#"<span class="sr">pasado el umbral (hasta el triple): </span>hace 10 min"#), "{detail}");
    assert_eq!(detail.matches(r#"<caption class="sr">"#).count(), 2, "both detail tables have a caption");
    assert!(detail.contains(r#"<th scope="row">Últimas 24 h</th>"#));
    let (_, page) = get(&app, "/").await;
    assert!(page.contains(r#"aria-describedby="max-hint""#) && page.contains(r#"<span id="max-hint" class="note">"#));
    assert!(page.contains("sin unidad son segundos"), "the help text matches what the server accepts");
}

#[tokio::test]
async fn a_poller_that_stopped_is_shown_as_stalled() {
    let db = db::open_memory().await.unwrap();
    let now = repo::now();
    repo::upsert_members(&db, serde_json::from_str(FIXTURE).unwrap(), now).await.unwrap();
    // Both last attempts succeeded, an hour ago: far more than three intervals (60 s and 30 s).
    repo::record_poll(&db, "central", now - 3600, Ok(())).await.unwrap();
    repo::record_poll(&db, "local", now - 3600, Ok(())).await.unwrap();
    let app = web::router(AppState { db: db.clone(), settings: Arc::new(Settings::default()) });
    let (_, en) = get(&app, "/nodes").await;
    assert!(
        en.contains("Central: stalled: last query 1 h ago.") && en.contains("Local zerotier-one: stalled: last query 1 h ago."),
        "{en}"
    );
    assert!(en.contains("<td>n/a</td>"), "old local values are not shown");
    // A recent attempt is healthy again.
    repo::record_poll(&db, "central", now, Ok(())).await.unwrap();
    let (_, en) = get(&app, "/nodes").await;
    assert!(en.contains("Central: last successful query just now."), "{en}");
}

#[tokio::test]
async fn a_last_seen_time_far_in_the_future_is_shown_as_no_data() {
    let now = repo::now();
    let json = format!(r#"[{{"deviceId":"a1b2c3d4e5","name":"server-one","status":"authorized","lastSeenTime":{}}}]"#, now + 86_400);
    let app = app_with(&json).await;
    let (_, table) = get(&app, "/nodes").await;
    assert!(table.contains(r#"<span class="sr">sin dato: </span>sin dato"#), "{table}");
    assert!(!table.contains("hace unos segundos"));
    let (_, graph) = get(&app, "/graph").await;
    assert!(
        graph.contains(r#"aria-label="server-one, sin dato, sin dato""#) && !graph.contains("&lt;1 min") && !graph.contains("&#60;1 min"),
        "{graph}"
    );
}

#[tokio::test]
async fn narrow_screens_scroll_inside_focusable_table_regions() {
    let app = app_with(FIXTURE).await;
    // The `.sr` texts in the cells are absolute: their scroll container must be positioned to clip them.
    let (_, css) = get(&app, "/static/app.css").await;
    assert!(css.contains(".table-wrap { overflow-x: auto; position: relative; }"), "{css}");
    assert!(css.contains(".graph-wrap { overflow-x: auto; position: relative;"));
    assert!(css.contains(".table-wrap:focus-visible { outline: 2px solid var(--accent);"));
    let (_, table) = get(&app, "/nodes").await;
    assert!(table.contains(
        r#"<div class="table-wrap" id="nodes-wrap" tabindex="0" role="region" aria-label="Tabla de nodos (se desplaza en horizontal si no cabe)">"#
    ));
    // Every table of the detail page scrolls inside its own region, availability included.
    let (_, detail) = get(&app, "/nodes/a1b2c3d4e5").await;
    assert_eq!(detail.matches("<table>").count(), 2);
    assert_eq!(detail.matches(r#"<div class="table-wrap" tabindex="0" role="region" aria-label=""#).count(), 2);
    for t in detail.split("<table>").skip(1) {
        assert!(t.contains("</table>\n</div>"), "a table outside its region");
    }
    assert!(detail.contains(r#"aria-label="Disponibilidad (se desplaza en horizontal si no cabe)""#));
    // The refresh keeps the horizontal scroll of the table region.
    let (_, js) = get(&app, "/static/app.js").await;
    assert!(js.contains("getElementById('nodes-wrap')") && js.contains("wrap.scrollLeft = tableScroll"));
    assert!(js.contains("active.id !== 'nodes-wrap'"), "a focused region does not stop the refresh");
}

#[tokio::test]
async fn long_names_and_pills_do_not_widen_the_page() {
    let app = app_with(FIXTURE).await;
    let (_, css) = get(&app, "/static/app.css").await;
    assert!(css.contains("h1, tbody th, dd, .groups strong { overflow-wrap: anywhere; }"));
    assert!(css.contains("#nodes-wrap tbody th { min-width: 8rem; }") && css.contains("#nodes-wrap select { max-width: 11rem; }"));
    assert!(css.contains("font-size: .8rem; white-space: nowrap; }"), "a pill never breaks in two lines");
}

#[tokio::test]
async fn the_detail_of_an_unnamed_node_shows_its_id_once() {
    let app = app_with(r#"[{"deviceId":"a1b2c3d4e5","name":"","status":"authorized"}]"#).await;
    let (_, detail) = get(&app, "/nodes/a1b2c3d4e5").await;
    assert!(detail.contains("<h1>a1b2c3d4e5</h1>\n<p class=\"note\">sin nombre</p>"), "{detail}");
    assert!(!detail.contains(r#"<p class="mono">a1b2c3d4e5</p>"#));
    let app = app_with(FIXTURE).await;
    let (_, detail) = get(&app, "/nodes/a1b2c3d4e5").await;
    assert!(detail.contains("<h1>server-one</h1>\n<p class=\"mono\">a1b2c3d4e5</p>"));
}

#[tokio::test]
async fn a_failed_or_stalled_poller_is_shown_as_an_error_on_every_page() {
    let db = db::open_memory().await.unwrap();
    let now = repo::now();
    repo::upsert_members(&db, serde_json::from_str(FIXTURE).unwrap(), now).await.unwrap();
    repo::record_poll(&db, "central", now, Ok(())).await.unwrap();
    repo::record_poll(&db, "local", now, Ok(())).await.unwrap();
    let app = web::router(AppState { db: db.clone(), settings: Arc::new(Settings::default()) });
    let pages = ["/", "/nodes", "/graph", "/nodes/a1b2c3d4e5"];
    let healthy = r#"<p class="status">Central: last successful query just now. Local zerotier-one: last successful query just now.</p>"#;
    for uri in pages {
        assert!(get(&app, uri).await.1.contains(healthy), "{uri}");
    }
    // Central fails: the line keeps the last good data and turns into an error.
    repo::record_poll(&db, "central", now, Err("status:503".into())).await.unwrap();
    for uri in pages {
        let html = get(&app, &format!("{uri}?lang=en")).await.1;
        assert!(
            html.contains(r#"<p class="status error">Central: last query failed (response with status 503); last good data: "#),
            "{uri}"
        );
        let es = get(&app, &format!("{uri}?lang=es")).await.1;
        assert!(es.contains(r#"<p class="status error">Central: última consulta fallida (respuesta con estado 503)"#), "{uri}");
    }
    // The local poller stopped an hour ago while Central is healthy again.
    repo::record_poll(&db, "central", now, Ok(())).await.unwrap();
    repo::record_poll(&db, "local", now - 3600, Ok(())).await.unwrap();
    for uri in pages {
        let html = get(&app, &format!("{uri}?lang=en")).await.1;
        assert!(
            html.contains(
                r#"<p class="status error">Central: last successful query just now. Local zerotier-one: stalled: last query 1 h ago.</p>"#
            ),
            "{uri}"
        );
    }
    // The error style is the one of the other errors of the app.
    let (_, css) = get(&app, "/static/app.css").await;
    let error = css.find(".error { color: var(--old); font-weight: 600; }").unwrap();
    assert!(css.find(".note, .status { color: var(--muted);").unwrap() < error, "the later rule wins for `status error`");
}
