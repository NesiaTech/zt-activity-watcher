// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! Read-only guard: only GET and only paths from a closed list.
//! Each client consults it before building the request.

use reqwest::Method;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GuardError {
    #[error("method {0} not allowed (GET only)")]
    Method(String),
    #[error("path not allowed: {0}")]
    Path(String),
}

/// Checks method and path. The allowed paths are patterns with literal segments or `{id}`
/// (a single alphanumeric segment of 1 to 64 characters). Queries and fragments are not accepted in `path`.
pub fn check(allowed: &[&str], method: &Method, path: &str) -> Result<(), GuardError> {
    if method != Method::GET {
        return Err(GuardError::Method(method.to_string()));
    }
    if allowed.iter().any(|pattern| matches(pattern, path)) { Ok(()) } else { Err(GuardError::Path(path.to_string())) }
}

fn matches(pattern: &str, path: &str) -> bool {
    let p: Vec<&str> = pattern.split('/').collect();
    let s: Vec<&str> = path.split('/').collect();
    p.len() == s.len()
        && p.iter().zip(&s).all(|(p, s)| {
            if *p == "{id}" { !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric()) } else { p == s }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROUTES: &[&str] = &["/api/v2/network", "/api/v2/network/{id}/member"];

    #[test]
    fn accepts_get_on_listed_routes() {
        assert!(check(ROUTES, &Method::GET, "/api/v2/network").is_ok());
        assert!(check(ROUTES, &Method::GET, "/api/v2/network/0123456789abcdef/member").is_ok());
    }

    #[test]
    fn rejects_other_methods() {
        for m in [Method::POST, Method::PUT, Method::DELETE, Method::PATCH, Method::HEAD, Method::OPTIONS] {
            assert!(matches!(check(ROUTES, &m, "/api/v2/network"), Err(GuardError::Method(_))), "{m}");
        }
    }

    #[test]
    fn rejects_routes_outside_the_list() {
        for p in [
            "/api/v2/network/0123456789abcdef",
            "/api/v2/network/0123456789abcdef/member/a1b2c3d4e5",
            "/api/v2/network/0123456789abcdef/member/authorize",
            "/api/v2/network/0123456789abcdef/member/a1b2c3d4e5/authorize",
            "/api/v2/network/0123456789abcdef/iam",
            "/api/v2/network//member",
            "/api/v2/network/a/b/member",
            "/api/v2/network/../member",
            "/api/v2/network/x?y=1/member",
            "/api/v2/org",
            "/api/v2/iam/service-account",
            "/api/v2/network/0123456789abcdef/member/",
            "/api/v2/network/",
            "",
        ] {
            assert!(check(ROUTES, &Method::GET, p).is_err(), "{p}");
        }
    }
}
