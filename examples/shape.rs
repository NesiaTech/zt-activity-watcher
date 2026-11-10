// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! Shows the SHAPE (keys, types and formats) of the real responses of Central and the local zerotier-one,
//! without identifying values: no IDs, IPs, names or dates (only booleans and the values of a few enumeration
//! keys such as `status` or `os` are shown). Used to check the contract without sharing data.
//!
//! It only does GET on the closed list of paths of the read-only clients. It never prints secrets.
//!
//! Usage: `cargo run --example shape -- [central|local|all]` (default `all`).
//!   Central: ZTAW_CENTRAL_TOKEN and ZTAW_NETWORK_ID (and optionally ZTAW_CENTRAL_URL). ZTAW_ORG_ID is optional for
//!            the app, but GET /api/v2/network needs it: without it that request is skipped, with a message.
//!   Local:   ZTAW_LOCAL_AUTHTOKEN or ZTAW_LOCAL_AUTHTOKEN_FILE (and optionally ZTAW_LOCAL_URL).

use reqwest::Method;
use serde_json::Value;
use zt_activity_watcher::{
    config::default_authtoken_path,
    secret::Secret,
    shape::describe,
    zt::{CENTRAL_MAX_BODY, ClientError, LOCAL_MAX_BODY, central::CentralClient, local::LocalClient, read_json},
};

/// Reads a non-empty environment variable.
fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

fn show(title: &str, result: Result<Value, String>) -> bool {
    println!("== {title}");
    match result {
        Ok(v) => {
            println!("{}\n", describe(&v));
            true
        }
        Err(code) => {
            println!("(failed: {code})\n");
            false
        }
    }
}

async fn json(resp: Result<reqwest::Response, ClientError>, limit: usize) -> Result<Value, String> {
    read_json(resp.map_err(|e| e.code())?, limit).await.map_err(|e| e.code())
}

async fn central() -> bool {
    let (Some(token), Some(network)) = (env("ZTAW_CENTRAL_TOKEN"), env("ZTAW_NETWORK_ID")) else {
        println!("== central\n(skipped: ZTAW_CENTRAL_TOKEN and ZTAW_NETWORK_ID must be set)\n");
        return false;
    };
    let url = env("ZTAW_CENTRAL_URL").unwrap_or_else(|| "https://central.zerotier.com".into());
    let Ok(client) = CentralClient::new(&url, Secret::new(token.trim().to_string())) else {
        println!("== central\n(failed: client)\n");
        return false;
    };
    // The app does not use the list of networks, so without ZTAW_ORG_ID only that request is skipped.
    let a = match env("ZTAW_ORG_ID") {
        Some(org) => {
            let networks = json(client.execute(Method::GET, "/api/v2/network", &[("org-id", &org)]).await, CENTRAL_MAX_BODY).await;
            show("GET /api/v2/network?org-id=<org>", networks)
        }
        None => {
            println!("== GET /api/v2/network?org-id=<org>\n(skipped: ZTAW_ORG_ID is not set; this request needs the organization ID)\n");
            true
        }
    };
    let members = json(client.execute(Method::GET, &format!("/api/v2/network/{network}/member"), &[]).await, CENTRAL_MAX_BODY).await;
    let b = show("GET /api/v2/network/<network>/member", members);
    a && b
}

async fn local() -> bool {
    let token = match (env("ZTAW_LOCAL_AUTHTOKEN"), env("ZTAW_LOCAL_AUTHTOKEN_FILE")) {
        (Some(t), _) => Some(t),
        (None, file) => std::fs::read_to_string(file.map(Into::into).unwrap_or_else(default_authtoken_path)).ok(),
    };
    let Some(token) = token.filter(|t| !t.trim().is_empty()) else {
        println!("== local\n(skipped: could not read the local token; set ZTAW_LOCAL_AUTHTOKEN or ZTAW_LOCAL_AUTHTOKEN_FILE)\n");
        return false;
    };
    let token = Secret::new(token.trim().to_string());
    let url = env("ZTAW_LOCAL_URL").unwrap_or_else(|| "http://127.0.0.1:9993".into());
    let Ok(client) = LocalClient::new(&url) else {
        println!("== local\n(failed: client)\n");
        return false;
    };
    let status = json(client.execute(Method::GET, "/status", &token).await, LOCAL_MAX_BODY).await;
    let peers = json(client.execute(Method::GET, "/peer", &token).await, LOCAL_MAX_BODY).await;
    let a = show("GET /status (local)", status);
    let b = show("GET /peer (local)", peers);
    a && b
}

#[tokio::main]
async fn main() {
    let which = std::env::args().nth(1).unwrap_or_else(|| "all".into());
    let mut ok = true;
    if matches!(which.as_str(), "central" | "all") {
        ok &= central().await;
    }
    if matches!(which.as_str(), "local" | "all") {
        ok &= local().await;
    }
    if !matches!(which.as_str(), "central" | "local" | "all") {
        eprintln!("usage: shape [central|local|all]");
        std::process::exit(2);
    }
    if !ok {
        std::process::exit(1);
    }
}
