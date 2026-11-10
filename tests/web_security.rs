// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! Cross-cutting web defences: the Host allow list, Fetch Metadata, the security headers and CSP, and the
//! app's own static files and script.

use axum::{Router, body::Body, http::Request};
use http_body_util::BodyExt;
use std::{sync::Arc, time::Duration};
use tower::ServiceExt;
use zt_activity_watcher::{
    db::{self, Db},
    repo,
    state::{AppState, Settings},
    web,
    zt::central::Member,
};

const HOST: &str = "127.0.0.1:8080";
// No lastSeenTime: the page text does not depend on the clock.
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

async fn get_with_headers(app: &Router, uri: &str, host: &str) -> (u16, axum::http::HeaderMap, String) {
    let resp = app.clone().oneshot(Request::get(uri).header("host", host).body(Body::empty()).unwrap()).await.unwrap();
    let (status, headers) = (resp.status().as_u16(), resp.headers().clone());
    (status, headers, String::from_utf8(resp.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap())
}

#[tokio::test]
async fn rejects_any_request_with_a_foreign_or_missing_host() {
    let (app, _db) = setup().await;
    // DNS rebinding: the page of evil.example talks to this server under its own name.
    let foreign =
        |uri: &str| Request::get(uri).header("host", "evil.example").header("origin", "http://evil.example").body(Body::empty()).unwrap();
    for uri in ["/", "/nodes", "/nodes/a1b2c3d4e5", "/static/htmx.min.js"] {
        let (status, body) = send(&app, foreign(uri)).await;
        assert_eq!(status, 400, "{uri}");
        assert!(!body.contains("alpha") && body.len() < 100, "{uri}: no data in the reply: {body}");
    }
    let (status, _) = send(&app, Request::get("/").body(Body::empty()).unwrap()).await;
    assert_eq!(status, 400, "a request without Host");
    let (status, _) = send(&app, Request::get("/").header("host", "127.0.0.1:9999").body(Body::empty()).unwrap()).await;
    assert_eq!(status, 400, "another port");
}

#[tokio::test]
async fn the_default_loopback_hosts_are_served() {
    let (app, _db) = setup().await;
    for host in ["127.0.0.1:8080", "localhost:8080", "[::1]:8080", "LocalHost:8080"] {
        let (status, html) = send(&app, Request::get("/").header("host", host).body(Body::empty()).unwrap()).await;
        assert_eq!((status, html.contains("alpha")), (200, true), "{host}");
    }
}

fn fetch(uri: &str, site: &str, mode: &str, dest: Option<&str>) -> Request<Body> {
    let mut b = Request::get(uri).header("host", HOST).header("sec-fetch-site", site).header("sec-fetch-mode", mode);
    if let Some(d) = dest {
        b = b.header("sec-fetch-dest", d);
    }
    b.body(Body::empty()).unwrap()
}

#[tokio::test]
async fn cross_site_requests_are_rejected_unless_they_are_navigations() {
    let (app, _db) = setup().await;
    // Another site can make the browser load a page as an image, or inside a frame, with a valid Host.
    for (uri, mode, dest) in [("/", "no-cors", Some("image")), ("/nodes", "cors", Some("empty")), ("/", "navigate", Some("iframe"))] {
        let (status, body) = send(&app, fetch(uri, "cross-site", mode, dest)).await;
        assert_eq!(status, 403, "{uri} {mode} {dest:?}");
        assert_eq!(body, "petición desde otro sitio no permitida / cross-site request not allowed");
    }
    // A link from another site opens the app.
    for dest in [Some("document"), None] {
        let (status, html) = send(&app, fetch("/", "Cross-Site", "navigate", dest)).await;
        assert_eq!((status, html.contains("alpha")), (200, true), "{dest:?}");
    }
    // The app's own requests and those typed by the user are not affected.
    for site in ["same-origin", "same-site", "none"] {
        assert_eq!(send(&app, fetch("/nodes", site, "cors", Some("empty"))).await.0, 200, "{site}");
    }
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
    let (app, _db) = setup().await;
    let pages = ["/", "/nodes", "/nodes/a1b2c3d4e5"];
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
    let (_, _, page) = get_with_headers(&app, "/", HOST).await;
    assert!(page.contains(r#""allowEval":false"#) && page.contains(r#""allowScriptTags":false"#), "htmx-config");
    assert!(page.contains(r#""includeIndicatorStyles":false"#) && page.contains(r#""selfRequestsOnly":true"#));
}

#[tokio::test]
async fn pages_carry_the_status_region_and_the_own_script() {
    let (app, _db) = setup().await;
    for uri in ["/", "/nodes/a1b2c3d4e5"] {
        let (_, html) = get(&app, uri).await;
        assert!(html.contains(r#"<div id="flash" class="flash" role="status" data-msg-error="No se pudo completar la operación." data-msg-offline="No se pudo contactar con el servidor."></div>"#), "{uri}");
        assert!(html.contains(r#"<script src="/static/app.js" defer></script>"#), "{uri}");
    }
    let (status, h, js) = get_with_headers(&app, "/static/app.js", HOST).await;
    assert_eq!((status, h["content-type"].to_str().unwrap()), (200, "text/javascript; charset=utf-8"));
    for needle in ["htmx:beforeRequest", "htmx:responseError", "htmx:sendError"] {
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
    for uri in ["/", "/nodes/a1b2c3d4e5"] {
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
