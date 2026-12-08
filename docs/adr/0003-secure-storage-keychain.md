# ADR 0003 — Secure storage qua OS keychain (crate `keyring` 3.x)

- Trạng thái: Chấp nhận (2026-12-07)

## Quyết định
- Trait `SecretStore` (get/set/delete) để tách khỏi backend cụ thể; test dùng `MemorySecretStore`.
- Production: `keyring` 3.x với `apple-native` (macOS Keychain), `windows-native` (Credential Manager),
  `sync-secret-service` (Linux). `keyring` 4.x tái cấu trúc sang `keyring-core` → chưa nâng cấp.
- Kế hoạch: keychain chỉ giữ master key; Telegram session/token được mã hóa bằng master key và lưu file
  trong `sessions/` (Phase 02–03). Chưa implement mã hóa ở Phase 01.

## Hệ quả
- macOS có thể hiện hộp thoại cấp quyền keychain cho bản build chưa ký (unsigned) khi đổi binary.
- Linux cần Secret Service đang chạy (không phải target chính).
