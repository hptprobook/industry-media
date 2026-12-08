# ADR 0004 — IPC tối thiểu: app command allowlist + capability + CSP

- Trạng thái: Chấp nhận (2026-12-07)

## Quyết định
- `build.rs` khai báo `AppManifest::commands([...])` → Tauri sinh permission `allow-<command>`;
  command chỉ gọi được khi capability cấp quyền.
- Một capability `main-window` cho cửa sổ `main`, `local: true`; không cấp plugin shell/fs/http/dialog.
- CSP chặt (xem ARCHITECTURE.md); `withGlobalTauri: false`.
- `freezePrototype: false`: bật option này làm bundle frontend crash lúc khởi động
  (`TypeError: Cannot assign to read only property 'valueOf'` — một dependency gán `valueOf` lên object
  kế thừa `Object.prototype` đã bị freeze) → không render. Tái hiện trong browser bằng `Object.freeze(Object.prototype)`
  trước khi load bundle production (chưa build lại bản native với option bật để đối chứng). Bù lại: không load nội dung remote, CSP chặt, không `eval`.
- Lỗi trả về frontend dạng `{ code, message }` cố định, không chứa chi tiết driver/secret.

## Hệ quả
- Thêm command mới phải sửa 3 nơi: handler, `build.rs`, `capabilities/default.json` (+ type TS).
