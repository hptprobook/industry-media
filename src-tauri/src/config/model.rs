use serde::{Deserialize, Serialize};

use crate::core::{AppError, AppResult};

pub const CONFIG_VERSION: u32 = 1;

/// Persisted, non-secret application configuration (`config.json` in the app data dir).
///
/// Safety defaults: dry-run ON, production auto-upload OFF, no Industry URL.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppConfig {
    pub version: u32,
    /// Industry HTTPS base URL. `None` until the user configures it (Phase 02).
    pub industry_base_url: Option<String>,
    pub dry_run: bool,
    pub auto_upload_enabled: bool,
    pub packaging_auto_upload_enabled: bool,
    pub video_concurrency: u32,
    pub disk_quota_mb: u64,
    pub retention_days: u32,
    pub log_level: LogLevel,
    /// Match media with a vision model bought through ViLao. Off means no matching at all.
    pub ai_enabled: bool,
    pub ai_model: Option<String>,
    /// For the second look at files without an order; `None` uses `ai_model`.
    pub ai_review_model: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            industry_base_url: None,
            dry_run: true,
            auto_upload_enabled: false,
            packaging_auto_upload_enabled: false,
            video_concurrency: 1,
            disk_quota_mb: 20_480,
            retention_days: 30,
            log_level: LogLevel::Info,
            ai_enabled: false,
            ai_model: None,
            ai_review_model: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

impl LogLevel {
    pub fn as_filter(self) -> &'static str {
        match self {
            LogLevel::Error => "error",
            LogLevel::Warn => "warn",
            LogLevel::Info => "info",
            LogLevel::Debug => "debug",
            LogLevel::Trace => "trace",
        }
    }
}

/// Partial update sent from the frontend. Absent fields are left unchanged.
/// `industryBaseUrl: ""` clears the URL.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConfigUpdate {
    pub industry_base_url: Option<String>,
    pub dry_run: Option<bool>,
    pub auto_upload_enabled: Option<bool>,
    pub packaging_auto_upload_enabled: Option<bool>,
    pub video_concurrency: Option<u32>,
    pub disk_quota_mb: Option<u64>,
    pub retention_days: Option<u32>,
    pub log_level: Option<LogLevel>,
    pub ai_enabled: Option<bool>,
    /// `""` clears the model.
    pub ai_model: Option<String>,
    /// `""` goes back to `ai_model`.
    pub ai_review_model: Option<String>,
}

impl AppConfig {
    pub fn apply(&self, update: ConfigUpdate) -> AppResult<AppConfig> {
        let mut next = self.clone();
        if let Some(url) = update.industry_base_url {
            let trimmed = url.trim();
            next.industry_base_url = if trimmed.is_empty() {
                None
            } else {
                Some(normalize_base_url(trimmed)?)
            };
        }
        if let Some(v) = update.dry_run {
            next.dry_run = v;
        }
        if let Some(v) = update.auto_upload_enabled {
            next.auto_upload_enabled = v;
        }
        if let Some(v) = update.packaging_auto_upload_enabled {
            next.packaging_auto_upload_enabled = v;
        }
        if let Some(v) = update.video_concurrency {
            next.video_concurrency = v;
        }
        if let Some(v) = update.disk_quota_mb {
            next.disk_quota_mb = v;
        }
        if let Some(v) = update.retention_days {
            next.retention_days = v;
        }
        if let Some(v) = update.log_level {
            next.log_level = v;
        }
        if let Some(v) = update.ai_enabled {
            next.ai_enabled = v;
        }
        if let Some(v) = update.ai_model {
            let model = v.trim();
            next.ai_model = (!model.is_empty()).then(|| model.to_string());
        }
        if let Some(v) = update.ai_review_model {
            let model = v.trim();
            next.ai_review_model = (!model.is_empty()).then(|| model.to_string());
        }
        if (self.auto_upload_enabled || self.packaging_auto_upload_enabled)
            && (next.auto_upload_enabled || next.packaging_auto_upload_enabled)
            && self.industry_base_url != next.industry_base_url
        {
            return Err(AppError::Validation(
                "Tắt tự động trước khi đổi server Industry".into(),
            ));
        }
        next.validate()?;
        Ok(next)
    }

    /// The model whose results are used; `None` while local AI is off.
    pub fn active_ai_model(&self) -> Option<&str> {
        self.ai_model.as_deref().filter(|_| self.ai_enabled)
    }

    pub fn validate(&self) -> AppResult<()> {
        if self.ai_enabled && self.ai_model.is_none() {
            return Err(AppError::Validation("Chọn model trước khi bật AI".into()));
        }
        if let Some(url) = &self.industry_base_url {
            normalize_base_url(url)?;
        }
        if !(1..=4).contains(&self.video_concurrency) {
            return Err(AppError::Validation(
                "videoConcurrency phải từ 1 đến 4".into(),
            ));
        }
        if !(1_024..=1_048_576).contains(&self.disk_quota_mb) {
            return Err(AppError::Validation(
                "diskQuotaMb phải từ 1024 MB đến 1048576 MB".into(),
            ));
        }
        if !(1..=3650).contains(&self.retention_days) {
            return Err(AppError::Validation(
                "retentionDays phải từ 1 đến 3650".into(),
            ));
        }
        if (self.auto_upload_enabled || self.packaging_auto_upload_enabled) && self.dry_run {
            return Err(AppError::Validation(
                "Không thể bật auto-upload khi đang ở chế độ dry-run".into(),
            ));
        }
        if (self.auto_upload_enabled || self.packaging_auto_upload_enabled)
            && self.industry_base_url.is_none()
        {
            return Err(AppError::Validation(
                "Cần cấu hình Industry trước khi bật tự động".into(),
            ));
        }
        Ok(())
    }
}

/// Accept only `https://host[:port][/path]` without credentials, query or fragment.
/// Returns the URL without trailing slash.
pub fn normalize_base_url(input: &str) -> AppResult<String> {
    let parsed = url::Url::parse(input)
        .map_err(|_| AppError::Validation("Industry URL không hợp lệ".into()))?;
    if parsed.scheme() != "https" {
        return Err(AppError::Validation("Industry URL phải dùng HTTPS".into()));
    }
    if parsed.host_str().is_none_or(str::is_empty) {
        return Err(AppError::Validation("Industry URL thiếu host".into()));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(AppError::Validation(
            "Không được đặt thông tin đăng nhập trong URL".into(),
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(AppError::Validation(
            "Industry URL không được chứa query hoặc fragment".into(),
        ));
    }
    Ok(parsed.as_str().trim_end_matches('/').to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_safe() {
        let c = AppConfig::default();
        assert!(c.dry_run);
        assert!(!c.auto_upload_enabled);
        assert!(c.industry_base_url.is_none());
        c.validate().unwrap();
    }

    #[test]
    fn https_url_normalized() {
        assert_eq!(
            normalize_base_url("https://industry.example.com/api/").unwrap(),
            "https://industry.example.com/api"
        );
    }

    #[test]
    fn rejects_bad_urls() {
        for bad in [
            "http://industry.example.com",
            "ftp://x",
            "not a url",
            "https://user:pass@host.com",
            "https://host.com/?token=1",
            "https://host.com/#x",
        ] {
            assert!(normalize_base_url(bad).is_err(), "should reject {bad}");
        }
    }

    #[test]
    fn apply_partial_update_and_clear_url() {
        let c = AppConfig::default();
        let c = c
            .apply(ConfigUpdate {
                industry_base_url: Some("https://a.example.com".into()),
                retention_days: Some(7),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            c.industry_base_url.as_deref(),
            Some("https://a.example.com")
        );
        assert_eq!(c.retention_days, 7);
        let c = c
            .apply(ConfigUpdate {
                industry_base_url: Some("  ".into()),
                ..Default::default()
            })
            .unwrap();
        assert!(c.industry_base_url.is_none());
    }

    #[test]
    fn auto_upload_requires_server_and_real_upload_mode() {
        let err = AppConfig::default()
            .apply(ConfigUpdate {
                dry_run: Some(false),
                auto_upload_enabled: Some(true),
                ..Default::default()
            })
            .unwrap_err();
        assert!(matches!(err, AppError::Validation(_)));
        let enabled = AppConfig::default()
            .apply(ConfigUpdate {
                industry_base_url: Some("https://industry.example.com".into()),
                dry_run: Some(false),
                auto_upload_enabled: Some(true),
                ..Default::default()
            })
            .unwrap();
        assert!(enabled.auto_upload_enabled);
        assert!(enabled
            .apply(ConfigUpdate {
                dry_run: Some(true),
                ..Default::default()
            })
            .is_err());
        assert!(enabled
            .apply(ConfigUpdate {
                industry_base_url: Some("https://other.example.com".into()),
                ..Default::default()
            })
            .is_err());
    }

    #[test]
    fn packaging_is_independent_and_requires_server_and_upload_mode() {
        let on = AppConfig::default()
            .apply(ConfigUpdate {
                industry_base_url: Some("https://example.test".into()),
                dry_run: Some(false),
                packaging_auto_upload_enabled: Some(true),
                ..Default::default()
            })
            .unwrap();
        assert!(on.packaging_auto_upload_enabled && !on.auto_upload_enabled);
        assert!(on
            .apply(ConfigUpdate {
                dry_run: Some(true),
                ..Default::default()
            })
            .is_err());
        assert!(on
            .apply(ConfigUpdate {
                industry_base_url: Some("https://other.test".into()),
                ..Default::default()
            })
            .is_err());
        assert!(
            !on.apply(ConfigUpdate {
                packaging_auto_upload_enabled: Some(false),
                ..Default::default()
            })
            .unwrap()
            .packaging_auto_upload_enabled
        );
    }

    #[test]
    fn rejects_out_of_range_limits() {
        let err = AppConfig::default()
            .apply(ConfigUpdate {
                video_concurrency: Some(0),
                ..Default::default()
            })
            .unwrap_err();
        assert!(matches!(err, AppError::Validation(_)));
    }

    #[test]
    fn update_rejects_unknown_fields() {
        let r: Result<ConfigUpdate, _> = serde_json::from_str(r#"{"foo": 1}"#);
        assert!(r.is_err());
    }

    #[test]
    fn missing_fields_use_defaults() {
        let c: AppConfig = serde_json::from_str(r#"{"retentionDays": 10}"#).unwrap();
        assert_eq!(c.retention_days, 10);
        assert!(c.dry_run);
    }
}
