/// Keys whose values must never be logged or exported.
const SENSITIVE_KEYS: &[&str] = &[
    "authorization",
    "password",
    "passwd",
    "token",
    "access_token",
    "refresh_token",
    "accesstoken",
    "refreshtoken",
    "secret",
    "api_hash",
    "apihash",
    "otp",
    "code",
    "session",
    "cookie",
    "set-cookie",
];

pub const REDACTED: &str = "[REDACTED]";

pub fn is_sensitive_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    SENSITIVE_KEYS
        .iter()
        .any(|s| k == *s || k.ends_with(&format!("_{s}")))
}

/// Recursively replace values of sensitive keys in a JSON value.
pub fn redact_json(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                if is_sensitive_key(k) {
                    *v = serde_json::Value::String(REDACTED.into());
                } else {
                    redact_json(v);
                }
            }
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(redact_json),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_nested_sensitive_fields() {
        let mut v = serde_json::json!({
            "user": "a",
            "Password": "p",
            "nested": [{"refresh_token": "r", "ok": 1}],
            "industry_access_token": "t"
        });
        redact_json(&mut v);
        assert_eq!(v["user"], "a");
        assert_eq!(v["Password"], REDACTED);
        assert_eq!(v["nested"][0]["refresh_token"], REDACTED);
        assert_eq!(v["nested"][0]["ok"], 1);
        assert_eq!(v["industry_access_token"], REDACTED);
    }
}
