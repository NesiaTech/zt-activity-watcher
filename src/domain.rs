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

/// Inverse of `parse_duration`, to repeat the threshold in links and forms.
pub fn format_duration_param(d: Duration) -> String {
    let s = d.as_secs();
    if s.is_multiple_of(86_400) {
        format!("{}d", s / 86_400)
    } else if s.is_multiple_of(3600) {
        format!("{}h", s / 3600)
    } else if s.is_multiple_of(60) {
        format!("{}m", s / 60)
    } else {
        format!("{s}s")
    }
}

/// Compact form for drawing labels ("5 min", "2 h 5 min", "3 d 2 h"). At most 9 characters.
pub fn format_ago_short(age_secs: i64) -> String {
    let age = age_secs.max(0);
    if age < 60 {
        "<1 min".to_string()
    } else if age < 3600 {
        format!("{} min", age / 60)
    } else if age < 86_400 {
        let (h, m) = (age / 3600, (age % 3600) / 60);
        if m == 0 { format!("{h} h") } else { format!("{h} h {m} min") }
    } else {
        let (d, h) = (age / 86_400, (age % 86_400) / 3600);
        if h == 0 { format!("{d} d") } else { format!("{d} d {h} h") }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freshness {
    /// Seen within the threshold.
    Within,
    /// Seen longer ago than the threshold and at most three times it.
    Stale,
    /// Seen longer ago than three times the threshold.
    Old,
    /// No data.
    Unknown,
}

/// How far in the future a "last seen" time may be and still count as now: clocks drift a little. A time
/// beyond this margin comes from a wrong clock and is treated as unknown.
pub const MAX_CLOCK_SKEW_SECS: i64 = 300;

/// The "last seen" time when it is plausible at `now`: `None` when there is none or when it is more than
/// [`MAX_CLOCK_SKEW_SECS`] in the future.
pub fn plausible_seen(seen: Option<i64>, now: i64) -> Option<i64> {
    seen.filter(|t| t.saturating_sub(now) <= MAX_CLOCK_SKEW_SECS)
}

impl Freshness {
    /// Category of a "last seen" time. A time slightly in the future (within [`MAX_CLOCK_SKEW_SECS`]) counts as
    /// now; one further ahead is [`Freshness::Unknown`].
    pub fn of(seen: Option<i64>, now: i64, max_secs: i64) -> Self {
        match plausible_seen(seen, now) {
            None => Freshness::Unknown,
            Some(t) => {
                let age = now.saturating_sub(t).max(0);
                if age <= max_secs {
                    Freshness::Within
                } else if age <= max_secs.saturating_mul(3) {
                    Freshness::Stale
                } else {
                    Freshness::Old
                }
            }
        }
    }

    pub fn css(self) -> &'static str {
        match self {
            Freshness::Within => "within",
            Freshness::Stale => "stale",
            Freshness::Old => "old",
            Freshness::Unknown => "unknown",
        }
    }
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
    /// Last packet seen by the local zerotier-one (None if there is no data or no service).
    pub local_seen: Option<i64>,
    pub group_id: Option<i64>,
}

impl NodeRow {
    pub fn display_name(&self) -> &str {
        if self.name.trim().is_empty() { &self.device_id } else { &self.name }
    }

    pub fn ips(&self) -> Vec<&str> {
        self.ipv4.iter().chain(&self.ipv6).map(String::as_str).collect()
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
        assert_eq!(format_duration_param(Duration::from_secs(7200)), "2h");
        assert_eq!(format_duration_param(Duration::from_secs(90)), "90s");
        assert_eq!(format_duration_param(Duration::from_secs(86_400)), "1d");
    }

    #[test]
    fn short_time_text() {
        assert_eq!(format_ago_short(5), "<1 min");
        assert_eq!(format_ago_short(125 * 60), "2 h 5 min");
        assert_eq!(format_ago_short(3 * 86_400 + 7200), "3 d 2 h");
    }

    #[test]
    fn freshness_classes() {
        let now = 100_000;
        assert_eq!(Freshness::of(None, now, 3600), Freshness::Unknown);
        assert_eq!(Freshness::of(Some(now - 3600), now, 3600), Freshness::Within);
        assert_eq!(Freshness::of(Some(now - 3601), now, 3600), Freshness::Stale);
        assert_eq!(Freshness::of(Some(now - 10_800), now, 3600), Freshness::Stale);
        assert_eq!(Freshness::of(Some(now - 10_801), now, 3600), Freshness::Old);
        assert_eq!(Freshness::of(Some(now + 50), now, 3600), Freshness::Within);
    }

    #[test]
    fn times_in_the_future_beyond_the_skew_are_unknown() {
        let now = 100_000;
        assert_eq!(Freshness::of(Some(now + MAX_CLOCK_SKEW_SECS), now, 3600), Freshness::Within, "small skew counts as now");
        assert_eq!(Freshness::of(Some(now + MAX_CLOCK_SKEW_SECS + 1), now, 3600), Freshness::Unknown);
        assert_eq!(Freshness::of(Some(now + 3 * 365 * 86_400), now, 3600), Freshness::Unknown, "years ahead");
        assert_eq!(Freshness::of(Some(i64::MAX), now, 3600), Freshness::Unknown);
        assert_eq!(Freshness::of(Some(i64::MIN), now, 3600), Freshness::Old);
        assert_eq!(plausible_seen(Some(now + 10), now), Some(now + 10));
        assert_eq!(plausible_seen(Some(now + 301), now), None);
        assert_eq!(plausible_seen(None, now), None);
    }

    #[test]
    fn ids() {
        assert!(is_device_id("a1b2c3d4e5"));
        assert!(!is_device_id("a1b2c3d4e"));
        assert!(!is_device_id("a1b2c3d4eg"));
        assert!(!is_device_id("a1b2c3d4e5 "));
    }
}
