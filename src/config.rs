// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! Configuration through environment variables. Secrets are read once and live in `Secret`.

use crate::{domain::parse_duration, i18n::Lang, secret::Secret, zt};
use anyhow::{Context, Result, anyhow, bail};
use std::{
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    path::PathBuf,
    time::Duration,
};

#[derive(Debug, Clone)]
pub enum LocalAuth {
    /// Token in an environment variable.
    Env(Secret),
    /// Path to `authtoken.secret`; read at runtime on every query.
    File(PathBuf),
}

impl LocalAuth {
    /// Where the local token comes from, for the log: the name of the variable or the path of the file, never
    /// the token itself.
    pub fn source(&self) -> String {
        match self {
            LocalAuth::Env(_) => "ZTAW_LOCAL_AUTHTOKEN".to_string(),
            LocalAuth::File(path) => path.display().to_string(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct LocalConfig {
    pub enabled: bool,
    pub url: String,
    pub auth: LocalAuth,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub central_token: Secret,
    /// Optional: the app only reads the members of `network_id`, which needs no organization. Validated when set.
    pub org_id: Option<String>,
    pub network_id: String,
    pub central_url: String,
    pub central_interval: Duration,
    pub local_interval: Duration,
    pub default_max: Duration,
    pub retention: Duration,
    pub local: LocalConfig,
    pub bind: SocketAddr,
    pub db_path: PathBuf,
    /// Interface language when the browser does not indicate any.
    pub lang: Lang,
    /// Credit line shown in the footer; `None` hides it.
    pub credit: Option<Credit>,
    /// Accepted values of the `Host` header; see [`allowed_hosts`].
    pub allowed_hosts: Vec<String>,
}

/// Credit line of the footer: some text, optionally followed by a linked name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credit {
    /// Text before the link (the whole credit when there is no link).
    pub before: String,
    /// Text of the link.
    pub label: String,
    /// Link target. `None` renders `before` as plain text.
    pub url: Option<String>,
}

impl Credit {
    /// "Made in the Atlantic by Nesia Tech", with "Nesia Tech" linking to nesia.tech.
    pub fn default_credit() -> Self {
        Credit { before: "Made in the Atlantic by ".into(), label: "Nesia Tech".into(), url: Some("https://nesia.tech".into()) }
    }

    /// A custom credit from `ZTAW_CREDIT`: plain text, with no link.
    pub fn plain(text: &str) -> Self {
        Credit { before: text.to_string(), label: String::new(), url: None }
    }

    /// The credit as plain text, without the link.
    pub fn text(&self) -> String {
        format!("{}{}", self.before, if self.url.is_some() { self.label.as_str() } else { "" })
    }
}

pub const MAX_CREDIT_CHARS: usize = 120;

/// Largest accepted `ZTAW_RETENTION_DAYS` (about ten years).
pub const MAX_RETENTION_DAYS: u64 = 3650;

/// Default base URL of the ZeroTier Central API.
pub const DEFAULT_CENTRAL_URL: &str = "https://central.zerotier.com";

/// Default base URL of the local zerotier-one service.
pub const DEFAULT_LOCAL_URL: &str = "http://127.0.0.1:9993";

/// Default listen address.
pub const DEFAULT_BIND: SocketAddr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 8080));

/// Values of the `Host` header the web server accepts, in lowercase: the loopback names with the listening
/// port (also without it on port 80), the listening address itself and the extra hosts of `ZTAW_ALLOWED_HOSTS`.
/// Requests with any other `Host` are rejected, which defeats DNS rebinding.
pub fn allowed_hosts(bind: &SocketAddr, extra: &[String]) -> Vec<String> {
    let port = bind.port();
    let mut hosts = Vec::new();
    for name in ["127.0.0.1", "localhost", "[::1]"] {
        hosts.push(format!("{name}:{port}"));
        if port == 80 {
            hosts.push(name.to_string());
        }
    }
    hosts.push(bind.to_string());
    hosts.extend(extra.iter().map(|h| h.to_ascii_lowercase()));
    hosts.sort();
    hosts.dedup();
    hosts
}

/// Parses `ZTAW_ALLOWED_HOSTS`: a comma-separated list of `host` or `host:port` values.
fn parse_allowed_hosts(value: &str) -> Result<Vec<String>> {
    let mut hosts = Vec::new();
    for item in value.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if !item.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b)) {
            bail!("ZTAW_ALLOWED_HOSTS must be a comma-separated list of host or host:port values");
        }
        hosts.push(item.to_ascii_lowercase());
    }
    Ok(hosts)
}

/// Default path of `authtoken.secret` according to the ZeroTier documentation.
pub fn default_authtoken_path() -> PathBuf {
    if cfg!(target_os = "macos") {
        PathBuf::from("/Library/Application Support/ZeroTier/One/authtoken.secret")
    } else if cfg!(windows) {
        PathBuf::from(r"C:\ProgramData\ZeroTier\One\authtoken.secret")
    } else {
        PathBuf::from("/var/lib/zerotier-one/authtoken.secret")
    }
}

/// File name of the database inside the data directory.
pub const DB_FILE: &str = "zt-activity-watcher.sqlite";

/// Default data directory (`tech.nesia.zt-activity-watcher` on macOS).
pub fn default_data_dir() -> PathBuf {
    directories::ProjectDirs::from("tech", "nesia", "zt-activity-watcher")
        .map(|d| d.data_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."))
}

impl Config {
    pub fn from_env() -> Result<Self> {
        Self::from_lookup(|k| std::env::var(k).ok(), default_data_dir())
    }

    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>, data_dir: PathBuf) -> Result<Self> {
        let get = |k: &str| lookup(k).filter(|v| !v.trim().is_empty());
        let required = |k: &str| get(k).ok_or_else(|| anyhow!("missing environment variable {k}"));
        let dur = |k: &str, default: &str| -> Result<Duration> {
            let v = get(k).unwrap_or_else(|| default.to_string());
            parse_duration(&v).with_context(|| format!("invalid value in {k} (examples: 30s, 5m, 2h, 7d)"))
        };

        let central_token = Secret::new(required("ZTAW_CENTRAL_TOKEN")?.trim().to_string());
        let org_id = get("ZTAW_ORG_ID");
        let network_id = required("ZTAW_NETWORK_ID")?;
        for (k, v) in [("ZTAW_ORG_ID", org_id.as_deref()), ("ZTAW_NETWORK_ID", Some(network_id.as_str()))] {
            if v.is_some_and(|v| !v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')) {
                bail!("{k} contains invalid characters");
            }
        }

        let retention_days: u64 = match get("ZTAW_RETENTION_DAYS") {
            Some(v) => v.trim().parse().context("invalid value in ZTAW_RETENTION_DAYS")?,
            None => 90,
        };
        if !(1..=MAX_RETENTION_DAYS).contains(&retention_days) {
            bail!("ZTAW_RETENTION_DAYS must be between 1 and {MAX_RETENTION_DAYS}");
        }

        let auth = if let Some(t) = get("ZTAW_LOCAL_AUTHTOKEN") {
            LocalAuth::Env(Secret::new(t.trim().to_string()))
        } else if let Some(p) = get("ZTAW_LOCAL_AUTHTOKEN_FILE") {
            LocalAuth::File(PathBuf::from(p))
        } else {
            LocalAuth::File(default_authtoken_path())
        };
        let enabled = match get("ZTAW_LOCAL_ENABLED").as_deref() {
            None | Some("1") | Some("true") | Some("yes") => true,
            Some("0") | Some("false") | Some("no") => false,
            Some(_) => bail!("ZTAW_LOCAL_ENABLED must be true or false"),
        };

        let bind: SocketAddr = match get("ZTAW_BIND") {
            Some(v) => v.parse().with_context(|| "ZTAW_BIND must look like IP:port, for example 127.0.0.1:8080")?,
            None => DEFAULT_BIND,
        };
        let extra_hosts = match get("ZTAW_ALLOWED_HOSTS") {
            Some(v) => parse_allowed_hosts(&v)?,
            None => Vec::new(),
        };

        // ZTAW_LANG wins; otherwise the system language; if it is not recognised, English.
        let lang = match get("ZTAW_LANG") {
            Some(v) => Lang::parse(&v).with_context(|| "ZTAW_LANG must be es or en")?,
            None => Lang::from_system_locale(|k| get(k)).unwrap_or(Lang::En),
        };

        // ZTAW_CREDIT: unset keeps the default credit, an empty value hides it and any other text replaces it.
        let credit = match lookup("ZTAW_CREDIT") {
            None => Some(Credit::default_credit()),
            Some(v) if v.trim().is_empty() => None,
            Some(v) => {
                let v = v.trim();
                if v.chars().count() > MAX_CREDIT_CHARS || v.chars().any(char::is_control) {
                    bail!(
                        "ZTAW_CREDIT must have at most {MAX_CREDIT_CHARS} characters and no control characters (use an empty value to hide it)"
                    );
                }
                Some(Credit::plain(v))
            }
        };

        let data_dir = get("ZTAW_DATA_DIR").map(PathBuf::from).unwrap_or(data_dir);

        let central_url = get("ZTAW_CENTRAL_URL").unwrap_or_else(|| DEFAULT_CENTRAL_URL.into());
        let central_url = zt::central_base(&central_url).map(|u| u.as_str().trim_end_matches('/').to_string()).map_err(|e| {
            anyhow!(
                "ZTAW_CENTRAL_URL must be an https URL with no path, query, fragment or credentials, such as {DEFAULT_CENTRAL_URL} ({e})"
            )
        })?;
        // The local token is sent to this address: it must not leave the machine.
        let local_url = get("ZTAW_LOCAL_URL").unwrap_or_else(|| DEFAULT_LOCAL_URL.into());
        let local_url = zt::local_base(&local_url).map(|u| u.as_str().trim_end_matches('/').to_string()).map_err(|e| {
            anyhow!("ZTAW_LOCAL_URL must point to this machine (127.0.0.1, ::1 or localhost), such as {DEFAULT_LOCAL_URL} ({e})")
        })?;

        Ok(Config {
            central_token,
            org_id,
            network_id,
            central_url,
            central_interval: dur("ZTAW_POLL_CENTRAL_INTERVAL", "60s")?,
            local_interval: dur("ZTAW_POLL_LOCAL_INTERVAL", "30s")?,
            default_max: dur("ZTAW_SEEN_THRESHOLD", "2h")?,
            retention: Duration::from_secs(retention_days.checked_mul(86_400).context("ZTAW_RETENTION_DAYS is too large")?),
            local: LocalConfig { enabled, url: local_url, auth },
            bind,
            db_path: data_dir.join(DB_FILE),
            lang,
            credit,
            allowed_hosts: allowed_hosts(&bind, &extra_hosts),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn lookup(extra: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let mut m: HashMap<String, String> =
            [("ZTAW_CENTRAL_TOKEN", "test-token"), ("ZTAW_ORG_ID", "test-org"), ("ZTAW_NETWORK_ID", "0123456789abcdef")]
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
        for (k, v) in extra {
            m.insert(k.to_string(), v.to_string());
        }
        move |k| m.get(k).cloned()
    }

    #[test]
    fn default_values() {
        let c = Config::from_lookup(lookup(&[]), PathBuf::from("/tmp/d")).unwrap();
        assert_eq!(c.bind.to_string(), "127.0.0.1:8080");
        assert_eq!(c.retention, Duration::from_secs(90 * 86_400));
        assert_eq!(c.default_max, Duration::from_secs(7200));
        assert!(c.local.enabled);
        assert_eq!(c.db_path, PathBuf::from("/tmp/d/zt-activity-watcher.sqlite"));
    }

    #[test]
    fn default_language_is_ztaw_lang_then_system_locale_then_english() {
        let c = |extra: &[(&str, &str)]| Config::from_lookup(lookup(extra), PathBuf::new());
        assert_eq!(c(&[]).unwrap().lang, Lang::En, "without ZTAW_LANG or a recognisable locale");
        assert_eq!(c(&[("LANG", "es_ES.UTF-8")]).unwrap().lang, Lang::Es);
        assert_eq!(c(&[("LANG", "es_ES.UTF-8"), ("ZTAW_LANG", "en")]).unwrap().lang, Lang::En, "ZTAW_LANG wins");
        assert_eq!(c(&[("LANG", "fr_FR.UTF-8")]).unwrap().lang, Lang::En);
        assert!(c(&[("ZTAW_LANG", "fr")]).is_err());
    }

    #[test]
    fn the_local_token_source_names_the_variable_or_the_file_but_never_the_token() {
        let c = |extra: &[(&str, &str)]| Config::from_lookup(lookup(extra), PathBuf::new()).unwrap().local.auth.source();
        let from_env = c(&[("ZTAW_LOCAL_AUTHTOKEN", "fake-local-token-value"), ("ZTAW_LOCAL_AUTHTOKEN_FILE", "/elsewhere/token")]);
        assert_eq!(from_env, "ZTAW_LOCAL_AUTHTOKEN");
        assert!(!from_env.contains("fake-local-token-value"));
        assert_eq!(c(&[("ZTAW_LOCAL_AUTHTOKEN_FILE", "/elsewhere/token")]), "/elsewhere/token");
        assert_eq!(c(&[]), default_authtoken_path().display().to_string());
    }

    #[test]
    fn data_dir_can_be_overridden() {
        let c = Config::from_lookup(lookup(&[("ZTAW_DATA_DIR", "/elsewhere")]), PathBuf::from("/tmp/d")).unwrap();
        assert_eq!(c.db_path, PathBuf::from("/elsewhere").join(DB_FILE));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn the_default_directory_is_tech_nesia() {
        assert!(default_data_dir().ends_with("Library/Application Support/tech.nesia.zt-activity-watcher"), "{:?}", default_data_dir());
    }

    #[test]
    fn credit_default_hidden_or_custom() {
        let c = |extra: &[(&str, &str)]| Config::from_lookup(lookup(extra), PathBuf::new());
        let default = c(&[]).unwrap().credit.unwrap();
        assert_eq!(default, Credit::default_credit(), "unset keeps the default");
        assert_eq!(default.text(), "Made in the Atlantic by Nesia Tech");
        assert_eq!(default.url.as_deref(), Some("https://nesia.tech"));
        assert_eq!(c(&[("ZTAW_CREDIT", "")]).unwrap().credit, None, "empty hides it");
        assert_eq!(c(&[("ZTAW_CREDIT", "   ")]).unwrap().credit, None, "blank hides it");
        let custom = c(&[("ZTAW_CREDIT", "  Run by Acme  ")]).unwrap().credit.unwrap();
        assert_eq!((custom.text().as_str(), custom.url), ("Run by Acme", None), "custom text is plain, with no link");
        assert!(c(&[("ZTAW_CREDIT", &"x".repeat(MAX_CREDIT_CHARS + 1))]).is_err());
        assert!(c(&[("ZTAW_CREDIT", &"x".repeat(MAX_CREDIT_CHARS))]).is_ok());
        assert!(c(&[("ZTAW_CREDIT", "a\nb")]).is_err());
    }

    #[test]
    fn allowed_hosts_cover_loopback_the_bind_address_and_the_extra_ones() {
        let c = Config::from_lookup(lookup(&[]), PathBuf::new()).unwrap();
        assert_eq!(c.allowed_hosts, ["127.0.0.1:8080", "[::1]:8080", "localhost:8080"]);
        let c = Config::from_lookup(
            lookup(&[("ZTAW_BIND", "192.0.2.5:9000"), ("ZTAW_ALLOWED_HOSTS", " Watcher.Example , watcher.example:443,")]),
            PathBuf::new(),
        )
        .unwrap();
        assert_eq!(
            c.allowed_hosts,
            ["127.0.0.1:9000", "192.0.2.5:9000", "[::1]:9000", "localhost:9000", "watcher.example", "watcher.example:443"]
        );
        let on_80: SocketAddr = "127.0.0.1:80".parse().unwrap();
        assert!(allowed_hosts(&on_80, &[]).contains(&"localhost".to_string()), "port 80 is omitted by browsers");
        assert!(Config::from_lookup(lookup(&[("ZTAW_ALLOWED_HOSTS", "evil.example/path")]), PathBuf::new()).is_err());
    }

    #[test]
    fn the_org_id_is_optional_but_checked_when_set() {
        let c = |org: &str| Config::from_lookup(lookup(&[("ZTAW_ORG_ID", org)]), PathBuf::new());
        assert_eq!(c("").unwrap().org_id, None, "empty counts as unset");
        assert_eq!(Config::from_lookup(lookup(&[]), PathBuf::new()).unwrap().org_id.as_deref(), Some("test-org"));
        let err = c("bad org/id").unwrap_err().to_string();
        assert!(err.contains("ZTAW_ORG_ID") && !err.contains("bad org"), "{err}");
        let without: HashMap<&str, &str> = [("ZTAW_CENTRAL_TOKEN", "test-token"), ("ZTAW_NETWORK_ID", "0123456789abcdef")].into();
        let c = Config::from_lookup(|k| without.get(k).map(|v| v.to_string()), PathBuf::new()).unwrap();
        assert_eq!(c.org_id, None);
    }

    #[test]
    fn missing_token_errors_without_values() {
        let err = Config::from_lookup(|_| None, PathBuf::new()).unwrap_err().to_string();
        assert!(err.contains("ZTAW_CENTRAL_TOKEN"));
    }

    #[test]
    fn config_debug_does_not_leak_the_token() {
        let c = Config::from_lookup(lookup(&[]), PathBuf::new()).unwrap();
        assert!(!format!("{c:?}").contains("test-token"));
    }

    #[test]
    fn retention_is_bounded() {
        let c = |days: &str| Config::from_lookup(lookup(&[("ZTAW_RETENTION_DAYS", days)]), PathBuf::new());
        assert_eq!(c("3650").unwrap().retention, Duration::from_secs(3650 * 86_400));
        for bad in ["0", "3651", "18446744073709551615", "-1", "1e3"] {
            assert!(c(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn central_url_must_be_https_without_a_path() {
        let c = |url: &str| Config::from_lookup(lookup(&[("ZTAW_CENTRAL_URL", url)]), PathBuf::new());
        assert_eq!(Config::from_lookup(lookup(&[]), PathBuf::new()).unwrap().central_url, "https://central.zerotier.com");
        assert_eq!(c("https://central.example/").unwrap().central_url, "https://central.example");
        assert_eq!(c("http://127.0.0.1:8081").unwrap().central_url, "http://127.0.0.1:8081", "plain http only for a local test server");
        for bad in
            ["http://central.zerotier.com", "https://central.zerotier.com/api/v2/network/x?y=", "https://a:b@central.example", "nope"]
        {
            let err = c(bad).unwrap_err().to_string();
            assert!(err.contains("ZTAW_CENTRAL_URL"), "{bad}: {err}");
        }
    }

    #[test]
    fn local_url_must_be_loopback() {
        let c = |url: &str| Config::from_lookup(lookup(&[("ZTAW_LOCAL_URL", url)]), PathBuf::new());
        assert_eq!(Config::from_lookup(lookup(&[]), PathBuf::new()).unwrap().local.url, "http://127.0.0.1:9993");
        assert_eq!(c("http://[::1]:9993/").unwrap().local.url, "http://[::1]:9993");
        assert_eq!(c("http://localhost:9993").unwrap().local.url, "http://localhost:9993");
        for bad in ["http://192.0.2.7:9993", "http://zt.example:9993", "http://127.0.0.1:9993/status"] {
            let err = c(bad).unwrap_err().to_string();
            assert!(err.contains("ZTAW_LOCAL_URL"), "{bad}: {err}");
        }
    }

    #[test]
    fn validates_inputs() {
        assert!(Config::from_lookup(lookup(&[("ZTAW_BIND", "not-an-address")]), PathBuf::new()).is_err());
        assert!(Config::from_lookup(lookup(&[("ZTAW_RETENTION_DAYS", "0")]), PathBuf::new()).is_err());
        assert!(Config::from_lookup(lookup(&[("ZTAW_SEEN_THRESHOLD", "xx")]), PathBuf::new()).is_err());
        assert!(Config::from_lookup(lookup(&[("ZTAW_NETWORK_ID", "a/b")]), PathBuf::new()).is_err());
    }
}
