use std::time::Duration;

/// Typed error for every Industry API call.
///
/// Messages are safe for the UI: they never contain tokens, passwords or request headers.
/// Server messages are included only after length-capping (they are user-facing, translated by Industry).
#[derive(Debug, thiserror::Error)]
pub enum IndustryError {
    #[error("Chưa cấu hình Industry base URL")]
    NotConfigured,
    #[error("Industry base URL không hợp lệ: {0}")]
    InvalidBaseUrl(String),
    #[error("Dữ liệu gửi Industry không hợp lệ: {0}")]
    InvalidInput(String),
    #[error("Chưa đăng nhập Industry")]
    NotLoggedIn,
    #[error("Phiên Industry hết hạn hoặc không hợp lệ, cần đăng nhập lại")]
    Unauthorized,
    #[error("Tài khoản không có quyền thực hiện thao tác này trên Industry")]
    Forbidden,
    #[error("Không tìm thấy trên Industry")]
    NotFound,
    #[error("Industry từ chối dữ liệu: {0}")]
    Rejected(String),
    #[error("Industry đang giới hạn tần suất request, thử lại sau")]
    RateLimited { retry_after: Option<Duration> },
    #[error("Industry lỗi máy chủ (HTTP {status})")]
    Server { status: u16 },
    #[error("Industry trả HTTP {status} không mong đợi")]
    UnexpectedStatus { status: u16 },
    #[error("Hết thời gian chờ Industry")]
    Timeout,
    #[error("Lỗi chứng chỉ TLS khi kết nối Industry (không bỏ qua kiểm tra chứng chỉ)")]
    Tls,
    #[error("Không kết nối được Industry")]
    Network,
    #[error("Đã hủy request Industry")]
    Cancelled,
    #[error("Phản hồi Industry không đúng định dạng mong đợi")]
    Decode,
    #[error("Lỗi đọc file upload: {0}")]
    Io(String),
}

impl IndustryError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotConfigured => "INDUSTRY_NOT_CONFIGURED",
            Self::InvalidBaseUrl(_) => "INDUSTRY_INVALID_BASE_URL",
            Self::InvalidInput(_) => "INDUSTRY_INVALID_INPUT",
            Self::NotLoggedIn => "INDUSTRY_NOT_LOGGED_IN",
            Self::Unauthorized => "INDUSTRY_UNAUTHORIZED",
            Self::Forbidden => "INDUSTRY_FORBIDDEN",
            Self::NotFound => "INDUSTRY_NOT_FOUND",
            Self::Rejected(_) => "INDUSTRY_REJECTED",
            Self::RateLimited { .. } => "INDUSTRY_RATE_LIMITED",
            Self::Server { .. } => "INDUSTRY_SERVER_ERROR",
            Self::UnexpectedStatus { .. } => "INDUSTRY_UNEXPECTED_STATUS",
            Self::Timeout => "INDUSTRY_TIMEOUT",
            Self::Tls => "INDUSTRY_TLS",
            Self::Network => "INDUSTRY_NETWORK",
            Self::Cancelled => "INDUSTRY_CANCELLED",
            Self::Decode => "INDUSTRY_DECODE",
            Self::Io(_) => "INDUSTRY_IO",
        }
    }

    /// Transient failures that are safe to retry **for idempotent requests only**.
    pub fn is_transient(&self) -> bool {
        matches!(
            self,
            Self::Timeout | Self::Network | Self::Server { .. } | Self::RateLimited { .. }
        )
    }

    pub(crate) fn from_reqwest(err: &reqwest::Error) -> Self {
        if err.is_timeout() {
            return Self::Timeout;
        }
        if err.is_decode() {
            return Self::Decode;
        }
        // Walk the source chain for TLS / certificate problems (rustls errors).
        let mut src: Option<&(dyn std::error::Error + 'static)> = Some(err);
        while let Some(e) = src {
            let s = e.to_string().to_ascii_lowercase();
            if s.contains("certificate") || s.contains("tls") || s.contains("handshake") {
                return Self::Tls;
            }
            src = e.source();
        }
        Self::Network
    }
}

/// Cap server-provided messages so a hostile/buggy server cannot flood the UI or logs.
pub(crate) fn safe_server_message(msg: &str) -> String {
    let trimmed: String = msg.trim().chars().take(300).collect();
    if trimmed.is_empty() {
        "không có mô tả".into()
    } else {
        trimmed
    }
}

pub type IndustryResult<T> = Result<T, IndustryError>;
