// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! Minimal, read-only client for the ZeroTier Central API v2.

use super::{CENTRAL_MAX_BODY, ClientError, base_text, central_base, empty_as_none, guard, is_loopback, lenient_time, read_json};
use crate::secret::Secret;
use reqwest::{Method, header};
use serde::Deserialize;
use std::{collections::HashMap, time::Duration};

/// Closed list of paths. Do not add paths without review (the credential is an administrator one).
pub const ALLOWED_ROUTES: &[&str] = &["/api/v2/network", "/api/v2/network/{id}/member"];

#[derive(Debug, Clone, Deserialize)]
pub struct NetworkList {
    #[serde(default)]
    pub items: Vec<NetworkSummary>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NetworkSummary {
    pub id: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    pub device_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub ipv4_assignments: Vec<String>,
    #[serde(default)]
    pub ipv6_assignments: Vec<String>,
    #[serde(default, deserialize_with = "empty_as_none")]
    pub agent_version: Option<String>,
    /// Last time a controller saw the node (epoch in seconds). It does not mean "online now".
    #[serde(default, deserialize_with = "lenient_time")]
    pub last_seen_time: Option<i64>,
    #[serde(default)]
    pub last_seen: HashMap<String, serde_json::Value>,
    #[serde(default, deserialize_with = "empty_as_none")]
    pub last_seen_ip: Option<String>,
    #[serde(default, deserialize_with = "empty_as_none")]
    pub os: Option<String>,
    #[serde(default, deserialize_with = "empty_as_none")]
    pub arch: Option<String>,
}

pub struct CentralClient {
    http: reqwest::Client,
    base: String,
    token: Secret,
}

impl std::fmt::Debug for CentralClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CentralClient").field("base", &self.base).field("token", &self.token).finish()
    }
}

impl CentralClient {
    /// `base` must pass [`central_base`]: `https` with no path, or `http` only for a loopback test server.
    pub fn new(base: &str, token: Secret) -> Result<Self, ClientError> {
        let url = central_base(base)?;
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .https_only(!is_loopback(&url))
            .user_agent(concat!("zt-activity-watcher/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(ClientError::from_reqwest)?;
        Ok(Self { http, base: base_text(&url), token })
    }

    /// Only way to the network. Checks method and path before building the request.
    pub async fn execute(&self, method: Method, path: &str, query: &[(&str, &str)]) -> Result<reqwest::Response, ClientError> {
        guard::check(ALLOWED_ROUTES, &method, path)?;
        let mut auth = header::HeaderValue::from_str(&format!("Bearer {}", self.token.expose()))
            .map_err(|_| ClientError::Http("invalid token characters".into()))?;
        auth.set_sensitive(true);
        let resp = self
            .http
            .request(method, format!("{}{}", self.base, path))
            .query(query)
            .header(header::AUTHORIZATION, auth)
            .header(header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(ClientError::from_reqwest)?;
        if !resp.status().is_success() {
            return Err(ClientError::Status(resp.status().as_u16()));
        }
        Ok(resp)
    }

    async fn get_json<T: serde::de::DeserializeOwned>(&self, path: &str, query: &[(&str, &str)]) -> Result<T, ClientError> {
        read_json(self.execute(Method::GET, path, query).await?, CENTRAL_MAX_BODY).await
    }

    pub async fn list_networks(&self, org_id: &str) -> Result<Vec<NetworkSummary>, ClientError> {
        Ok(self.get_json::<NetworkList>("/api/v2/network", &[("org-id", org_id)]).await?.items)
    }

    pub async fn list_members(&self, network_id: &str) -> Result<Vec<Member>, ClientError> {
        self.get_json(&format!("/api/v2/network/{network_id}/member"), &[]).await
    }
}
