// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

//! Opaque type for secrets: never shown in Debug or Display.

#[derive(Clone)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: String) -> Self {
        Self(value)
    }

    /// Only access point to the value. It must only be used when building the authentication header.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(***)")
    }
}

impl std::fmt::Display for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("***")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_and_display_do_not_show_the_value() {
        let s = Secret::new("ultra-secret-value".into());
        assert!(!format!("{s:?}").contains("ultra"));
        assert!(!format!("{s}").contains("ultra"));
        assert!(!format!("{:#?}", Some(&s)).contains("ultra"));
        assert_eq!(s.expose(), "ultra-secret-value");
    }
}
