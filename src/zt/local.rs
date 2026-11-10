// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! Minimal, read-only client for the local zerotier-one API.

use super::{ClientError, LOCAL_MAX_BODY, base_text, guard, local_base, read_json};
use crate::secret::Secret;
use reqwest::{Method, header};
use serde::Deserialize;
use std::time::Duration;

/// Closed list of paths of the local API.
pub const ALLOWED_ROUTES: &[&str] = &["/status", "/peer"];

#[derive(Debug, Clone, Deserialize)]
pub struct Status {
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub online: bool,
    #[serde(default)]
    pub version: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Peer {
    pub address: String,
    #[serde(default)]
    pub role: Option<String>,
    /// Latency in ms; -1 or absent if unknown.
    #[serde(default)]
    pub latency: Option<i64>,
    #[serde(default)]
    pub paths: Vec<PeerPath>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerPath {
    #[serde(default)]
    pub last_receive: i64,
    #[serde(default)]
    pub active: Option<bool>,
    #[serde(default)]
    pub expired: Option<bool>,
}

impl Peer {
    /// PLANET and MOON peers are ZeroTier roots, not nodes of the network.
    pub fn is_network_peer(&self) -> bool {
        !matches!(self.role.as_deref(), Some("PLANET" | "MOON"))
    }

    /// There is at least one active, non-expired direct physical path. A peer without paths is reached through a relay or not at all.
    pub fn is_direct(&self) -> bool {
        self.paths.iter().any(|p| p.active.unwrap_or(true) && !p.expired.unwrap_or(false))
    }

    pub fn latency_ms(&self) -> Option<i64> {
        self.latency.filter(|l| *l >= 0)
    }

    /// Last packet received from this node through any of its paths (epoch in seconds).
    pub fn last_receive_secs(&self) -> Option<i64> {
        self.paths.iter().map(|p| p.last_receive).filter(|ms| *ms > 0).max().map(|ms| ms / 1000)
    }
}

pub struct LocalClient {
    http: reqwest::Client,
    base: String,
}

impl std::fmt::Debug for LocalClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalClient").field("base", &self.base).finish()
    }
}

impl LocalClient {
    /// `base` must pass [`local_base`]: the local token is only sent to this machine.
    pub fn new(base: &str) -> Result<Self, ClientError> {
        let url = local_base(base)?;
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .map_err(ClientError::from_reqwest)?;
        Ok(Self { http, base: base_text(&url) })
    }

    /// Only way to the network. Checks method and path before building the request.
    pub async fn execute(&self, method: Method, path: &str, token: &Secret) -> Result<reqwest::Response, ClientError> {
        guard::check(ALLOWED_ROUTES, &method, path)?;
        let mut auth =
            header::HeaderValue::from_str(token.expose()).map_err(|_| ClientError::Http("invalid local token characters".into()))?;
        auth.set_sensitive(true);
        let resp = self
            .http
            .request(method, format!("{}{}", self.base, path))
            .header("X-ZT1-Auth", auth)
            .send()
            .await
            .map_err(ClientError::from_reqwest)?;
        if !resp.status().is_success() {
            return Err(ClientError::Status(resp.status().as_u16()));
        }
        Ok(resp)
    }

    pub async fn status(&self, token: &Secret) -> Result<Status, ClientError> {
        read_json(self.execute(Method::GET, "/status", token).await?, LOCAL_MAX_BODY).await
    }

    pub async fn peers(&self, token: &Secret) -> Result<Vec<Peer>, ClientError> {
        read_json(self.execute(Method::GET, "/peer", token).await?, LOCAL_MAX_BODY).await
    }
}
