use std::path::{Component, Path, PathBuf};

use serde::Serialize;

use crate::core::{AppError, AppResult};

/// All local directories used by the app. Roots come from Tauri's per-OS path resolver
/// (never hardcoded); sub-directories are fixed relative names.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppPaths {
    pub data_dir: PathBuf,
    pub config_file: PathBuf,
    pub database_file: PathBuf,
    pub sessions_dir: PathBuf,
    pub media_original_dir: PathBuf,
    pub media_processed_dir: PathBuf,
    pub evidence_dir: PathBuf,
    pub models_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub artwork_cache_dir: PathBuf,
    pub temp_dir: PathBuf,
    pub logs_dir: PathBuf,
}

impl AppPaths {
    pub fn from_roots(data_dir: PathBuf, cache_dir: PathBuf, logs_dir: PathBuf) -> Self {
        Self {
            config_file: data_dir.join("config.json"),
            database_file: data_dir.join("db").join("app.sqlite"),
            sessions_dir: data_dir.join("sessions"),
            media_original_dir: data_dir.join("media").join("original"),
            media_processed_dir: data_dir.join("media").join("processed"),
            evidence_dir: data_dir.join("evidence"),
            models_dir: data_dir.join("models"),
            artwork_cache_dir: cache_dir.join("artwork"),
            temp_dir: cache_dir.join("tmp"),
            data_dir,
            cache_dir,
            logs_dir,
        }
    }

    /// Create every directory (idempotent).
    pub fn ensure_all(&self) -> AppResult<()> {
        let db_dir = self
            .database_file
            .parent()
            .ok_or_else(|| AppError::Internal("database path has no parent".into()))?;
        for dir in [
            self.data_dir.as_path(),
            db_dir,
            &self.sessions_dir,
            &self.media_original_dir,
            &self.media_processed_dir,
            &self.evidence_dir,
            &self.models_dir,
            &self.cache_dir,
            &self.artwork_cache_dir,
            &self.temp_dir,
            &self.logs_dir,
        ] {
            std::fs::create_dir_all(dir)?;
        }
        restrict_permissions(&self.sessions_dir)?;
        Ok(())
    }
}

/// Sessions hold encrypted secrets later on: keep the directory private to the user on Unix.
#[cfg(unix)]
fn restrict_permissions(dir: &Path) -> AppResult<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

#[cfg(not(unix))]
fn restrict_permissions(_dir: &Path) -> AppResult<()> {
    // Windows: app data dir under the user profile already has per-user ACLs.
    Ok(())
}

/// Join an untrusted relative path onto `base`, rejecting absolute paths, `..`,
/// drive prefixes and empty input (path traversal prevention).
pub fn safe_join(base: &Path, untrusted: &str) -> AppResult<PathBuf> {
    if untrusted.is_empty() || untrusted.contains('\0') {
        return Err(AppError::Validation(
            "đường dẫn rỗng hoặc chứa ký tự không hợp lệ".into(),
        ));
    }
    let rel = Path::new(untrusted);
    let mut out = base.to_path_buf();
    for component in rel.components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(AppError::Validation(format!(
                    "đường dẫn không an toàn: {untrusted}"
                )));
            }
        }
    }
    if out == base {
        return Err(AppError::Validation("đường dẫn không trỏ tới file".into()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ensure_all_creates_tree() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_roots(
            tmp.path().join("data"),
            tmp.path().join("cache"),
            tmp.path().join("logs"),
        );
        paths.ensure_all().unwrap();
        assert!(paths.database_file.parent().unwrap().is_dir());
        assert!(paths.media_original_dir.is_dir());
        assert!(paths.temp_dir.is_dir());
        assert!(paths.logs_dir.is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&paths.sessions_dir)
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o700);
        }
    }

    #[test]
    fn safe_join_accepts_nested_relative() {
        let base = Path::new("/base");
        assert_eq!(
            safe_join(base, "a/b.jpg").unwrap(),
            Path::new("/base/a/b.jpg")
        );
        assert_eq!(
            safe_join(base, "./a.jpg").unwrap(),
            Path::new("/base/a.jpg")
        );
    }

    #[test]
    fn safe_join_rejects_traversal() {
        let base = Path::new("/base");
        for bad in ["../x", "a/../../x", "/etc/passwd", "", ".", "a\0b"] {
            assert!(safe_join(base, bad).is_err(), "should reject {bad:?}");
        }
    }
}
