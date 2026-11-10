// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! Development tool: writes /, /graph and /nodes/{id} with synthetic data into a directory,
//! without network or credentials. Usage: `cargo run --example demo_html -- <directory> [es|en]`.

use std::{sync::Arc, time::Duration};
use zt_activity_watcher::{
    db, groups, repo,
    state::{AppState, Settings},
    web,
    zt::central::Member,
};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    use axum::{body::Body, http::Request};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    let dir = std::env::args().nth(1).expect("usage: demo_html <directory> [es|en]");
    let lang = std::env::args().nth(2).unwrap_or_else(|| "es".into());
    std::fs::create_dir_all(&dir)?;
    let db = db::open_memory().await?;
    let now = repo::now();
    let names = [
        "alpha",
        "bravo",
        "charlie",
        "delta",
        "echo",
        "foxtrot",
        "golf",
        "hotel",
        "india",
        "juliet",
        "kilo",
        "lima-with-a-really-long-name",
    ];
    let ages = [60, 600, 3000, 7000, 9000, 20_000, 86_400, 3 * 86_400, 300, 1200, -1, 40_000];
    let members: Vec<Member> = names
        .iter()
        .zip(ages)
        .enumerate()
        .map(|(i, (n, age))| {
            let seen = if age < 0 { String::new() } else { format!(r#","lastSeenTime":{}"#, now - age) };
            serde_json::from_str(&format!(r#"{{"deviceId":"{:010x}","name":"{n}","status":"authorized","ipv4Assignments":["192.0.2.{}"],"agentVersion":"v1.16.2"{seen}}}"#, 0xa1b2c3d4e5u64 + i as u64, 10 + i)).unwrap()
        })
        .collect();
    repo::upsert_members(&db, members, now).await?;
    let a = groups::create(&db, "Servers", "blue").await?;
    let b = groups::create(&db, "Laptops", "pink").await?;
    groups::create(&db, "Empty group", "lime").await?;
    for i in 0..5u64 {
        groups::assign(&db, &format!("{:010x}", 0xa1b2c3d4e5u64 + i), Some(a)).await?;
    }
    for i in 5..8u64 {
        groups::assign(&db, &format!("{:010x}", 0xa1b2c3d4e5u64 + i), Some(b)).await?;
    }
    repo::record_poll(&db, "central", now, Ok(())).await?;
    // Links of the local node (the first one) with the rest: some direct and some without a direct path.
    let links = (1..11u64)
        .map(|i| repo::LocalLink {
            device_id: format!("{:010x}", 0xa1b2c3d4e5u64 + i),
            direct: i % 3 != 0,
            latency_ms: (i % 3 != 0).then_some(15 + 7 * i as i64),
            last_receive: Some(now - 30 * i as i64),
        })
        .collect();
    repo::replace_local_links(&db, Some("a1b2c3d4e5".into()), links, now).await?;
    repo::record_poll(&db, "local", now, Ok(())).await?;
    let app = web::router(AppState {
        db,
        settings: Arc::new(Settings {
            default_max: Duration::from_secs(7200),
            default_lang: zt_activity_watcher::i18n::Lang::Es,
            credit: Some(zt_activity_watcher::config::Credit::default_credit()),
            ..Settings::default()
        }),
    });
    for (name, uri) in [("table.html", "/"), ("graph.html", "/graph"), ("detail.html", "/nodes/a1b2c3d4e5"), ("license.html", "/license")] {
        let r = app
            .clone()
            .oneshot(Request::get(uri).header("host", "127.0.0.1:8080").header("accept-language", lang.as_str()).body(Body::empty())?)
            .await?;
        let body = r.into_body().collect().await?.to_bytes();
        std::fs::write(format!("{dir}/{name}"), body)?;
    }
    Ok(())
}
