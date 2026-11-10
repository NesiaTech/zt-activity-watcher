// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! Read-only ZeroTier clients.

pub mod central;
pub mod guard;
pub mod local;

use guard::GuardError;
use url::{Host, Url};

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("request rejected by the read-only client: {0}")]
    Guard(#[from] GuardError),
    #[error("HTTP error: {0}")]
    Http(String),
    #[error("timed out")]
    Timeout,
    #[error("could not connect")]
    Connect,
    #[error("response with status {0}")]
    Status(u16),
    #[error("unreadable response: {0}")]
    Decode(String),
    #[error("invalid base URL: {0}")]
    InvalidUrl(&'static str),
    #[error("response larger than {0} bytes")]
    TooLarge(usize),
}

impl ClientError {
    /// Stable code to store and translate when displaying it (see `Tr::poll_error`).
    pub fn code(&self) -> String {
        match self {
            ClientError::Guard(_) => "guard".into(),
            ClientError::Http(_) => "http".into(),
            ClientError::Timeout => "timeout".into(),
            ClientError::Connect => "connect".into(),
            ClientError::Status(s) => format!("status:{s}"),
            ClientError::Decode(_) => "decode".into(),
            ClientError::InvalidUrl(_) => "invalid_url".into(),
            ClientError::TooLarge(_) => "too_large".into(),
        }
    }

    /// Converts a reqwest error without carrying headers along (only the summarised cause).
    pub(crate) fn from_reqwest(e: reqwest::Error) -> Self {
        let e = e.without_url();
        if e.is_timeout() {
            ClientError::Timeout
        } else if e.is_connect() {
            ClientError::Connect
        } else if e.is_decode() {
            ClientError::Decode(e.to_string())
        } else {
            ClientError::Http(e.to_string())
        }
    }
}

/// Largest response body accepted from Central. A large network is a few MB; more means something is wrong.
pub const CENTRAL_MAX_BODY: usize = 32 * 1024 * 1024;

/// Largest response body accepted from the local zerotier-one service.
pub const LOCAL_MAX_BODY: usize = 4 * 1024 * 1024;

/// Reads the body of `resp`, giving up as soon as it would exceed `limit` bytes (the whole body is never
/// buffered when it is too large).
pub async fn read_body(mut resp: reqwest::Response, limit: usize) -> Result<Vec<u8>, ClientError> {
    if resp.content_length().is_some_and(|n| n > limit as u64) {
        return Err(ClientError::TooLarge(limit));
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(ClientError::from_reqwest)? {
        if body.len() + chunk.len() > limit {
            return Err(ClientError::TooLarge(limit));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Reads a JSON body of at most `limit` bytes. A decoding error only keeps its category and position: serde's
/// own message can quote parts of the body.
pub async fn read_json<T: serde::de::DeserializeOwned>(resp: reqwest::Response, limit: usize) -> Result<T, ClientError> {
    let body = read_body(resp, limit).await?;
    serde_json::from_slice(&body).map_err(|e| {
        let kind = match e.classify() {
            serde_json::error::Category::Io => "read error",
            serde_json::error::Category::Syntax => "invalid JSON",
            serde_json::error::Category::Data => "unexpected JSON content",
            serde_json::error::Category::Eof => "truncated JSON",
        };
        ClientError::Decode(format!("{kind} at line {} column {}", e.line(), e.column()))
    })
}

/// The host of `url` is this machine: `localhost`, an address in 127.0.0.0/8 or `::1`.
pub fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// A base URL: `http` or `https`, with a host, without credentials, path (other than `/`), query or fragment.
/// The clients append the allowed paths to it, so anything else in the base would change what is requested.
fn parse_base(raw: &str) -> Result<Url, ClientError> {
    let url = Url::parse(raw.trim()).map_err(|_| ClientError::InvalidUrl("not a valid URL"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(ClientError::InvalidUrl("the scheme must be https (or http)"));
    }
    if url.host().is_none() {
        return Err(ClientError::InvalidUrl("there is no host"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(ClientError::InvalidUrl("credentials are not allowed in the URL"));
    }
    if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
        return Err(ClientError::InvalidUrl("a path, query or fragment is not allowed"));
    }
    Ok(url)
}

/// Base URL of Central: `https`, or `http` only for a loopback host (local test servers), so the administrator
/// token never travels in clear over the network.
pub fn central_base(raw: &str) -> Result<Url, ClientError> {
    let url = parse_base(raw)?;
    if url.scheme() != "https" && !is_loopback(&url) {
        return Err(ClientError::InvalidUrl("Central must be reached over https"));
    }
    Ok(url)
}

/// Base URL of the local zerotier-one: only a loopback host, so the local token never leaves the machine.
pub fn local_base(raw: &str) -> Result<Url, ClientError> {
    let url = parse_base(raw)?;
    if !is_loopback(&url) {
        return Err(ClientError::InvalidUrl("the host is not a loopback address"));
    }
    Ok(url)
}

/// The base as text without the trailing `/`, ready to append a path.
fn base_text(url: &Url) -> String {
    url.as_str().trim_end_matches('/').to_string()
}

/// Seconds since the Unix epoch of an RFC 3339 date and time, such as `2026-11-10T16:20:00Z` or
/// `2026-11-10 17:20:00.5+01:00`: `T`, `t` or a space between date and time, `Z`, `z` or `+hh:mm`/`-hh:mm` as the
/// offset. The fraction of a second is dropped and a leap second (`:60`) counts as `:59`. Anything else is `None`,
/// including surrounding spaces, RFC 9557 annotations (`[Europe/Madrid]`) and other ISO 8601 forms.
pub(crate) fn rfc3339_secs(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    let num = |at: usize, len: usize| -> Option<i64> {
        let digits = b.get(at..at + len)?;
        digits.iter().all(u8::is_ascii_digit).then(|| digits.iter().fold(0, |n, d| n * 10 + i64::from(d - b'0')))
    };
    let is = |at: usize, set: &[u8]| b.get(at).is_some_and(|c| set.contains(c));
    if !(is(4, b"-") && is(7, b"-") && is(10, b"Tt ") && is(13, b":") && is(16, b":")) {
        return None;
    }
    let (year, month, day) = (num(0, 4)?, num(5, 2)?, num(8, 2)?);
    let (hour, minute, second) = (num(11, 2)?, num(14, 2)?, num(17, 2)?);
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let mut end = 19;
    if is(end, b".") {
        let digits = b[end + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
        if digits == 0 {
            return None;
        }
        end += 1 + digits;
    }
    let offset = match &b[end..] {
        [b'Z' | b'z'] => 0,
        [sign @ (b'+' | b'-'), _, _, b':', _, _] => {
            let (h, m) = (num(end + 1, 2)?, num(end + 4, 2)?);
            if h > 23 || m > 59 {
                return None;
            }
            if *sign == b'-' { -(h * 3600 + m * 60) } else { h * 3600 + m * 60 }
        }
        _ => return None,
    };
    // The calendar check (month lengths, leap years) and the day count come from jiff. Civil time covers the years
    // 0000 to 9999 whole, whatever the offset.
    let to_i8 = |n: i64| i8::try_from(n).ok();
    let civil = jiff::civil::DateTime::new(
        i16::try_from(year).ok()?,
        to_i8(month)?,
        to_i8(day)?,
        to_i8(hour)?,
        to_i8(minute)?,
        to_i8(second.min(59))?,
        0,
    )
    .ok()?;
    Some(civil.duration_since(jiff::civil::DateTime::constant(1970, 1, 1, 0, 0, 0, 0)).as_secs() - offset)
}

/// Lenient date deserializer: accepts RFC 3339 or a number (epoch in seconds or milliseconds).
/// Anything else, or epoch 0, is treated as "no data".
pub(crate) fn lenient_time<'de, D>(d: D) -> Result<Option<i64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::Deserialize;
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Raw {
        Text(String),
        Num(f64),
        Other(serde::de::IgnoredAny),
    }
    let secs = match Option::<Raw>::deserialize(d)? {
        Some(Raw::Text(s)) => rfc3339_secs(s.trim()),
        Some(Raw::Num(n)) if n > 0.0 => Some(if n > 1.0e11 { (n / 1000.0) as i64 } else { n as i64 }),
        _ => None,
    };
    Ok(secs.filter(|s| *s > 86_400))
}

pub(crate) fn empty_as_none<'de, D>(d: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::Deserialize;
    Ok(Option::<String>::deserialize(d)?.filter(|s| !s.trim().is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[test]
    fn central_base_requires_https_except_on_loopback() {
        for ok in [
            "https://central.zerotier.com",
            "https://central.zerotier.com/",
            "https://central.example:8443",
            "http://127.0.0.1:9",
            "http://localhost:8080",
            "http://[::1]:80",
        ] {
            assert!(central_base(ok).is_ok(), "{ok}");
        }
        assert_eq!(base_text(&central_base("https://central.zerotier.com/").unwrap()), "https://central.zerotier.com");
        for bad in [
            "http://central.zerotier.com",
            "http://192.0.2.1",
            "ftp://central.zerotier.com",
            "https://central.zerotier.com/api/v2",
            "https://central.zerotier.com/?x=1",
            "https://central.zerotier.com/#x",
            "https://user:pass@central.zerotier.com",
            "https://user@central.zerotier.com",
            "central.zerotier.com",
            "",
        ] {
            assert!(matches!(central_base(bad), Err(ClientError::InvalidUrl(_))), "{bad}");
        }
    }

    #[test]
    fn local_base_only_accepts_loopback_hosts() {
        for ok in ["http://127.0.0.1:9993", "http://127.1.2.3:9993/", "http://localhost:9993", "http://[::1]:9993", "HTTP://LOCALHOST:9993"]
        {
            assert!(local_base(ok).is_ok(), "{ok}");
        }
        for bad in [
            "http://192.0.2.1:9993",
            "http://10.0.0.1:9993",
            "http://localhost.example:9993",
            "http://[::ffff:192.0.2.1]:9993",
            "http://0.0.0.0:9993",
            "http://127.0.0.1:9993/peer",
            "http://u:p@127.0.0.1:9993",
        ] {
            assert!(matches!(local_base(bad), Err(ClientError::InvalidUrl(_))), "{bad}");
        }
    }

    #[test]
    fn rfc3339_accepts_the_forms_of_the_standard() {
        for ok in [
            "2026-11-10T16:20:00Z",
            "2026-11-10t16:20:00z",
            "2026-11-10 16:20:00Z",
            "2026-11-10T16:20:00.5Z",
            "2026-11-10T16:20:00.123456789012Z",
            "2026-11-10T16:20:00+00:00",
            "2026-11-10T16:20:00-00:00",
            "2026-11-10T17:20:00+01:00",
            "2026-11-10T10:50:00-05:30",
            "2026-11-11T16:19:00+23:59",
        ] {
            assert_eq!(rfc3339_secs(ok), Some(1_794_327_600), "{ok}");
        }
        assert_eq!(rfc3339_secs("2016-12-31T23:59:60Z"), Some(1_483_228_799), "a leap second counts as :59");
        assert_eq!(rfc3339_secs("2024-02-29T00:00:00Z"), Some(1_709_164_800));
        assert_eq!(rfc3339_secs("1969-12-31T23:59:59.9Z"), Some(-1), "the fraction is dropped, not rounded");
        assert_eq!(rfc3339_secs("0000-01-01T00:00:00Z"), Some(-62_167_219_200));
        assert_eq!(rfc3339_secs("9999-12-31T23:59:59Z"), Some(253_402_300_799), "the whole of year 9999");
    }

    #[test]
    fn rfc3339_rejects_everything_else() {
        for bad in [
            "",
            "2026-11-10",
            "2026-11-10T16:20:00",
            "2026-11-10T16:20Z",
            "2026-11-10_16:20:00Z",
            " 2026-11-10T16:20:00Z",
            "2026-11-10T16:20:00Z ",
            "2026-11-10T16:20:00.Z",
            "2026-11-10T16:20:00,5Z",
            "2026-11-10T16:20:00+0100",
            "2026-11-10T16:20:00+01",
            "2026-11-10T16:20:00+01:00:30",
            "2026-11-10T16:20:00+24:00",
            "2026-11-10T16:20:00Z[UTC]",
            "2026-11-10T17:20:00+01:00[Europe/Madrid]",
            "20261110T162000Z",
            "+002026-11-10T16:20:00Z",
            "2026-1-10T16:20:00Z",
            "2026-02-29T00:00:00Z",
            "2026-04-31T00:00:00Z",
            "2026-11-10T24:00:00Z",
            "2026-11-10T16:60:00Z",
            "2026-11-10T16:20:61Z",
            "2026-11-10T16:20:00\u{e9}",
            "2026-11-10T16:20:00\u{2212}01:00",
        ] {
            assert_eq!(rfc3339_secs(bad), None, "{bad:?}");
        }
    }

    #[derive(Deserialize)]
    struct T {
        #[serde(default, deserialize_with = "lenient_time")]
        t: Option<i64>,
    }

    fn parse(json: &str) -> Option<i64> {
        serde_json::from_str::<T>(json).unwrap().t
    }

    #[test]
    fn lenient_time_accepts_rfc3339_and_epochs_and_ignores_the_rest() {
        assert_eq!(parse(r#"{"t":"2026-11-10T16:20:00Z"}"#), Some(1_794_327_600));
        assert_eq!(parse(r#"{"t":" 2026-11-10T17:20:00.250+01:00\n"}"#), Some(1_794_327_600), "surrounding spaces are trimmed");
        assert_eq!(parse(r#"{"t":"2026-11-10T16:20:00Z[UTC]"}"#), None);
        assert_eq!(parse(r#"{"t":1794327600}"#), Some(1_794_327_600));
        assert_eq!(parse(r#"{"t":1794327600000}"#), Some(1_794_327_600), "milliseconds are normalised");
        // "Never seen" can show up as the epoch (zero, or the 1970 date).
        assert_eq!(parse(r#"{"t":"1970-01-01T00:00:00Z"}"#), None);
        assert_eq!(parse(r#"{"t":0}"#), None);
        assert_eq!(parse(r#"{"t":-5}"#), None);
        assert_eq!(parse(r#"{"t":"garbage"}"#), None);
        assert_eq!(parse(r#"{"t":null}"#), None);
        assert_eq!(parse(r#"{"t":[1]}"#), None);
        assert_eq!(parse(r#"{}"#), None);
    }
}
