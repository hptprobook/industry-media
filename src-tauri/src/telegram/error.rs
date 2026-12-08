//! Telegram errors. Messages are Vietnamese, user-facing and never contain OTP, passwords,
//! API hash or session material.

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TelegramError {
    #[error("Chưa cấu hình Telegram API ID / API hash")]
    NotConfigured,
    #[error("Telegram API ID hoặc API hash không hợp lệ")]
    InvalidCredentials,
    #[error("Số điện thoại không hợp lệ hoặc không được Telegram chấp nhận")]
    InvalidPhone,
    #[error("Mã xác nhận (OTP) không đúng hoặc đã hết hạn")]
    InvalidCode,
    #[error("Mật khẩu 2FA không đúng")]
    InvalidPassword,
    #[error("Thao tác không đúng bước đăng nhập hiện tại: {0}")]
    WrongStep(&'static str),
    #[error("Telegram yêu cầu chờ {0} giây trước khi thử lại (FLOOD_WAIT)")]
    FloodWait(u32),
    #[error("Số này chưa có tài khoản Telegram; hãy đăng ký bằng ứng dụng Telegram chính thức")]
    SignUpRequired,
    #[error("Phiên Telegram đã bị thu hồi hoặc không còn hiệu lực; cần đăng nhập lại")]
    SessionRevoked,
    #[error("Không kết nối được Telegram: {0}")]
    Network(String),
    #[error("Lỗi lưu phiên Telegram: {0}")]
    SessionStorage(String),
    #[error("Media không còn trên Telegram hoặc không tải được")]
    MediaUnavailable,
    #[error("Media đã có người like nên không tải")]
    MediaLiked,
    #[error("Telegram từ chối yêu cầu: {0}")]
    Rejected(String),
    #[error("Lỗi nội bộ Telegram: {0}")]
    Internal(String),
}

pub type TelegramResult<T> = Result<T, TelegramError>;

impl TelegramError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotConfigured => "TG_NOT_CONFIGURED",
            Self::InvalidCredentials => "TG_INVALID_CREDENTIALS",
            Self::InvalidPhone => "TG_INVALID_PHONE",
            Self::InvalidCode => "TG_INVALID_CODE",
            Self::InvalidPassword => "TG_INVALID_PASSWORD",
            Self::WrongStep(_) => "TG_WRONG_STEP",
            Self::FloodWait(_) => "TG_FLOOD_WAIT",
            Self::SignUpRequired => "TG_SIGNUP_REQUIRED",
            Self::SessionRevoked => "TG_SESSION_REVOKED",
            Self::Network(_) => "TG_NETWORK",
            Self::SessionStorage(_) => "TG_SESSION_STORAGE",
            Self::MediaUnavailable => "TG_MEDIA_UNAVAILABLE",
            Self::MediaLiked => "MEDIA_LIKED",
            Self::Rejected(_) => "TG_REJECTED",
            Self::Internal(_) => "TG_INTERNAL",
        }
    }
}
