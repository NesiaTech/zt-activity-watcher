// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! Describes the shape of a JSON (keys, types and formats) without showing identifying values.
//!
//! Used to check the real contract of the APIs without sharing IDs, IPs, names or dates.
//! Concrete values are only listed for a closed list of low-cardinality, non-sensitive keys
//! (`status`, `role`, `kind`, `os`, `arch`), and booleans are shown as they are. Everything else is summarised by
//! format.

use serde_json::Value;
use std::{collections::BTreeMap, net::IpAddr};

/// Keys whose values are shown literally (enumerations, not personal data).
const ENUM_KEYS: &[&str] = &["status", "role", "kind", "os", "arch"];

pub fn describe(root: &Value) -> String {
    let mut out = Vec::new();
    render(&[root], None, 0, &mut out);
    out.join("\n")
}

/// A key that can be printed: identifier-like and not a value in disguise. A key that classifies as an ID, an
/// address, a date or a UUID (`a1b2c3d4e5`, `abcdef0123456789`...) is data even if it looks like an identifier.
fn is_plain_key(k: &str) -> bool {
    let mut c = k.chars();
    matches!(c.next(), Some(f) if f.is_ascii_alphabetic() || f == '_')
        && c.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && classify_string(k) == "other text"
}

pub fn classify_string(s: &str) -> &'static str {
    let is_hex = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_hexdigit());
    if s.trim().is_empty() {
        "empty"
    } else if crate::zt::rfc3339_secs(s).is_some() {
        "RFC 3339 datetime"
    } else if s.len() == 36 && s.split('-').map(str::len).eq([8, 4, 4, 4, 12]) && s.chars().all(|c| c == '-' || c.is_ascii_hexdigit()) {
        "uuid"
    } else if s.len() == 10 && is_hex(s) {
        "10-char hex id"
    } else if s.len() == 16 && is_hex(s) {
        "16-char hex id"
    } else if s.split(':').count() == 6 && s.split(':').all(|p| p.len() == 2 && is_hex(p)) {
        "mac address"
    } else if let Some((ip, _port)) = s.rsplit_once('/').filter(|(_, p)| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())) {
        if ip.parse::<IpAddr>().is_ok() { "ip/port" } else { "other text" }
    } else if let Ok(ip) = s.parse::<IpAddr>() {
        if ip.is_ipv4() { "ipv4" } else { "ipv6" }
    } else if s.matches('.').count() >= 1 && s.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())) {
        "version number"
    } else {
        "other text"
    }
}

fn describe_number(n: &serde_json::Number) -> String {
    if let Some(i) = n.as_i64() {
        let digits = i.unsigned_abs().to_string().len();
        match (i < 0, digits) {
            (true, _) => "negative integer".into(),
            (_, 13) => "integer, 13 digits (looks like epoch milliseconds)".into(),
            (_, 10) => "integer, 10 digits (looks like epoch seconds)".into(),
            _ => "integer".into(),
        }
    } else {
        "decimal number".into()
    }
}

fn pad(indent: usize) -> String {
    "  ".repeat(indent)
}

/// Summarises on one line the scalar values observed at a position.
fn scalars(values: &[&Value], key: Option<&str>) -> Vec<String> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let (mut min_len, mut max_len, mut others) = (usize::MAX, 0usize, 0usize);
    let list_values = key.is_some_and(|k| ENUM_KEYS.contains(&k));
    for v in values {
        let label = match v {
            Value::Null => "null".to_string(),
            Value::Bool(true) => "true".to_string(),
            Value::Bool(false) => "false".to_string(),
            Value::Number(n) => describe_number(n),
            Value::String(s) if list_values && !s.is_empty() && s.len() <= 32 => format!("{s:?}"),
            Value::String(s) => {
                let c = classify_string(s);
                if c == "other text" {
                    others += 1;
                    min_len = min_len.min(s.chars().count());
                    max_len = max_len.max(s.chars().count());
                }
                c.to_string()
            }
            _ => continue,
        };
        *counts.entry(label).or_default() += 1;
    }
    counts
        .into_iter()
        .map(|(label, n)| {
            let base = if label == "other text" && others > 0 { format!("{label} of {min_len} to {max_len} characters") } else { label };
            format!("{n}× {base}")
        })
        .collect()
}

fn presence(present: usize, total: usize) -> String {
    if present < total { format!(", present in {present} of {total}") } else { String::new() }
}

fn render(values: &[&Value], key: Option<&str>, indent: usize, out: &mut Vec<String>) {
    let scalar_lines = scalars(values, key);
    if !scalar_lines.is_empty() {
        out.push(format!("{}{}: {}", pad(indent), key.unwrap_or("(root)"), scalar_lines.join("; ")));
    }

    // Objects
    let objects: Vec<&serde_json::Map<String, Value>> = values.iter().filter_map(|v| v.as_object()).collect();
    if !objects.is_empty() {
        let mut keys: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
        for o in &objects {
            for (k, v) in *o {
                keys.entry(k.as_str()).or_default().push(v);
            }
        }
        let dynamic = !keys.is_empty() && keys.keys().any(|k| !is_plain_key(k));
        if keys.is_empty() {
            out.push(format!("{}{}: empty object ({}×)", pad(indent), key.unwrap_or("(root)"), objects.len()));
        } else if dynamic {
            // Map whose keys are data (for example "ip/port"): keys and values are described separately.
            let key_values: Vec<Value> = keys.keys().map(|k| Value::String((*k).to_string())).collect();
            let key_refs: Vec<&Value> = key_values.iter().collect();
            let key_summary = scalars(&key_refs, None).join("; ");
            out.push(format!("{}{}: map with data as keys ({key_summary})", pad(indent), key.unwrap_or("(root)")));
            let all: Vec<&Value> = keys.values().flatten().copied().collect();
            render(&all, Some("<value>"), indent + 1, out);
        } else {
            out.push(format!("{}{}: object", pad(indent), key.unwrap_or("(root)")));
            for (k, vs) in keys {
                let mut sub = Vec::new();
                render(&vs, Some(k), indent + 1, &mut sub);
                // Key presence: appended to the first line of its block.
                if let Some(first) = sub.first_mut() {
                    first.push_str(&presence(vs.len(), objects.len()));
                }
                out.extend(sub);
            }
        }
    }

    // Arrays
    let arrays: Vec<&Vec<Value>> = values.iter().filter_map(|v| v.as_array()).collect();
    if !arrays.is_empty() {
        let (min, max) = arrays.iter().fold((usize::MAX, 0), |(a, b), x| (a.min(x.len()), b.max(x.len())));
        let items: Vec<&Value> = arrays.iter().flat_map(|a| a.iter()).collect();
        out.push(format!("{}{}: array ({}×), {min} to {max} items", pad(indent), key.unwrap_or("(root)"), arrays.len()));
        if !items.is_empty() {
            render(&items, Some("<item>"), indent + 1, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn classifies_formats() {
        assert_eq!(classify_string(""), "empty");
        assert_eq!(classify_string("2026-11-10T16:20:00Z"), "RFC 3339 datetime");
        assert_eq!(classify_string("2026-11-10 17:20:00.5+01:00"), "RFC 3339 datetime");
        assert_eq!(classify_string("2026-11-10T16:20:00Z[UTC]"), "other text");
        assert_eq!(classify_string("a1b2c3d4e5"), "10-char hex id");
        assert_eq!(classify_string("0123456789abcdef"), "16-char hex id");
        assert_eq!(classify_string("203.0.113.10"), "ipv4");
        assert_eq!(classify_string("2001:db8::1"), "ipv6");
        assert_eq!(classify_string("203.0.113.10/9993"), "ip/port");
        assert_eq!(classify_string("02:00:00:00:00:01"), "mac address");
        assert_eq!(classify_string("1.14.2"), "version number");
        assert_eq!(classify_string("00000000-0000-0000-0000-000000000000"), "uuid");
        assert_eq!(classify_string("server-one"), "other text");
        assert_eq!(classify_string("-1.-1.-1"), "other text");
    }

    #[test]
    fn never_shows_data_values() {
        let secrets = [
            "server-one",
            "203.0.113.10",
            "a1b2c3d4e5",
            "192.0.2.10",
            "ultra-secret-token",
            "0123456789abcdef",
            "2026-11-10T16:20:00Z",
            "198.51.100.7/9993",
        ];
        let v = json!([
            {
                "deviceId": "a1b2c3d4e5", "networkId": "0123456789abcdef", "name": "server-one",
                "description": "ultra-secret-token", "status": "authorized",
                "ipv4Assignments": ["192.0.2.10"], "lastSeenIp": "203.0.113.10",
                "lastSeenTime": "2026-11-10T16:20:00Z",
                "lastSeen": { "198.51.100.7/9993": "2026-11-10T16:20:00Z" },
                "latency": -1, "clock": 1762790400000_i64
            },
            { "deviceId": "b2c3d4e5f6", "name": "", "status": "rejected", "lastSeen": {}, "ipv4Assignments": [] }
        ]);
        let out = describe(&v);
        for s in secrets {
            assert!(!out.contains(s), "leaked «{s}»:\n{out}");
        }
        // It does show the shape and the allowed enumerations.
        for expected in [
            "deviceId",
            "10-char hex id",
            "RFC 3339 datetime",
            "\"authorized\"",
            "\"rejected\"",
            "ipv4",
            "map with data as keys (1× ip/port)",
            "negative integer",
            "epoch milliseconds",
            "present in 1 of 2",
            "empty",
        ] {
            assert!(out.contains(expected), "missing «{expected}»:\n{out}");
        }
    }

    #[test]
    fn keys_that_look_like_data_are_never_printed() {
        let v = json!({ "networks": { "a1b2c3d4e5": { "name": "server-one", "port": 9993 } } });
        let out = describe(&v);
        assert!(!out.contains("a1b2c3d4e5"), "leaked the key:\n{out}");
        assert!(out.contains("networks: map with data as keys (1× 10-char hex id)"), "{out}");
        assert!(out.contains("port"), "the keys of the values are still described:\n{out}");

        // A single data key among ordinary ones turns the whole object into a map: nothing leaks.
        for key in ["abcdef0123456789", "deadbeef00", "00000000-0000-0000-0000-000000000000"] {
            let out = describe(&json!({ "status": "ok", key: 1 }));
            assert!(!out.contains(key), "leaked «{key}»:\n{out}");
        }
        // Ordinary keys are still printed.
        assert!(describe(&json!({ "address": "x", "deviceId": "y" })).contains("deviceId"));
    }

    #[test]
    fn describes_the_fixtures_without_leaking_anything() {
        for (name, content, forbidden) in [
            (
                "members",
                include_str!("../tests/fixtures/central_members.json"),
                &["server-one", "laptop-two", "camera-four", "203.0.113.10", "198.51.100.7", "192.0.2.10", "198.51.100.44", "a1b2c3d4e5"][..],
            ),
            (
                "networks",
                include_str!("../tests/fixtures/central_networks.json"),
                &["example-network", "example-group", "0123456789abcdef"][..],
            ),
            (
                "peers",
                include_str!("../tests/fixtures/local_peers.json"),
                &["198.51.100.7", "b2c3d4e5f6", "198.51.100.8", "198.51.100.9"][..],
            ),
            ("status", include_str!("../tests/fixtures/local_status.json"), &["a1b2c3d4e5"][..]),
        ] {
            let v: Value = serde_json::from_str(content).unwrap();
            let out = describe(&v);
            assert!(!out.is_empty(), "{name}");
            for p in forbidden {
                assert!(!out.contains(p), "{name}: leaked «{p}»\n{out}");
            }
        }
        let members: Value = serde_json::from_str(include_str!("../tests/fixtures/central_members.json")).unwrap();
        let out = describe(&members);
        assert!(out.contains("lastSeenTime: 3× RFC 3339 datetime, present in 3 of 4"), "{out}");
    }
}
