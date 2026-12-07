//! Bearer authentication header construction.
//!
//! A key comes from one of two places, in this order: the `api_key`
//! setting (a [`Secret`], trimmed at use) or, when that is blank, the
//! environment variable named by `api_key_env`. Both blank means "no
//! Authorization header", which is what keyless LAN vLLM deployments
//! expect. A key never reaches logs or `Debug` output.

use std::fmt;

/// An API key that never prints itself: `Debug` renders `Secret(set)`
/// or `Secret(unset)`, so settings structs holding one can be logged.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(raw: impl Into<String>) -> Self {
        Self(raw.into())
    }

    /// The key as sent on the wire (trimmed); `None` when blank, i.e.
    /// "no key configured".
    pub fn trimmed(&self) -> Option<&str> {
        let key = self.0.trim();
        (!key.is_empty()).then_some(key)
    }

    pub fn is_set(&self) -> bool {
        self.trimmed().is_some()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.is_set() {
            "Secret(set)"
        } else {
            "Secret(unset)"
        })
    }
}

impl From<String> for Secret {
    fn from(raw: String) -> Self {
        Secret::new(raw)
    }
}

impl From<&str> for Secret {
    fn from(raw: &str) -> Self {
        Secret::new(raw)
    }
}

/// `Authorization: Bearer <key>` for `api_key` when it is set, else
/// for the variable named by `api_key_env`; empty when both are blank,
/// so callers can splice the vector straight into a request.
pub fn bearer_headers_for(api_key: &Secret, api_key_env: &str) -> Vec<(String, String)> {
    let from_env = || std::env::var(api_key_env).ok();
    let key = api_key
        .trimmed()
        .map(str::to_string)
        .or_else(from_env)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    key.map(|key| vec![("Authorization".to_string(), format!("Bearer {key}"))])
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(key: &str) -> (String, String) {
        ("Authorization".to_string(), format!("Bearer {key}"))
    }

    #[test]
    fn env_key_is_trimmed_and_blank_means_no_header() {
        std::env::set_var("IOR_NET_TEST_KEY", " sekret ");
        assert_eq!(
            bearer_headers_for(&Secret::default(), "IOR_NET_TEST_KEY"),
            vec![header("sekret")]
        );
        std::env::set_var("IOR_NET_TEST_KEY", "   ");
        assert!(bearer_headers_for(&Secret::default(), "IOR_NET_TEST_KEY").is_empty());
        std::env::remove_var("IOR_NET_TEST_KEY");
        assert!(bearer_headers_for(&Secret::default(), "IOR_NET_TEST_KEY").is_empty());
        assert!(bearer_headers_for(&Secret::default(), "IOR_NET_NEVER_SET").is_empty());
    }

    #[test]
    fn configured_key_wins_over_the_environment() {
        std::env::set_var("IOR_NET_PRIORITY_KEY", "from-env");
        let headers = bearer_headers_for(&Secret::new(" from-config "), "IOR_NET_PRIORITY_KEY");
        assert_eq!(headers, vec![header("from-config")]);
        std::env::remove_var("IOR_NET_PRIORITY_KEY");
    }

    #[test]
    fn blank_configured_key_falls_back_to_the_environment() {
        std::env::set_var("IOR_NET_FALLBACK_KEY", "from-env");
        for blank in ["", "  \t"] {
            assert_eq!(
                bearer_headers_for(&Secret::new(blank), "IOR_NET_FALLBACK_KEY"),
                vec![header("from-env")]
            );
        }
        std::env::remove_var("IOR_NET_FALLBACK_KEY");
        assert!(bearer_headers_for(&Secret::new(""), "IOR_NET_FALLBACK_KEY").is_empty());
    }

    #[test]
    fn secret_never_prints_the_key() {
        let secret = Secret::new(" s3cr3t ");
        assert_eq!(secret.trimmed(), Some("s3cr3t"));
        assert!(secret.is_set());
        assert_eq!(format!("{secret:?}"), "Secret(set)");
        assert!(!format!("{secret:?}").contains("s3cr3t"));
        assert_eq!(format!("{:?}", Secret::default()), "Secret(unset)");
        assert!(!Secret::new("  ").is_set());
        assert_eq!(Secret::from("k"), Secret::new("k"));
    }
}
