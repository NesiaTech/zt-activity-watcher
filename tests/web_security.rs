// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! Cross-cutting web defences: the Host allow list, Fetch Metadata, the same-origin check of writes,
//! the security headers and CSP, and the app's own static files and script.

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

async fn get_with_headers(app: &Router, uri: &str, host: &str) -> (u16, axum::http::HeaderMap, String) {
    let resp = app.clone().oneshot(Request::get(uri).header("host", host).body(Body::empty()).unwrap()).await.unwrap();
    let (status, headers) = (resp.status().as_u16(), resp.headers().clone());
    (status, headers, String::from_utf8(resp.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap())
}

#[tokio::test]
async fn rejects_post_without_origin_or_with_a_foreign_one() {
    let (app, db) = setup().await;
    for origin in [None, Some("http://evil.example"), Some("null"), Some("http://127.0.0.1:9999"), Some("https://127.0.0.1.evil.example")] {
        let (status, _) = send(&app, post_req("/groups", "name=X&color=blue", origin)).await;
        assert_eq!(status, 403, "{origin:?}");
    }
    assert!(groups::list(&db).await.unwrap().is_empty());
    // GET requests are not affected.
    assert_eq!(get(&app, "/graph").await.0, 200);
}

#[tokio::test]
async fn rejects_any_request_with_a_foreign_or_missing_host() {
    let (app, db) = setup().await;
    // DNS rebinding: the page of evil.example talks to this server under its own name.
    let foreign = |method: &str, uri: &str| {
        Request::builder()
            .method(method)
            .uri(uri)
            .header("host", "evil.example")
            .header("origin", "http://evil.example")
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from("name=X&color=blue"))
            .unwrap()
    };
    for (method, uri) in
        [("GET", "/"), ("GET", "/graph"), ("GET", "/nodes/a1b2c3d4e5"), ("GET", "/static/htmx.min.js"), ("POST", "/groups")]
    {
        let (status, body) = send(&app, foreign(method, uri)).await;
        assert_eq!(status, 400, "{method} {uri}");
        assert!(!body.contains("alpha") && body.len() < 100, "{method} {uri}: no data in the reply: {body}");
    }
    let (status, _) = send(&app, Request::get("/").body(Body::empty()).unwrap()).await;
    assert_eq!(status, 400, "a request without Host");
    let (status, _) = send(&app, Request::get("/").header("host", "127.0.0.1:9999").body(Body::empty()).unwrap()).await;
    assert_eq!(status, 400, "another port");
    assert!(groups::list(&db).await.unwrap().is_empty());
}

#[tokio::test]
async fn the_default_loopback_hosts_are_served() {
    let (app, db) = setup().await;
    for host in ["127.0.0.1:8080", "localhost:8080", "[::1]:8080", "LocalHost:8080"] {
        let (status, html) = send(&app, Request::get("/").header("host", host).body(Body::empty()).unwrap()).await;
        assert_eq!((status, html.contains("alpha")), (200, true), "{host}");
        let req = Request::post("/groups")
            .header("host", host)
            .header("origin", format!("http://{host}"))
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from(format!("name={}&color=blue", host.replace([':', '[', ']'], "-"))))
            .unwrap();
        assert_eq!(send(&app, req).await.0, 200, "{host}");
    }
    assert_eq!(groups::list(&db).await.unwrap().len(), 4);
}

#[tokio::test]
async fn without_host_the_uri_authority_is_checked_for_reads_and_writes() {
    // HTTP/2 carries the authority in the URI (`:authority`) and may send no Host header.
    let (app, db) = setup().await;
    let (status, html) = send(&app, Request::get("http://127.0.0.1:8080/").body(Body::empty()).unwrap()).await;
    assert_eq!((status, html.contains("alpha")), (200, true));
    let write = |origin: &str, name: &str| {
        Request::post("http://127.0.0.1:8080/groups")
            .header("origin", origin)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from(format!("name={name}&color=blue")))
            .unwrap()
    };
    assert_eq!(send(&app, write("http://127.0.0.1:8080", "Servers")).await.0, 200, "same origin as the URI authority");
    assert_eq!(send(&app, write("http://localhost:8080", "Other")).await.0, 403, "another allowed host is still another origin");
    assert_eq!(send(&app, write("http://evil.example", "Evil")).await.0, 403);
    let foreign = Request::post("http://evil.example/groups")
        .header("origin", "http://evil.example")
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from("name=Evil&color=blue"))
        .unwrap();
    assert_eq!(send(&app, foreign).await.0, 400, "a foreign URI authority is not allowed");
    let names: Vec<_> = groups::list(&db).await.unwrap().into_iter().map(|g| g.name).collect();
    assert_eq!(names, ["Servers"]);
}

fn fetch(method: &str, uri: &str, site: &str, mode: &str, dest: Option<&str>) -> Request<Body> {
    let mut b = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", HOST)
        .header("sec-fetch-site", site)
        .header("sec-fetch-mode", mode)
        .header("content-type", "application/x-www-form-urlencoded");
    if let Some(d) = dest {
        b = b.header("sec-fetch-dest", d);
    }
    if method == "POST" {
        b = b.header("origin", "http://127.0.0.1:8080");
    }
    b.body(Body::from("name=Cross&color=blue")).unwrap()
}

#[tokio::test]
async fn cross_site_requests_are_rejected_unless_they_are_navigations() {
    let (app, db) = setup().await;
    // Another site can make the browser load /graph as an image, or post a form, with a valid Host.
    for (method, uri, mode, dest) in [
        ("GET", "/graph", "no-cors", Some("image")),
        ("GET", "/nodes", "cors", Some("empty")),
        ("GET", "/", "navigate", Some("iframe")),
        ("POST", "/groups", "navigate", Some("document")),
        ("POST", "/groups", "no-cors", Some("empty")),
    ] {
        let (status, body) = send(&app, fetch(method, uri, "cross-site", mode, dest)).await;
        assert_eq!(status, 403, "{method} {uri} {mode} {dest:?}");
        assert_eq!(body, "petición desde otro sitio no permitida / cross-site request not allowed");
    }
    assert!(groups::list(&db).await.unwrap().is_empty());
    // A link from another site opens the app.
    for dest in [Some("document"), None] {
        let (status, html) = send(&app, fetch("GET", "/graph", "Cross-Site", "navigate", dest)).await;
        assert_eq!((status, html.contains("alpha")), (200, true), "{dest:?}");
    }
    // The app's own requests and those typed by the user are not affected.
    for site in ["same-origin", "same-site", "none"] {
        assert_eq!(send(&app, fetch("GET", "/nodes", site, "cors", Some("empty"))).await.0, 200, "{site}");
    }
    assert_eq!(send(&app, fetch("POST", "/groups", "same-origin", "cors", Some("empty"))).await.0, 200);
    assert_eq!(groups::list(&db).await.unwrap().len(), 1);
}

#[tokio::test]
async fn accepts_referer_without_origin_and_rejects_a_different_host_in_uppercase() {
    let (app, db) = setup().await;
    let req = Request::post("/groups")
        .header("host", HOST)
        .header("referer", "http://127.0.0.1:8080/graph")
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from("name=First&color=blue"))
        .unwrap();
    assert_eq!(send(&app, req).await.0, 200);
    let (status, _) = send(&app, post_req("/groups", "name=Second&color=blue", Some("http://LOCALHOST:8080"))).await;
    assert_eq!(status, 403);
    assert_eq!(groups::list(&db).await.unwrap().len(), 1);
}

/// Whether the markup has an attribute such as ` onclick=` (letters after ` on`, then `=`).
fn has_event_handler_attribute(html: &str) -> bool {
    html.match_indices(" on").any(|(i, _)| {
        let rest = &html[i + 3..];
        let name_len = rest.bytes().take_while(u8::is_ascii_lowercase).count();
        name_len > 0 && rest[name_len..].starts_with('=')
    })
}

#[tokio::test]
async fn every_response_carries_the_security_headers_and_pages_have_no_inline_styles() {
    let (app, db) = setup().await;
    let g = groups::create(&db, "Servers", "violet").await.unwrap();
    groups::assign(&db, "a1b2c3d4e5", Some(g)).await.unwrap();
    let pages = ["/", "/nodes", "/graph", "/graph?edges=0", "/nodes/a1b2c3d4e5", "/license"];
    for uri in pages.into_iter().chain(["/static/app.css", "/static/htmx.min.js", "/static/icon.svg", "/favicon.ico", "/nodes/0000000000"])
    {
        for host in [HOST, "evil.example"] {
            let (_, h, _) = get_with_headers(&app, uri, host).await;
            assert_eq!(h["content-security-policy"], web::CSP, "{uri} {host}");
            assert_eq!((h["x-frame-options"].to_str().unwrap(), h["x-content-type-options"].to_str().unwrap()), ("DENY", "nosniff"));
            assert_eq!(h["referrer-policy"], "same-origin", "{uri} {host}");
        }
    }
    assert!(web::CSP.contains("style-src 'self';") && web::CSP.contains("frame-ancestors 'none'") && !web::CSP.contains("unsafe"));
    for uri in pages {
        let (status, _, html) = get_with_headers(&app, uri, HOST).await;
        assert_eq!(status, 200, "{uri}");
        assert!(!html.contains("style=") && !html.contains("<style"), "{uri}: inline style");
        assert!(html.split("<script").skip(1).all(|t| t.starts_with(r#" src="/static/"#)), "{uri}: inline script");
        assert!(!has_event_handler_attribute(&html), "{uri}: inline event handler");
        let links = html.split(r#"<link rel="stylesheet" href=""#).skip(1).chain(html.split(r#"<link rel="icon" href=""#).skip(1));
        for src in html.split(r#"src=""#).skip(1).chain(links) {
            assert!(src.starts_with("/static/"), "{uri}: external resource {}", &src[..src.find('"').unwrap()]);
        }
    }
    let (_, _, graph) = get_with_headers(&app, "/graph", HOST).await;
    assert!(graph.contains(r#"class="swatch sw-violet""#), "the swatch is a class per palette key");
    let (_, _, page) = get_with_headers(&app, "/", HOST).await;
    assert!(page.contains(r#""allowEval":false"#) && page.contains(r#""allowScriptTags":false"#), "htmx-config");
    assert!(page.contains(r#""includeIndicatorStyles":false"#) && page.contains(r#""selfRequestsOnly":true"#));
}

#[tokio::test]
async fn the_stylesheet_is_served_from_the_binary_with_a_class_per_palette_color() {
    let (app, _db) = setup().await;
    let (status, h, css) = get_with_headers(&app, "/static/app.css", HOST).await;
    assert_eq!((status, h["content-type"].to_str().unwrap()), (200, "text/css; charset=utf-8"));
    for (key, hex) in groups::PALETTE {
        assert!(css.contains(&format!(".sw-{key} {{ background: {hex}; }}")), "missing swatch class for {key}");
    }
}

#[tokio::test]
async fn pages_carry_the_status_region_and_the_own_script() {
    let (app, _db) = setup().await;
    for uri in ["/", "/graph", "/nodes/a1b2c3d4e5", "/license"] {
        let (_, html) = get(&app, uri).await;
        assert!(html.contains(r#"<div id="flash" class="flash" role="status" data-msg-error="No se pudo completar la operación." data-msg-offline="No se pudo contactar con el servidor."></div>"#), "{uri}");
        assert!(html.contains(r#"<script src="/static/app.js" defer></script>"#), "{uri}");
    }
    let (status, h, js) = get_with_headers(&app, "/static/app.js", HOST).await;
    assert_eq!((status, h["content-type"].to_str().unwrap()), (200, "text/javascript; charset=utf-8"));
    for needle in ["htmx:beforeRequest", "htmx:responseError", "htmx:sendError", "data-announce", "aria-disabled", "pendingChange"] {
        assert!(js.contains(needle), "{needle}");
    }
    // A refresh already in flight does not replace the table while the user works in it.
    for needle in ["htmx:beforeSwap", "requestConfig", "e.detail.shouldSwap = false"] {
        assert!(js.contains(needle), "{needle}");
    }
    assert!(!js.contains("eval(") && !js.contains("new Function") && !js.contains("innerHTML"), "no code or markup from strings");
}

#[tokio::test]
async fn the_icon_is_served_from_the_binary_and_answers_the_favicon_path() {
    let (app, _db) = setup().await;
    for uri in ["/", "/graph", "/nodes/a1b2c3d4e5", "/license"] {
        let (_, html) = get(&app, uri).await;
        assert!(html.contains(r#"<link rel="icon" href="/static/icon.svg" type="image/svg+xml">"#), "{uri}");
    }
    let (_, _, icon) = get_with_headers(&app, "/static/icon.svg", HOST).await;
    for uri in ["/static/icon.svg", "/favicon.ico"] {
        let (status, h, body) = get_with_headers(&app, uri, HOST).await;
        assert_eq!((status, h["content-type"].to_str().unwrap()), (200, "image/svg+xml"), "{uri}");
        assert_eq!(body, icon, "{uri}: the same icon");
    }
    assert!(icon.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\"") && icon.contains("#1f5fbf"), "own icon in the accent color");
    // Nothing for the CSP to block, and nothing loaded from elsewhere.
    for needle in ["<script", "<style", "style=", "href", "<image", "url("] {
        assert!(!icon.contains(needle), "{needle}");
    }
}
