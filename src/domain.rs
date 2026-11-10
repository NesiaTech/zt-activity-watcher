// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! Domain types and time utilities.

use std::time::Duration;

/// A ZeroTier node ID is 10 hexadecimal characters.
pub fn is_device_id(s: &str) -> bool {
    s.len() == 10 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Accepts `90`, `90s`, `15m`, `2h`, `7d`. Between 1 second and 365 days.
pub fn parse_duration(s: &str) -> Option<Duration> {
    let s = s.trim();
    if s.is_empty() || !s.is_ascii() {
        return None;
    }
    let (num, mult) = match s.as_bytes()[s.len() - 1] {
        b's' => (&s[..s.len() - 1], 1),
        b'm' => (&s[..s.len() - 1], 60),
        b'h' => (&s[..s.len() - 1], 3600),
        b'd' => (&s[..s.len() - 1], 86_400),
        b'0'..=b'9' => (s, 1),
        _ => return None,
    };
    let n: u64 = num.parse().ok()?;
    let secs = n.checked_mul(mult)?;
    (1..=365 * 86_400).contains(&secs).then(|| Duration::from_secs(secs))
}

/// Node row as shown by the interface.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeRow {
    pub device_id: String,
    pub name: String,
    pub status: Option<String>,
    pub ipv4: Vec<String>,
    pub ipv6: Vec<String>,
    pub agent_version: Option<String>,
    pub os: Option<String>,
    pub arch: Option<String>,
    pub last_seen_time: Option<i64>,
    pub last_seen_ip: Option<String>,
}

impl NodeRow {
    pub fn display_name(&self) -> &str {
        if self.name.trim().is_empty() { &self.device_id } else { &self.name }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(parse_duration("2h"), Some(Duration::from_secs(7200)));
        assert_eq!(parse_duration("15m"), Some(Duration::from_secs(900)));
        assert_eq!(parse_duration("90"), Some(Duration::from_secs(90)));
        assert_eq!(parse_duration("7d"), Some(Duration::from_secs(604_800)));
        for bad in ["", "h", "-1h", "0", "2x", "1.5h", "99999d", "２h"] {
            assert_eq!(parse_duration(bad), None, "{bad}");
        }
    }

    #[test]
    fn ids() {
        assert!(is_device_id("a1b2c3d4e5"));
        assert!(!is_device_id("a1b2c3d4e"));
        assert!(!is_device_id("a1b2c3d4eg"));
        assert!(!is_device_id("a1b2c3d4e5 "));
    }
}
