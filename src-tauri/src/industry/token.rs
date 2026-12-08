//! Access token wrapper. The token value is never printed by `Debug`/`Display` and never serialized.

use base64::Engine;

#[derive(Clone, PartialEq, Eq)]
pub struct AccessToken(String);

impl AccessToken {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Only for building the `Authorization` header and for storing in the OS keychain.
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// `exp` claim (unix seconds) read from the JWT payload **without verifying the signature**.
    /// Used only to show expiry / avoid calls with an obviously expired token; the server
    /// remains the authority (a 401 always ends the session).
    pub fn expires_at(&self) -> Option<i64> {
        let payload = self.0.split('.').nth(1)?;
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(payload.trim_end_matches('='))
            .ok()?;
        let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        v.get("exp")?.as_i64()
    }

    pub fn is_expired_at(&self, now_unix: i64) -> bool {
        // 30 s skew margin.
        self.expires_at().is_some_and(|exp| exp <= now_unix + 30)
    }
}

impl std::fmt::Debug for AccessToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AccessToken([REDACTED])")
    }
}

pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
pub(crate) fn fake_jwt(exp: i64) -> String {
    let enc = |v: serde_json::Value| {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(serde_json::to_vec(&v).unwrap())
    };
    format!(
        "{}.{}.sig",
        enc(serde_json::json!({"alg":"RS256","typ":"JWT"})),
        enc(serde_json::json!({"userId":"u1","type":"ACCESS_TOKEN","exp":exp}))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_never_prints_token() {
        let t = AccessToken::new("secret-value");
        assert_eq!(format!("{t:?}"), "AccessToken([REDACTED])");
    }

    #[test]
    fn reads_exp_claim() {
        let t = AccessToken::new(fake_jwt(2_000_000_000));
        assert_eq!(t.expires_at(), Some(2_000_000_000));
        assert!(!t.is_expired_at(1_000_000_000));
        assert!(t.is_expired_at(2_000_000_000));
        assert_eq!(AccessToken::new("not-a-jwt").expires_at(), None);
    }
}
