use serde::Serialize;

/// Application-wide error. Converted into a stable `{ code, message }` payload for the frontend.
///
/// Messages must never contain secrets (tokens, passwords, session data).
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("Dữ liệu không hợp lệ: {0}")]
    Validation(String),

    #[error("Không tìm thấy: {0}")]
    NotFound(String),

    #[error("Lỗi cơ sở dữ liệu")]
    Database(#[from] sqlx::Error),

    #[error("Lỗi migration cơ sở dữ liệu")]
    Migration(#[from] sqlx::migrate::MigrateError),

    #[error("Lỗi đọc/ghi file: {0}")]
    Io(#[from] std::io::Error),

    #[error("Lỗi cấu hình: {0}")]
    Config(String),

    #[error("Lỗi kho bảo mật: {0}")]
    SecureStorage(String),

    #[error("{0}")]
    Industry(#[from] crate::industry::IndustryError),

    #[error("{0}")]
    Telegram(#[from] crate::telegram::TelegramError),

    #[error("Lỗi nội bộ: {0}")]
    Internal(String),
}

pub type AppResult<T> = Result<T, AppError>;

impl AppError {
    pub fn code(&self) -> &'static str {
        match self {
            AppError::Validation(_) => "VALIDATION",
            AppError::NotFound(_) => "NOT_FOUND",
            AppError::Database(_) => "DATABASE",
            AppError::Migration(_) => "MIGRATION",
            AppError::Io(_) => "IO",
            AppError::Config(_) => "CONFIG",
            AppError::SecureStorage(_) => "SECURE_STORAGE",
            AppError::Industry(e) => e.code(),
            AppError::Telegram(e) => e.code(),
            AppError::Internal(_) => "INTERNAL",
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ErrorPayload {
    pub code: &'static str,
    pub message: String,
}

impl Serialize for AppError {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // Log full detail (source chain) on the Rust side; frontend only gets the safe message.
        tracing::debug!(error = ?self, "command error");
        ErrorPayload {
            code: self.code(),
            message: self.to_string(),
        }
        .serialize(serializer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_to_code_and_message() {
        let json = serde_json::to_value(AppError::Validation("url".into())).unwrap();
        assert_eq!(json["code"], "VALIDATION");
        assert_eq!(json["message"], "Dữ liệu không hợp lệ: url");
    }

    #[test]
    fn database_error_hides_driver_detail() {
        let json = serde_json::to_value(AppError::Database(sqlx::Error::RowNotFound)).unwrap();
        assert_eq!(json["code"], "DATABASE");
        assert_eq!(json["message"], "Lỗi cơ sở dữ liệu");
    }
}
