// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! Shared state of the web layer: the database handle and immutable settings taken from the configuration.

use crate::{config::Credit, db::Db, i18n::Lang};
use std::{sync::Arc, time::Duration};

/// Shared state of the app: the database and immutable configuration values.
#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    pub settings: Arc<Settings>,
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub default_max: Duration,
    /// Language when the request does not indicate any (ZTAW_LANG or system locale).
    pub default_lang: Lang,
    /// Credit line for the footer (`None` hides it).
    pub credit: Option<Credit>,
    /// Accepted values of the `Host` header (lowercase `host:port`), see `Config::allowed_hosts`.
    pub allowed_hosts: Vec<String>,
    /// The local zerotier-one poller runs in this process (`ZTAW_LOCAL_ENABLED`).
    pub local_enabled: bool,
    /// Polling intervals, to tell a stalled poller from a healthy one (`ZTAW_CENTRAL_INTERVAL`, `ZTAW_LOCAL_INTERVAL`).
    pub central_interval: Duration,
    pub local_interval: Duration,
}

impl Default for Settings {
    /// The values of a default configuration listening on `127.0.0.1:8080`.
    fn default() -> Self {
        Settings {
            default_max: Duration::from_secs(2 * 3600),
            default_lang: Lang::En,
            credit: None,
            allowed_hosts: crate::config::allowed_hosts(&crate::config::DEFAULT_BIND, &[]),
            local_enabled: true,
            central_interval: Duration::from_secs(60),
            local_interval: Duration::from_secs(30),
        }
    }
}
