// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

use axum::{Router, body::Body, http::Request};
use http_body_util::BodyExt;
use std::{sync::Arc, time::Duration};
use tower::ServiceExt;
use zt_activity_watcher::{
    db::{self, Db},
    groups,
    i18n::Lang,
    repo,
    state::{AppState, Settings},
    web,
    zt::central::Member,
};

// Neutral names: they must not contain interface words of any language.
const MEMBERS: &str = r#"[
 {"deviceId":"a1b2c3d4e5","name":"alpha","status":"authorized","ipv4Assignments":["192.0.2.1"],"agentVersion":"v1.16.2","os":"linux","arch":"x86_64"},
 {"deviceId":"b2c3d4e5f6","name":"bravo","status":"not_authorized"},
 {"deviceId":"c3d4e5f6a7","name":"charlie","status":"rejected"}
]"#;

async fn setup(default: Lang) -> (Router, Db) {
    let db = db::open_memory().await.unwrap();
    let now = repo::now();
    let json = MEMBERS.replacen(r#""status":"authorized""#, &format!(r#""lastSeenTime":{},"status":"authorized""#, now - 600), 1);
    let members: Vec<Member> = serde_json::from_str(&json).unwrap();
    repo::upsert_members(&db, members, now).await.unwrap();
    repo::record_poll(&db, "central", now, Ok(())).await.unwrap();
    let g = groups::create(&db, "Team", "blue").await.unwrap();
    groups::assign(&db, "a1b2c3d4e5", Some(g)).await.unwrap();
    let app = web::router(AppState {
        db: db.clone(),
        settings: Arc::new(Settings { default_max: Duration::from_secs(7200), default_lang: default, credit: None, ..Settings::default() }),
    });
    (app, db)
}

struct Resp {
    status: u16,
    body: String,
    set_cookie: Option<String>,
    vary: Option<String>,
}

async fn request(app: &Router, req: Request<Body>) -> Resp {
    let r = app.clone().oneshot(req).await.unwrap();
    let h = r.headers().clone();
    Resp {
        status: r.status().as_u16(),
        set_cookie: h.get("set-cookie").map(|v| v.to_str().unwrap().to_string()),
        vary: h.get("vary").map(|v| v.to_str().unwrap().to_string()),
        body: String::from_utf8(r.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap(),
    }
}

async fn get(app: &Router, uri: &str, headers: &[(&str, &str)]) -> Resp {
    let mut b = Request::get(uri).header("host", "127.0.0.1:8080");
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    request(app, b.body(Body::empty()).unwrap()).await
}

const ES: &[&str] = &[
    "Tabla",
    "Grafo",
    "Umbral",
    "Aplicar",
    "Atajos",
    "Visto",
    "visto",
    "sin dato",
    "Sin grupo",
    "Nodos de la red",
    "Nuevo grupo",
    "Crear",
    "Guardar",
    "Borrar",
    "Estado",
    "conexiones",
    "Disponibilidad",
    "hace ",
];
const EN: &[&str] = &[
    "Apply",
    "Shortcuts",
    "No group",
    "No data",
    "Delete",
    "Hide edges",
    "Last seen",
    "Threshold",
    "Network nodes",
    "New group",
    "Availability",
    " ago",
];

fn assert_without(html: &str, tokens: &[&str], what: &str) {
    for t in tokens {
        assert!(!html.contains(t), "{what}: «{t}» appears where it should not");
    }
}

#[tokio::test]
async fn without_headers_the_server_default_language_is_used() {
    let (es, _) = setup(Lang::Es).await;
    let (en, _) = setup(Lang::En).await;
    let r = get(&es, "/", &[]).await;
    assert!(r.body.contains(r#"<html lang="es">"#) && r.body.contains("Nodos de la red"));
    let r = get(&en, "/", &[]).await;
    assert!(r.body.contains(r#"<html lang="en">"#) && r.body.contains("Network nodes"));
}

#[tokio::test]
async fn accept_language_beats_the_server_language() {
    let (app, _) = setup(Lang::Es).await;
    let r = get(&app, "/", &[("accept-language", "en-US,en;q=0.9,es;q=0.8")]).await;
    assert!(r.body.contains("Network nodes"));
    let r = get(&app, "/", &[("accept-language", "es-ES,es;q=0.9")]).await;
    assert!(r.body.contains("Nodos de la red"));
    // An unsupported language falls back to the server's.
    let (app_en, _) = setup(Lang::En).await;
    let r = get(&app_en, "/", &[("accept-language", "fr-FR,fr;q=0.9")]).await;
    assert!(r.body.contains("Network nodes"));
}

#[tokio::test]
async fn cookie_beats_accept_language_and_param_beats_cookie() {
    let (app, _) = setup(Lang::Es).await;
    let r = get(&app, "/", &[("accept-language", "es"), ("cookie", "otra=1; lang=en")]).await;
    assert!(r.body.contains("Network nodes"));
    let r = get(&app, "/?lang=es", &[("accept-language", "en"), ("cookie", "lang=en")]).await;
    assert!(r.body.contains("Nodos de la red"));
}

#[tokio::test]
async fn lang_param_sets_the_cookie_only_if_valid() {
    let (app, _) = setup(Lang::Es).await;
    let r = get(&app, "/?lang=en", &[]).await;
    assert!(r.body.contains("Network nodes"));
    let c = r.set_cookie.expect("must set the cookie");
    assert!(c.starts_with("lang=en;") && c.contains("Path=/") && c.contains("SameSite=Lax"), "{c}");
    for bad in ["/?lang=fr", "/?lang=", "/?lang=en%0d%0aSet-Cookie:x=1", "/?lang=%3Cscript%3E"] {
        let r = get(&app, bad, &[]).await;
        assert!(r.set_cookie.is_none(), "{bad}");
        assert_eq!(r.status, 200);
    }
    assert!(get(&app, "/", &[]).await.vary.unwrap().contains("Accept-Language"));
}

#[tokio::test]
async fn language_selector_marks_the_current_one_and_keeps_the_threshold() {
    let (app, _) = setup(Lang::Es).await;
    let r = get(&app, "/?max=30m", &[("accept-language", "en")]).await;
    assert!(r.body.contains(r#"hreflang="es""#) && r.body.contains(r#"hreflang="en""#));
    assert!(r.body.contains("max=30m&amp;lang=es") || r.body.contains("max=30m&#38;lang=es"));
    let en_link = r.body.split("<a ").find(|a| a.contains(r#"hreflang="en""#)).unwrap();
    assert!(en_link.contains("aria-current"));
}

#[tokio::test]
async fn english_page_has_no_spanish_leftovers_and_vice_versa() {
    let (app, db) = setup(Lang::Es).await;
    // With local data and edges, to also cover the card and the legend.
    let l = |id: &str, direct| repo::LocalLink {
        device_id: id.into(),
        direct,
        latency_ms: direct.then_some(21),
        last_receive: Some(repo::now() - 20),
    };
    repo::replace_local_links(&db, Some("a1b2c3d4e5".into()), vec![l("b2c3d4e5f6", true), l("c3d4e5f6a7", false)], repo::now())
        .await
        .unwrap();
    repo::replace_local_seen(&db, vec![("b2c3d4e5f6".into(), Some(repo::now() - 20))], repo::now()).await.unwrap();
    repo::record_poll(&db, "local", repo::now(), Ok(())).await.unwrap();

    for uri in ["/", "/nodes", "/graph", "/nodes/a1b2c3d4e5", "/nodes/b2c3d4e5f6"] {
        let en = get(&app, uri, &[("accept-language", "en")]).await;
        assert_eq!(en.status, 200, "{uri}");
        assert_without(&en.body, ES, &format!("{uri} in English"));
        let es = get(&app, uri, &[("accept-language", "es")]).await;
        assert_without(&es.body, EN, &format!("{uri} in Spanish"));
    }
    let en = get(&app, "/graph", &[("accept-language", "en")]).await.body;
    assert!(en.contains("Within the threshold (≤ 2h)") && en.contains("Seen by this node") && en.contains("Route from the local node"));
    assert!(en.contains("direct · 21 ms") && en.contains("no direct path") && en.contains("this is the local node"));
    assert!(en.contains("2 edges from the local node."));
    assert!(en.contains("Delete group “Team”?"));
}

#[tokio::test]
async fn poll_errors_are_translated_when_shown() {
    let (app, db) = setup(Lang::Es).await;
    repo::record_poll(&db, "central", repo::now(), Err("connect".into())).await.unwrap();
    repo::record_poll(&db, "local", repo::now(), Err("token_unreadable:PermissionDenied".into())).await.unwrap();
    let es = get(&app, "/nodes", &[]).await.body;
    assert!(es.contains("no se pudo conectar") && es.contains("sin permiso para leer el fichero del token local"));
    let en = get(&app, "/nodes", &[("accept-language", "en")]).await.body;
    assert!(en.contains("could not connect") && en.contains("no permission to read the local token file"));
    assert!(!es.contains("PermissionDenied") && !en.contains("PermissionDenied"), "the Rust error name is not shown");
    // An old stored text that is not a known code is shown as is.
    repo::record_poll(&db, "central", repo::now(), Err("HTTP error: something odd".into())).await.unwrap();
    assert!(get(&app, "/nodes", &[("accept-language", "en")]).await.body.contains("HTTP error: something odd"));
}

#[tokio::test]
async fn form_errors_and_plain_replies_follow_the_language() {
    let (app, _) = setup(Lang::Es).await;
    let post = |uri: &str, form: &str, lang: &str| {
        Request::post(uri)
            .header("host", "127.0.0.1:8080")
            .header("origin", "http://127.0.0.1:8080")
            .header("accept-language", lang.to_string())
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from(form.to_string()))
            .unwrap()
    };
    let r = request(&app, post("/groups", "name=&color=blue", "en")).await;
    assert!(r.body.contains("The group name must be 1 to 40 characters"));
    let r = request(&app, post("/groups", "name=x&color=nope", "es")).await;
    assert!(r.body.contains("El color no pertenece a la paleta"));
    // A group deleted meanwhile: 404 with the current group area and the reason, in the page language.
    let r = request(&app, post("/groups/999/delete", "", "en")).await;
    assert_eq!(r.status, 404);
    assert!(r.body.contains(r#"role="alert">That group no longer exists (it may have been deleted in another tab)."#), "{}", r.body);
    assert!(r.body.contains(r#"<h2 id="groups-h""#) && r.body.contains("<strong>Team</strong>"), "the current groups come with it");
    let r = request(&app, post("/groups/999/move-up", "", "es")).await;
    assert_eq!(r.status, 404);
    assert!(r.body.contains("Ese grupo ya no existe (quizá se borró en otra pestaña)."));
    assert_eq!(request(&app, post("/nodes/0000000000/group", "group=", "es")).await.body, "nodo no encontrado");
    let no_origin = Request::post("/groups").header("host", "127.0.0.1:8080").header("accept-language", "en").body(Body::empty()).unwrap();
    let r = request(&app, no_origin).await;
    assert_eq!((r.status, r.body.as_str()), (403, "origin not allowed"));
    assert_eq!(get(&app, "/nodes/0000000000", &[("accept-language", "en")]).await.body, "node not found");
}

#[tokio::test]
async fn percentage_uses_the_language_format() {
    let (app, _) = setup(Lang::Es).await;
    let es = get(&app, "/nodes/a1b2c3d4e5", &[("accept-language", "es")]).await.body;
    assert!(es.contains("100,0\u{a0}%"), "a non-breaking space before %: {es}");
    let en = get(&app, "/nodes/a1b2c3d4e5", &[("accept-language", "en")]).await.body;
    assert!(en.contains("100.0%") && en.contains("1 of 1"));
}

#[tokio::test]
async fn spanish_wording_uses_plain_terms() {
    let (app, db) = setup(Lang::Es).await;
    repo::replace_local_links(&db, Some("a1b2c3d4e5".into()), vec![], repo::now()).await.unwrap();
    let table = get(&app, "/", &[("accept-language", "es")]).await.body;
    assert!(table.contains(">Autorización</th>") && table.contains(">Visto por última vez (controlador)</th>"));
    let graph = get(&app, "/graph", &[("accept-language", "es")]).await.body;
    assert!(graph.contains("Ocultar conexiones"));
    let graph = get(&app, "/graph", &[("accept-language", "en")]).await.body;
    assert!(graph.contains("Graph of nodes by group") && graph.contains(r#"aria-label="Graph of grouped nodes""#));
    let table = get(&app, "/nodes", &[("accept-language", "en")]).await.body;
    assert!(table.contains(r#"aria-label="Group for alpha""#) && table.contains(">Authorization</th>"));
}
