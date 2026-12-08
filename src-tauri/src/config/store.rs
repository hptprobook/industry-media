use std::path::Path;

use crate::config::AppConfig;
use crate::core::{AppError, AppResult};

/// Load config from disk. Missing file → defaults (and written out).
/// Corrupt/invalid file → backed up as `config.json.invalid-<ts>` and replaced with defaults,
/// so a bad edit never prevents the app from starting.
pub fn load_or_init(path: &Path) -> AppResult<AppConfig> {
    if !path.exists() {
        let config = AppConfig::default();
        save(path, &config)?;
        return Ok(config);
    }
    let raw = std::fs::read_to_string(path)?;
    match serde_json::from_str::<AppConfig>(&raw)
        .map_err(|e| AppError::Config(e.to_string()))
        .and_then(|c| c.validate().map(|_| c))
    {
        Ok(config) => Ok(config),
        Err(err) => {
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or_default();
            let backup = path.with_extension(format!("json.invalid-{ts}"));
            tracing::warn!(error = %err, backup = %backup.display(), "invalid config, resetting to defaults");
            std::fs::rename(path, &backup)?;
            let config = AppConfig::default();
            save(path, &config)?;
            Ok(config)
        }
    }
}

/// Atomic write: temp file in same directory, then rename.
pub fn save(path: &Path, config: &AppConfig) -> AppResult<()> {
    config.validate()?;
    let json =
        serde_json::to_string_pretty(config).map_err(|e| AppError::Internal(e.to_string()))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_defaults_then_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let c = load_or_init(&path).unwrap();
        assert_eq!(c, AppConfig::default());
        assert!(path.exists());

        let mut changed = c.clone();
        changed.retention_days = 5;
        save(&path, &changed).unwrap();
        assert_eq!(load_or_init(&path).unwrap().retention_days, 5);
    }

    #[test]
    fn corrupt_file_is_backed_up_and_reset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        std::fs::write(&path, "{ not json").unwrap();
        let c = load_or_init(&path).unwrap();
        assert_eq!(c, AppConfig::default());
        let backups: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains("invalid"))
            .collect();
        assert_eq!(backups.len(), 1);
    }
}
