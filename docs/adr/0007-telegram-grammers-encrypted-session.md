# ADR 0007 — Telegram: grammers + session mã hóa

Status: Accepted (Phase 03)

## Bối cảnh
Cần đăng nhập tài khoản Telegram (phone → OTP → 2FA), giữ phiên bền vững, và sau này nghe tin nhắn/tải media (Phase 04+). Không dùng Telegram Desktop UI scraping, không dùng Node sidecar trừ khi Rust chứng minh không đủ.

## Quyết định
- **Thư viện: `grammers-client` / `grammers-session` 0.12** (MTProto thuần Rust, chạy trong tokio task nền). API đã đối chiếu ở mức source: `SenderPool`, `request_login_code`, `sign_in`, `check_password`, `sign_out`, nhận `updates`, tải file. Chưa kiểm chứng với server Telegram thật (không có API credentials trong môi trường dev).
- **Không dùng TDLib** (C++ build chain, nặng) và **không dùng sidecar Node**.
- **Session store tự viết** (`EncryptedSession` implement trait `grammers_session::Session`) thay cho `sqlite-storage` của grammers: tắt feature đó để tránh xung đột libsql với sqlx và để mã hóa được toàn bộ auth key.
- **Mã hóa**: ChaCha20-Poly1305, file `IMS1 || nonce(12) || ciphertext`, magic làm AAD, nonce ngẫu nhiên mỗi lần ghi. Master key 32 byte lưu trong OS keychain (`telegram.session_key`). File ghi atomic (tmp + rename), mode 0600. File hỏng/sai key → coi như chưa đăng nhập, không crash.
- **API ID/hash do người dùng nhập** (my.telegram.org), lưu JSON trong keychain (`telegram.credentials`); hash không bao giờ trả về frontend; không hardcode.
- **State machine** trong `TelegramService`: NotConfigured → LoggedOut → AwaitingCode → (AwaitingPassword) → Authorized, thêm Offline (có phiên nhưng mất mạng — giữ phiên, không xóa). SessionRevoked/AUTH_KEY_UNREGISTERED → xóa phiên local.
- **Telegram ID luôn là string** khi qua IPC.
- Audit chỉ ghi số điện thoại đã che, userId (string), mã lỗi; không ghi OTP/2FA/hash.
- Khôi phục phiên chạy nền khi khởi động, chỉ khi có file phiên (cài mới không đụng keychain/mạng).

## Rủi ro đã biết
- `check_password` của grammers có thể `panic!` với tham số SRP 2FA bất thường; release profile dùng `panic="abort"` nên sẽ làm app thoát. Cần theo dõi/đóng gói trong Phase sau (vd. chạy trong task cô lập hoặc nâng version).
- Updates chưa được tiêu thụ (Phase 04): receiver được giữ và bỏ bớt khi đầy.
- Windows và macOS ARM chưa được kiểm chứng.

## Hệ quả
- Phase 04 dùng lại `TelegramBackend`/client đã đăng nhập để liệt kê chat và nhận updates; bật feature `fs` của grammers-client khi cần tải media.
