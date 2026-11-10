// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! The code enforces read-only: the clients reject anything that is not a GET to a path in the list,
//! and against a mock server only GETs to allowed paths arrive.

use axum::{
    Router,
    extract::State,
    http::{HeaderMap, Method, Uri},
    response::IntoResponse,
};
use reqwest::Method as ReqMethod;
use std::sync::{Arc, Mutex};
use zt_activity_watcher::{
    secret::Secret,
    zt::{
        self, ClientError,
        central::{self, CentralClient},
        guard::GuardError,
        local::{self, LocalClient},
    },
};

type Log = Arc<Mutex<Vec<(String, String, bool)>>>;

const MEMBERS: &str = include_str!("fixtures/central_members.json");
const NETWORKS: &str = include_str!("fixtures/central_networks.json");
const STATUS: &str = include_str!("fixtures/local_status.json");
const PEERS: &str = include_str!("fixtures/local_peers.json");

async fn record(State(log): State<Log>, method: Method, uri: Uri, headers: HeaderMap) -> impl IntoResponse {
    let authed = headers.contains_key("authorization") || headers.contains_key("x-zt1-auth");
    log.lock().unwrap().push((method.to_string(), uri.path().to_string(), authed));
    let body = match uri.path() {
        "/api/v2/network" => NETWORKS,
        p if p.starts_with("/api/v2/network/") && p.ends_with("/member") => MEMBERS,
        "/status" => STATUS,
        "/peer" => PEERS,
        _ => "{}",
    };
    ([("content-type", "application/json")], body.to_string())
}

async fn serve() -> (String, Log) {
    let log: Log = Default::default();
    let app = Router::new().fallback(record).with_state(log.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), log)
}

const BAD_METHODS: [ReqMethod; 6] =
    [ReqMethod::POST, ReqMethod::PUT, ReqMethod::DELETE, ReqMethod::PATCH, ReqMethod::HEAD, ReqMethod::OPTIONS];

#[tokio::test]
async fn central_rejects_methods_and_paths_before_sending() {
    // Closed port: if anything were sent, the error would be a connection error and not the guard's.
    let c = CentralClient::new("http://127.0.0.1:9", Secret::new("t".into())).unwrap();
    for m in BAD_METHODS {
        let e = c.execute(m, "/api/v2/network", &[]).await.unwrap_err();
        assert!(matches!(e, ClientError::Guard(GuardError::Method(_))), "{e}");
    }
    for p in [
        "/api/v2/network/0123456789abcdef",
        "/api/v2/network/0123456789abcdef/member/a1b2c3d4e5/authorize",
        "/api/v2/network/0123456789abcdef/member/authorize",
        "/api/v2/network/0123456789abcdef/iam",
        "/api/v2/org",
        "/api/v2/service-account",
        "/api/v2/webhook",
    ] {
        let e = c.execute(ReqMethod::GET, p, &[]).await.unwrap_err();
        assert!(matches!(e, ClientError::Guard(GuardError::Path(_))), "{p}: {e}");
    }
}

#[tokio::test]
async fn local_rejects_methods_and_paths_before_sending() {
    let c = LocalClient::new("http://127.0.0.1:9").unwrap();
    let t = Secret::new("t".into());
    for m in BAD_METHODS {
        let e = c.execute(m, "/status", &t).await.unwrap_err();
        assert!(matches!(e, ClientError::Guard(GuardError::Method(_))), "{e}");
    }
    for p in ["/network", "/network/0123456789abcdef", "/controller", "/peer/a1b2c3d4e5", "/status/x", "/moon"] {
        let e = c.execute(ReqMethod::GET, p, &t).await.unwrap_err();
        assert!(matches!(e, ClientError::Guard(GuardError::Path(_))), "{p}: {e}");
    }
}

#[tokio::test]
async fn mock_central_server_only_receives_get_on_allowed_paths() {
    let (url, log) = serve().await;
    let c = CentralClient::new(&url, Secret::new("fake-token".into())).unwrap();

    let nets = c.list_networks("fake-org").await.unwrap();
    assert_eq!(nets[0].id, "0123456789abcdef");
    let members = c.list_members("0123456789abcdef").await.unwrap();
    assert_eq!(members.len(), 4);

    // Forbidden attempts: they must not reach the server.
    for m in BAD_METHODS {
        let _ = c.execute(m, "/api/v2/network/0123456789abcdef/member", &[]).await;
    }
    let _ = c.execute(ReqMethod::GET, "/api/v2/network/0123456789abcdef/member/a1b2c3d4e5/authorize", &[]).await;

    let log = log.lock().unwrap();
    assert_eq!(log.len(), 2, "{log:?}");
    for (method, path, authed) in log.iter() {
        assert_eq!(method, "GET");
        assert!(central::ALLOWED_ROUTES.iter().any(|r| {
            let (p, r): (Vec<_>, Vec<_>) = (path.split('/').collect(), r.split('/').collect());
            p.len() == r.len() && p.iter().zip(&r).all(|(a, b)| *b == "{id}" || a == b)
        }));
        assert!(authed);
    }
}

#[tokio::test]
async fn mock_local_server_only_receives_get_on_allowed_paths() {
    let (url, log) = serve().await;
    let c = LocalClient::new(&url).unwrap();
    let t = Secret::new("fake-token".into());

    assert!(c.status(&t).await.unwrap().online);
    let peers = c.peers(&t).await.unwrap();
    assert_eq!(peers.len(), 3);
    assert_eq!(peers[0].last_receive_secs(), Some(1_762_790_100));
    assert_eq!(peers[1].last_receive_secs(), None);

    for m in BAD_METHODS {
        let _ = c.execute(m, "/peer", &t).await;
    }
    let _ = c.execute(ReqMethod::GET, "/network", &t).await;

    let log = log.lock().unwrap();
    assert_eq!(log.len(), 2, "{log:?}");
    for (method, path, authed) in log.iter() {
        assert_eq!(method, "GET");
        assert!(local::ALLOWED_ROUTES.contains(&path.as_str()));
        assert!(authed);
    }
}

#[tokio::test]
async fn members_contract_with_a_tolerant_fixture() {
    let members: Vec<central::Member> = serde_json::from_str(MEMBERS).unwrap();
    assert_eq!(members[0].device_id, "a1b2c3d4e5");
    assert_eq!(members[0].last_seen_time, Some(1_794_327_600));
    assert_eq!(members[0].agent_version.as_deref(), Some("v1.16.2"));
    // Real shape (verified 2026-11-10): lastSeenIp is "ip/port" and lastSeen may contain an empty key.
    assert_eq!(members[0].last_seen_ip.as_deref(), Some("203.0.113.10/9993"));
    assert!(members[1].last_seen.contains_key(""));
    assert_eq!(members[0].last_seen.len(), 2);
    // No lastSeenTime, empty strings and unknown fields break nothing.
    assert_eq!(members[2].last_seen_time, None);
    assert_eq!(members[2].last_seen_ip, None);
    assert_eq!(members[2].agent_version, None);
    assert_eq!(members[3].status.as_deref(), Some("rejected"));
}

#[tokio::test]
async fn the_clients_refuse_bases_that_would_expose_the_tokens() {
    // Central: the administrator token never goes over plain http to another machine, nor to a base with a path.
    for base in ["http://central.example", "https://central.example/api/v2/network/x/member/y/authorize?z=", "https://u:p@central.example"]
    {
        let e = CentralClient::new(base, Secret::new("t".into())).unwrap_err();
        assert!(matches!(e, ClientError::InvalidUrl(_)), "{base}: {e}");
        assert_eq!(e.code(), "invalid_url");
    }
    assert!(CentralClient::new("https://central.example", Secret::new("t".into())).is_ok());
    // Local: the token is only sent to this machine.
    for base in ["http://192.0.2.7:9993", "http://zt.example:9993"] {
        assert!(matches!(LocalClient::new(base), Err(ClientError::InvalidUrl(_))), "{base}");
    }
    assert!(LocalClient::new("http://[::1]:9993").is_ok());
}

/// Serves `body` with a `Content-Length` for every path.
async fn serve_body(body: String) -> String {
    let app = Router::new().fallback(move || {
        let body = body.clone();
        async move { ([("content-type", "application/json")], body) }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

#[tokio::test]
async fn oversized_responses_are_rejected() {
    // Announced by Content-Length: rejected before reading the body.
    let url = serve_body(format!("[{}]", " ".repeat(zt::LOCAL_MAX_BODY))).await;
    let e = LocalClient::new(&url).unwrap().peers(&Secret::new("t".into())).await.unwrap_err();
    assert!(matches!(e, ClientError::TooLarge(zt::LOCAL_MAX_BODY)), "{e}");
    assert_eq!(e.code(), "too_large");
    let url = serve_body(format!("[{}]", " ".repeat(zt::CENTRAL_MAX_BODY))).await;
    let e = CentralClient::new(&url, Secret::new("t".into())).unwrap().list_members("0123456789abcdef").await.unwrap_err();
    assert!(matches!(e, ClientError::TooLarge(zt::CENTRAL_MAX_BODY)), "{e}");

    // Chunked, with no length: reading stops at the limit instead of buffering an endless body.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let sent = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = sent.clone();
    tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0u8; 4096];
        let _ = socket.read(&mut request).await;
        let head = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ntransfer-encoding: chunked\r\n\r\n1\r\n[\r\n";
        socket.write_all(head.as_bytes()).await.unwrap();
        let chunk = format!("10000\r\n{}\r\n", " ".repeat(0x10000));
        // Up to 64 MiB, far beyond the limit; the client hangs up long before.
        for _ in 0..1024 {
            if socket.write_all(chunk.as_bytes()).await.is_err() {
                return;
            }
            counter.fetch_add(0x10000, std::sync::atomic::Ordering::Relaxed);
        }
    });
    let e = LocalClient::new(&format!("http://{addr}")).unwrap().peers(&Secret::new("t".into())).await.unwrap_err();
    assert!(matches!(e, ClientError::TooLarge(zt::LOCAL_MAX_BODY)), "{e}");
    assert!(sent.load(std::sync::atomic::Ordering::Relaxed) < 32 * 1024 * 1024, "the client stopped reading");
}

#[tokio::test]
async fn decoding_errors_do_not_quote_the_body() {
    let url = serve_body(r#"[{"address": ["private-value-xyz"], "paths": "198.51.100.77"}]"#.to_string()).await;
    let e = LocalClient::new(&url).unwrap().peers(&Secret::new("t".into())).await.unwrap_err();
    assert!(matches!(e, ClientError::Decode(_)), "{e}");
    assert_eq!(e.code(), "decode");
    let text = format!("{e} {e:?}");
    assert!(!text.contains("private-value-xyz") && !text.contains("198.51.100.77"), "{text}");
    assert!(text.contains("line 1"), "{text}");
}

#[tokio::test]
async fn http_error_status_is_reported_without_headers() {
    let app = Router::new().fallback(|| async { axum::http::StatusCode::UNAUTHORIZED });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let c = CentralClient::new(&format!("http://{addr}"), Secret::new("secret-token-xyz".into())).unwrap();
    let e = c.list_networks("o").await.unwrap_err();
    assert!(matches!(e, ClientError::Status(401)));
    assert!(!format!("{e} {e:?} {c:?}").contains("secret-token-xyz"));
}
