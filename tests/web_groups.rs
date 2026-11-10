// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

use axum::{Router, body::Body, http::Request};
use http_body_util::BodyExt;
use std::{sync::Arc, time::Duration};
use tower::ServiceExt;
use zt_activity_watcher::{
    db::{self, Db},
    groups, repo,
    state::{AppState, Settings},
    web,
    zt::central::Member,
};

const HOST: &str = "127.0.0.1:8080";
// No lastSeenTime: the drawing text does not depend on the clock.
const MEMBERS: &str = r#"[
 {"deviceId":"a1b2c3d4e5","name":"alpha","status":"authorized"},
 {"deviceId":"b2c3d4e5f6","name":"bravo","status":"authorized"},
 {"deviceId":"c3d4e5f6a7","name":"charlie","status":"authorized"},
 {"deviceId":"d4e5f6a7b8","name":"delta","status":"authorized"}
]"#;

async fn setup() -> (Router, Db) {
    let db = db::open_memory().await.unwrap();
    let members: Vec<Member> = serde_json::from_str(MEMBERS).unwrap();
    repo::upsert_members(&db, members, repo::now()).await.unwrap();
    let app = web::router(AppState {
        db: db.clone(),
        settings: Arc::new(Settings {
            default_max: Duration::from_secs(7200),
            default_lang: zt_activity_watcher::i18n::Lang::Es,
            credit: None,
            ..Settings::default()
        }),
    });
    (app, db)
}

async fn send(app: &Router, req: Request<Body>) -> (u16, String) {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status().as_u16();
    (status, String::from_utf8(resp.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap())
}

async fn get(app: &Router, uri: &str) -> (u16, String) {
    send(app, Request::get(uri).header("host", HOST).body(Body::empty()).unwrap()).await
}

fn post_req(uri: &str, form: &str, origin: Option<&str>) -> Request<Body> {
    let mut b = Request::post(uri).header("host", HOST).header("content-type", "application/x-www-form-urlencoded");
    if let Some(o) = origin {
        b = b.header("origin", o);
    }
    b.body(Body::from(form.to_string())).unwrap()
}

async fn post(app: &Router, uri: &str, form: &str) -> (u16, String) {
    send(app, post_req(uri, form, Some("http://127.0.0.1:8080"))).await
}

#[tokio::test]
async fn creating_a_group_returns_the_fragment_and_saves_it() {
    let (app, db) = setup().await;
    let (status, html) = post(&app, "/groups?max=2h", "name=Servers&color=blue").await;
    assert_eq!(status, 200);
    assert!(html.contains("Servers"));
    assert!(!html.contains("<!doctype html>"));
    assert!(html.contains("<svg"));
    let gs = groups::list(&db).await.unwrap();
    assert_eq!((gs.len(), gs[0].name.as_str(), gs[0].color.as_str()), (1, "Servers", "blue"));
}

#[tokio::test]
async fn invalid_group_shows_an_error_and_is_not_saved() {
    let (app, db) = setup().await;
    for form in ["name=&color=blue", "name=x&color=%23ff0000", &format!("name={}&color=blue", "a".repeat(41)), "name=a%0Ab&color=blue"] {
        let (status, html) = post(&app, "/groups", form).await;
        assert_eq!(status, 200, "{form}");
        assert!(html.contains(r#"role="alert""#), "{form}");
    }
    assert!(groups::list(&db).await.unwrap().is_empty());
}

#[tokio::test]
async fn creating_more_than_the_maximum_of_groups_shows_a_localised_error() {
    let (app, db) = setup().await;
    for i in 0..groups::MAX_GROUPS {
        groups::create(&db, &format!("G{i}"), "blue").await.unwrap();
    }
    let (status, html) = post(&app, "/groups", "name=Extra&color=blue").await;
    assert_eq!(status, 200);
    assert!(html.contains(r#"role="alert""#) && html.contains("el máximo es 50"), "{html}");
    assert_eq!(groups::list(&db).await.unwrap().len(), groups::MAX_GROUPS as usize);
}

#[tokio::test]
async fn deleting_a_group_leaves_its_nodes_ungrouped() {
    let (app, db) = setup().await;
    let g = groups::create(&db, "Temporary", "pink").await.unwrap();
    groups::assign(&db, "a1b2c3d4e5", Some(g)).await.unwrap();
    let (status, html) = post(&app, &format!("/groups/{g}/delete"), "").await;
    assert_eq!(status, 200);
    assert!(!html.contains("<strong>Temporary</strong>"));
    assert!(html.contains("<p hidden data-announce>Grupo «Temporary» borrado; sus nodos quedan sin grupo.</p>"), "{html}");
    assert!(groups::list(&db).await.unwrap().is_empty());
    let nodes = repo::list_nodes(&db).await.unwrap();
    assert_eq!(nodes.len(), 4);
    assert!(nodes.iter().all(|n| n.group_id.is_none()));
    assert_eq!(post(&app, &format!("/groups/{g}/delete"), "").await.0, 404);
}

async fn get_with_headers(app: &Router, uri: &str, host: &str) -> (u16, axum::http::HeaderMap, String) {
    let resp = app.clone().oneshot(Request::get(uri).header("host", host).body(Body::empty()).unwrap()).await.unwrap();
    let (status, headers) = (resp.status().as_u16(), resp.headers().clone());
    (status, headers, String::from_utf8(resp.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap())
}

#[tokio::test]
async fn group_operations_announce_their_result_and_keep_stable_ids() {
    let (app, db) = setup().await;
    let (_, html) = post(&app, "/groups?max=2h", "name=Servers&color=blue").await;
    assert!(html.contains("<p hidden data-announce>Grupo «Servers» creado.</p>"));
    let a = groups::list(&db).await.unwrap()[0].id;
    let (_, html) = post(&app, "/groups", "name=Laptops&color=pink").await;
    let b = groups::list(&db).await.unwrap()[1].id;
    for suffix in ["name", "color", "save", "up", "down", "delete"] {
        assert!(html.contains(&format!(r#"id="g{a}-{suffix}""#)) && html.contains(&format!(r#"id="g{b}-{suffix}""#)), "{suffix}");
    }
    assert!(html.contains(r#"id="new-group-name""#) && html.contains(r#"id="new-group-create""#));
    assert!(html.contains(r#"<h2 id="groups-h" tabindex="-1">"#), "focus target when the focused control disappears");
    // The ends stay focusable: aria-disabled instead of disabled (app.js sends nothing for them).
    assert!(html.contains(&format!(r#"id="g{a}-up" type="button""#)));
    let up_a = html.split(&format!(r#"id="g{a}-up""#)).nth(1).unwrap().split('>').next().unwrap();
    assert!(up_a.contains(r#"aria-disabled="true""#) && !up_a.contains(" disabled"), "{up_a}");
    let (_, html) = post(&app, &format!("/groups/{b}/move-up"), "").await;
    assert!(html.contains("«Laptops» está ahora en la posición 1 de 2."));
    let (_, html) = post(&app, &format!("/groups/{a}/edit"), "name=Racks&color=teal").await;
    assert!(html.contains("Grupo «Racks» guardado."));
}

#[tokio::test]
async fn a_failed_creation_keeps_what_was_typed_and_marks_the_field() {
    let (app, _db) = setup().await;
    let (_, html) = post(&app, "/groups", &format!("name={}&color=pink", "x".repeat(41))).await;
    // The error sits inside the creation form, after its fields, not above the panel.
    let form = &html[html.find(r#"<form hx-post="/groups"#).unwrap()..];
    let form = &form[..form.find("</form>").unwrap()];
    assert!(form.contains(r#"<p class="error form-error" id="group-error" role="alert">"#), "{form}");
    assert_eq!(html.matches(r#"id="group-error""#).count(), 1);
    let input = html.split(r#"id="new-group-name""#).nth(1).unwrap().split('>').next().unwrap();
    assert!(
        input.contains(&format!(r#"value="{}""#, "x".repeat(41)))
            && input.contains(r#"aria-invalid="true" aria-describedby="group-error""#)
    );
    assert!(html.contains(r#"<option value="pink" selected>"#));
    assert!(!html.contains("data-announce"), "an error is not a result");
    // A color outside the palette marks the selector instead of the name.
    let (_, html) = post(&app, "/groups", "name=Fine&color=nope").await;
    let select = html.split(r#"<select id="new-group-color""#).nth(1).unwrap().split('>').next().unwrap();
    assert!(select.contains(r#"aria-invalid="true" aria-describedby="group-error""#), "{select}");
    let input = html.split(r#"id="new-group-name""#).nth(1).unwrap().split('>').next().unwrap();
    assert!(!input.contains("aria-invalid"), "{input}");
    // The marked field is styled, and app.js moves the focus to it and clears an older result from #flash.
    let (_, css) = get(&app, "/static/app.css").await;
    assert!(css.contains(r#"input[aria-invalid="true"], select[aria-invalid="true"] { border-color: var(--old);"#));
    assert!(css.contains(".groups .form-error { flex-basis: 100%;"));
    let (_, js) = get(&app, "/static/app.js").await;
    assert!(js.contains(r#"target.querySelector('[aria-invalid="true"]')"#) && js.contains("invalid.focus()"));
    assert!(js.contains("target.querySelector('#group-error')") && js.contains("clearFlash()"));
}

#[tokio::test]
async fn an_error_while_editing_an_existing_group_stays_above_the_panel() {
    let (app, db) = setup().await;
    let g = groups::create(&db, "Servers", "blue").await.unwrap();
    let (status, html) = post(&app, &format!("/groups/{g}/edit"), "name=&color=blue").await;
    assert_eq!(status, 200);
    let alert = html.find(r#"<p class="error" id="group-error" role="alert">"#).expect("the error is shown");
    assert!(alert < html.find(r#"<section class="panel groups""#).unwrap());
    assert!(!html.contains("aria-invalid"), "the creation form did not fail");
}

#[tokio::test]
async fn an_operation_on_a_group_deleted_meanwhile_returns_the_current_groups() {
    let (app, db) = setup().await;
    let kept = groups::create(&db, "Kept", "blue").await.unwrap();
    let gone = groups::create(&db, "Gone", "pink").await.unwrap();
    // Another tab deletes it; this one still shows its buttons.
    groups::delete(&db, gone).await.unwrap();
    for op in ["delete", "move-up", "move-down"] {
        let (status, html) = post(&app, &format!("/groups/{gone}/{op}?max=2h"), "").await;
        assert_eq!(status, 404, "{op}");
        assert!(html.contains(r#"<p class="error" id="group-error" role="alert">Ese grupo ya no existe"#), "{op}: {html}");
        assert!(html.contains(&format!(r#"id="g{kept}-delete""#)) && !html.contains(&format!(r#"id="g{gone}-"#)), "{op}");
        assert!(!html.contains("<!doctype html>"), "{op}: a fragment");
    }
    let (status, html) = post(&app, &format!("/groups/{gone}/edit"), "name=Back&color=blue").await;
    assert_eq!(status, 404);
    assert!(html.contains("Ese grupo ya no existe") && !html.contains("<strong>Back</strong>"));
    // app.js swaps this 404 reply into the group area instead of reporting a bare error.
    let (_, js) = get(&app, "/static/app.js").await;
    assert!(js.contains("xhr.status === 404 && e.detail.target.id === 'graph-area'") && js.contains("e.detail.isError = false"));
}

#[tokio::test]
async fn the_groups_heading_shows_its_focus_from_the_keyboard() {
    let (app, _db) = setup().await;
    let (_, css) = get(&app, "/static/app.css").await;
    assert!(css.contains(".groups h2:focus-visible { outline: 2px solid var(--accent);"));
    assert!(css.contains(".groups h2:focus:not(:focus-visible) { outline: none; }"));
    assert!(!css.contains(".groups h2:focus { outline: none; }"), "no unconditional removal of the outline");
}

#[tokio::test]
async fn a_graph_node_focused_from_the_keyboard_is_scrolled_into_view() {
    let (app, _db) = setup().await;
    let (_, js) = get(&app, "/static/app.js").await;
    assert!(js.contains("addEventListener('focusin'") && js.contains("link.matches('a.hot')") && js.contains(":focus-visible"));
    // The node's own area, not the link with its wide card, so the browser really scrolls the region.
    assert!(js.contains("link.querySelector('.hit')") && js.contains("hit.scrollIntoView({ inline: 'center', block: 'nearest' })"));
    let (_, html) = get(&app, "/graph").await;
    assert!(html.contains(r#"<rect class="hit""#));
}

#[tokio::test]
async fn the_table_selector_saves_after_a_pause_and_announces_it() {
    let (app, db) = setup().await;
    let g = groups::create(&db, "Group A", "blue").await.unwrap();
    let (_, page) = get(&app, "/").await;
    let select = page.split(r#"<select id="group-a1b2c3d4e5""#).nth(1).expect("stable id on the selector").split('>').next().unwrap();
    assert!(select.contains(r#"hx-trigger="change delay:700ms""#) && select.contains(r#"hx-sync="closest #nodes:replace""#), "{select}");
    assert!(page.contains(r#"<a id="node-a1b2c3d4e5" href="/nodes/a1b2c3d4e5?"#), "stable id on the link");
    assert!(page.contains("se guarda solo"), "the page says the selector saves automatically");
    let (_, table) = post(&app, "/nodes/a1b2c3d4e5/group?max=2h", &format!("group={g}")).await;
    assert!(table.contains("<p hidden data-announce>«alpha» asignado al grupo «Group A».</p>"), "{table}");
    let (_, table) = post(&app, "/nodes/a1b2c3d4e5/group", "group=").await;
    assert!(table.contains("<p hidden data-announce>«alpha» queda sin grupo.</p>"));
    let (_, refresh) = get(&app, "/nodes").await;
    assert!(!refresh.contains("data-announce"), "the periodic refresh announces nothing");
}

#[tokio::test]
async fn graph_nodes_have_a_short_name_a_description_and_the_full_name_when_truncated() {
    let (app, db) = setup().await;
    // Central sends the whole list on every query: the four members plus one with a long name.
    let json = MEMBERS.replace("\n]", r#",{"deviceId":"e5f6a7b8c9","name":"lima-with-a-really-long-name","status":"authorized"}]"#);
    let long: Vec<Member> = serde_json::from_str(&json).unwrap();
    repo::upsert_members(&db, long, repo::now()).await.unwrap();
    let (_, html) = get(&app, "/graph").await;
    let alpha = &html[html.find(r#"<a class="hot" href="/nodes/a1b2c3d4e5?"#).unwrap()..];
    let alpha = &alpha[..alpha.find("</a>").unwrap()];
    assert!(alpha.contains(r#"aria-label="alpha, sin dato, sin dato" aria-describedby="nd-a1b2c3d4e5""#), "{alpha}");
    assert!(alpha.contains(r#"<desc id="nd-a1b2c3d4e5">Autorización: autorizado."#), "{alpha}");
    assert!(!alpha.contains("<title>"), "short names need no tooltip");
    let lima = &html[html.find(r#"<a class="hot" href="/nodes/e5f6a7b8c9?"#).unwrap()..];
    assert!(lima.contains("<title>lima-with-a-really-long-name</title>"));
    assert!(html.contains(r#"<ul class="legend" role="list""#));
    let (_, _, css) = get_with_headers(&app, "/static/app.css", HOST).await;
    assert!(css.contains(".sr { position: absolute; width: 1px; height: 1px;") && css.contains("clip-path: inset(50%)"));
}

#[tokio::test]
async fn the_graph_scrolls_inside_a_focusable_region_and_the_forms_wrap() {
    let (app, db) = setup().await;
    groups::create(&db, "Servers", "blue").await.unwrap();
    let (_, html) = get(&app, "/graph").await;
    let wrap = html.find(r#"<div class="graph-wrap" tabindex="0" role="region" aria-label=""#).expect("scrollable region");
    assert!(wrap < html.find(r#"<svg class="graph""#).unwrap());
    assert!(!html.contains(" size=\""), "input widths come from the stylesheet");
    let (_, _, css) = get_with_headers(&app, "/static/app.css", HOST).await;
    assert!(css.contains(".graph-wrap { overflow-x: auto; position: relative;") && css.contains("min-width: 720px"));
    assert!(css.contains(".groups form { display: inline-flex; flex-wrap: wrap;"));
}

#[tokio::test]
async fn light_theme_contrast_tokens_and_resting_edge_opacity() {
    let (app, _db) = setup().await;
    let (_, _, css) = get_with_headers(&app, "/static/app.css", HOST).await;
    assert!(css.contains("--stale: #8f5600;") && css.contains("--unknown: #636b7a;"), "light theme text tokens");
    assert!(css.contains("--control-border: #7c8596;") && css.contains("--control-border: #737d8f;"), "both themes");
    assert!(css.contains("border: 1px solid var(--control-border)"));
    // A single rule sets the resting opacity of the edges: no more specific rule overrides it.
    assert!(css.contains("svg.graph path.edge:not(.edge-hl) { opacity: .8;"));
    assert!(css.contains("svg.graph:has(a.hot:focus-visible) path.edge:not(.edge-hl) { opacity: .35; }"), "dimmed only on hover or focus");
    assert!(!css.contains("opacity: .5;"), "the old 50 % rule is gone");
    assert!(!css.contains("e-direct { stroke: var(--accent); stroke-width: 2; opacity"));
}

#[tokio::test]
async fn names_are_escaped_in_html_and_svg() {
    let (app, _db) = setup().await;
    post(&app, "/groups", "name=%3Cimg+src%3Dx+onerror%3Dalert(1)%3E&color=blue").await;
    let (_, html) = get(&app, "/graph").await;
    assert!(!html.contains("<img src=x"), "{html}");
    assert!(html.contains("&#60;img"), "the name must appear escaped");
}

#[tokio::test]
async fn assign_and_unassign_node_from_the_table() {
    let (app, db) = setup().await;
    let g = groups::create(&db, "Group A", "blue").await.unwrap();
    let (status, table) = post(&app, "/nodes/a1b2c3d4e5/group?max=2h", &format!("group={g}")).await;
    assert_eq!(status, 200);
    assert!(table.contains("<table>") && !table.contains("<!doctype html>"));
    assert!(table.contains(&format!(r#"<option value="{g}" selected>"#)));
    let (_, table) = post(&app, "/nodes/a1b2c3d4e5/group", "group=").await;
    assert!(!table.contains("selected"));
    assert_eq!(post(&app, "/nodes/zzzzzzzzzz/group", "group=").await.0, 404);
    assert_eq!(post(&app, "/nodes/0000000000/group", "group=").await.0, 404);
    assert_eq!(post(&app, "/nodes/a1b2c3d4e5/group", "group=999").await.0, 404);
    assert_eq!(post(&app, "/nodes/a1b2c3d4e5/group", "group=abc").await.0, 400);
}

/// Positions of all the SVG elements (to compare the layout without depending on the text).
fn geometry(html: &str) -> Vec<String> {
    let svg = &html[html.find("<svg class=\"graph\"").unwrap()..];
    svg.split('<').map(|t| t.to_string()).collect()
}

#[tokio::test]
async fn full_flow_and_stable_drawing_across_refreshes() {
    let (app, db) = setup().await;
    post(&app, "/groups?max=2h", "name=Servers&color=blue").await;
    post(&app, "/groups?max=2h", "name=Laptops&color=pink").await;
    let gs = groups::list(&db).await.unwrap();
    let (a, b) = (gs[0].id, gs[1].id);

    post(&app, "/nodes/a1b2c3d4e5/group", &format!("group={a}")).await;
    post(&app, "/nodes/b2c3d4e5f6/group", &format!("group={a}")).await;
    post(&app, "/nodes/c3d4e5f6a7/group", &format!("group={b}")).await;
    // delta stays ungrouped.

    let (_, first) = get(&app, "/graph?max=2h").await;
    let (_, second) = get(&app, "/graph?max=2h").await;
    assert_eq!(geometry(&first), geometry(&second), "same state, same drawing");

    // Bubble order: Servers, Laptops, ungrouped.
    let pos = |s: &str| first.find(s).unwrap_or_else(|| panic!("missing {s}"));
    assert!(pos("Servers ·") < pos("Laptops ·") && pos("Laptops ·") < pos("Sin grupo ·"));
    assert!(first.contains("Servers · 2") && first.contains("Laptops · 1") && first.contains("Sin grupo · 1"));
    // Each node links to its detail with the threshold.
    assert!(first.contains(r#"href="/nodes/d4e5f6a7b8?max=2h""#));
    // SVG accessibility.
    assert!(first.contains(r#"aria-label="Grafo de nodos agrupados""#) && first.contains(r#"<desc id="g-desc">"#));
    // No direct <title> in the SVG: the browser would show it as a native tooltip over the background.
    assert!(!first[first.find("<svg class=\"graph\"").unwrap()..].contains("<title"), "there must be no <title> in the SVG");

    // Reorder: move Laptops up.
    post(&app, &format!("/groups/{b}/move-up?max=2h"), "").await;
    let (_, third) = get(&app, "/graph?max=2h").await;
    let pos3 = |s: &str| third.find(s).unwrap();
    assert!(pos3("Laptops ·") < pos3("Servers ·") && pos3("Servers ·") < pos3("Sin grupo ·"));
    let (_, fourth) = get(&app, "/graph?max=2h").await;
    assert_eq!(geometry(&third), geometry(&fourth));

    // A node that disappears from Central and comes back keeps its group.
    let mut without: Vec<Member> = serde_json::from_str(MEMBERS).unwrap();
    without.remove(0);
    repo::upsert_members(&db, without, repo::now()).await.unwrap();
    let (_, without_alpha) = get(&app, "/graph?max=2h").await;
    assert!(without_alpha.contains("Servers · 1"));
    repo::upsert_members(&db, serde_json::from_str(MEMBERS).unwrap(), repo::now()).await.unwrap();
    let (_, comes_back) = get(&app, "/graph?max=2h").await;
    assert_eq!(geometry(&comes_back), geometry(&third));
}

#[tokio::test]
async fn threshold_changes_marker_shape_and_text() {
    let db = db::open_memory().await.unwrap();
    let now = repo::now();
    let json = format!(
        r#"[{{"deviceId":"a1b2c3d4e5","name":"inside","lastSeenTime":{}}},
            {{"deviceId":"b2c3d4e5f6","name":"past","lastSeenTime":{}}},
            {{"deviceId":"c3d4e5f6a7","name":"far","lastSeenTime":{}}},
            {{"deviceId":"d4e5f6a7b8","name":"nothing"}}]"#,
        now - 600,
        now - 2 * 3600,
        now - 20 * 3600
    );
    repo::upsert_members(&db, serde_json::from_str(&json).unwrap(), now).await.unwrap();
    let app = web::router(AppState {
        db,
        settings: Arc::new(Settings {
            default_max: Duration::from_secs(3600),
            default_lang: zt_activity_watcher::i18n::Lang::Es,
            credit: None,
            ..Settings::default()
        }),
    });
    let (_, html) = get(&app, "/graph").await;
    assert!(html.contains("m-within") && html.contains("m-stale") && html.contains("m-old") && html.contains("m-unknown"));
    assert!(html.contains("dentro del umbral") && html.contains("más allá del triple del umbral"));
}
