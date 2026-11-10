// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! The footer credit is configurable: default text with a link, hidden, or custom plain text (always escaped).

use axum::{Router, body::Body, http::Request};
use http_body_util::BodyExt;
use std::{sync::Arc, time::Duration};
use tower::ServiceExt;
use zt_activity_watcher::{
    config::Credit,
    db, repo,
    state::{AppState, Settings},
    web,
    zt::central::Member,
};

async fn app(credit: Option<Credit>) -> Router {
    let db = db::open_memory().await.unwrap();
    let members: Vec<Member> = serde_json::from_str(r#"[{"deviceId":"a1b2c3d4e5","name":"alpha","status":"authorized"}]"#).unwrap();
    repo::upsert_members(&db, members, repo::now()).await.unwrap();
    web::router(AppState {
        db,
        settings: Arc::new(Settings {
            default_max: Duration::from_secs(7200),
            default_lang: zt_activity_watcher::i18n::Lang::En,
            credit,
            ..Settings::default()
        }),
    })
}

async fn get(app: &Router, uri: &str) -> String {
    let r = app.clone().oneshot(Request::get(uri).header("host", "127.0.0.1:8080").body(Body::empty()).unwrap()).await.unwrap();
    String::from_utf8(r.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap()
}

const PAGES: [&str; 3] = ["/", "/graph", "/nodes/a1b2c3d4e5"];

fn footer(html: &str) -> &str {
    &html[html.find("<footer>").expect("no footer")..html.find("</footer>").unwrap()]
}

#[tokio::test]
async fn default_credit_links_nesia_tech_next_to_the_license_notice() {
    let app = app(Some(Credit::default_credit())).await;
    for uri in PAGES {
        let html = get(&app, uri).await;
        let footer = footer(&html);
        assert!(footer.contains("Made in the Atlantic by "), "{uri}");
        // Only the name is the link, to nesia.tech, without leaking the referrer of an internal page and
        // without opening a new tab unannounced.
        assert!(footer.contains(r#"<a href="https://nesia.tech" rel="noreferrer">Nesia Tech</a>"#), "{uri}: {footer}");
        assert!(footer.contains("License: <a href=\"/license?max=2h\">MIT OR Apache-2.0</a>"), "{uri}: {footer}");
        assert_eq!(footer.matches("<a ").count(), 2, "{uri}: the credit link and the license link");
    }
}

#[tokio::test]
async fn the_default_credit_is_translated_and_a_custom_one_is_not() {
    let es =
        |uri: &'static str| Request::get(uri).header("host", "127.0.0.1:8080").header("accept-language", "es").body(Body::empty()).unwrap();
    let body =
        |r: axum::response::Response| async { String::from_utf8(r.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap() };
    let app_default = app(Some(Credit::default_credit())).await;
    let html = body(app_default.oneshot(es("/")).await.unwrap()).await;
    assert!(footer(&html).contains("Hecho en el Atlántico por <a href=\"https://nesia.tech\""), "{}", footer(&html));
    assert!(!html.contains("Made in the Atlantic"));
    let app_custom = app(Some(Credit::plain("Run by Acme"))).await;
    assert!(footer(&body(app_custom.oneshot(es("/")).await.unwrap()).await).contains("Run by Acme"));
}

#[tokio::test]
async fn hiding_the_credit_keeps_the_license_notice() {
    let app = app(None).await;
    for uri in PAGES {
        let html = get(&app, uri).await;
        assert!(!html.contains("nesia.tech") && !html.contains("Nesia Tech"), "{uri}");
        assert!(!html.contains("credit"), "{uri}: not even the class name");
        let footer = footer(&html);
        assert!(footer.contains("MIT OR Apache-2.0") && footer.contains(r#"href="/license"#), "{uri}: {footer}");
        assert_eq!(footer.matches("<a ").count(), 1, "{uri}");
    }
}

#[tokio::test]
async fn custom_credit_is_plain_escaped_text_without_link() {
    let app = app(Some(Credit::plain("Run by <b>Acme</b> & co"))).await;
    let html = get(&app, "/").await;
    assert!(!html.contains("<b>Acme</b>"), "{html}");
    assert!(html.contains("Run by &#60;b&#62;Acme&#60;/b&#62; &#38; co") || html.contains("Run by &lt;b&gt;Acme&lt;/b&gt; &amp; co"));
    assert!(!html.contains("Made in the Atlantic") && !html.contains("nesia.tech"));
    assert_eq!(footer(&html).matches("<a ").count(), 1, "only the license link");
}

#[tokio::test]
async fn htmx_fragments_never_carry_the_footer() {
    let app = app(Some(Credit::default_credit())).await;
    let html = get(&app, "/nodes").await;
    assert!(!html.contains("Nesia Tech") && !html.contains("<footer"));
}

#[tokio::test]
async fn language_selector_lives_in_the_top_menu_not_in_the_footer() {
    let app = app(Some(Credit::default_credit())).await;
    let html = get(&app, "/?max=30m").await;
    let header = &html[html.find("<header>").unwrap()..html.find("</header>").unwrap()];
    assert!(header.contains(r#"hreflang="es""#) && header.contains(r#"hreflang="en""#));
    assert!(!footer(&html).contains("hreflang"), "the footer only carries the credit and the license");
}

#[tokio::test]
async fn license_page_serves_both_license_texts_and_the_third_party_one() {
    let app = app(None).await;
    let html = get(&app, "/license").await;
    assert!(html.contains("MIT License") && html.contains("Copyright (c) 2026 Iván Hernández Cazorla (Nesia Tech)"));
    assert!(html.contains("Apache License") && html.contains("Version 2.0, January 2004"));
    assert!(html.contains("Zero-Clause BSD") && html.contains("HTMX 2.0.4"));
    assert!(html.contains("This program is distributed under either of the following licenses"));
    // It is a normal page: menu and footer included, and the language selector works.
    assert!(html.contains("<header>") && footer(&html).contains("MIT OR Apache-2.0"));
    let es = {
        let r = app
            .clone()
            .oneshot(Request::get("/license").header("host", "127.0.0.1:8080").header("accept-language", "es").body(Body::empty()).unwrap())
            .await
            .unwrap();
        String::from_utf8(r.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap()
    };
    assert!(es.contains("Este programa se distribuye bajo cualquiera de las dos licencias") && es.contains("Licencia: <a"));
    // The legal texts are in English inside a Spanish page.
    assert_eq!(es.matches(r#"<pre class="legal" lang="en">"#).count(), 3);
}

#[tokio::test]
async fn license_page_is_read_only() {
    let app = app(None).await;
    let r = app
        .oneshot(
            Request::post("/license")
                .header("host", "127.0.0.1:8080")
                .header("origin", "http://127.0.0.1:8080")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 405);
}
