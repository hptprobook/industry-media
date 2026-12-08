# Roadmap

Mỗi phase phải có acceptance criteria, tests và tài liệu. Không bắt đầu phase tiếp theo khi chưa được duyệt.

| Phase | Nội dung | Trạng thái |
|---|---|---|
| 01 | Desktop Foundation | ✅ Hoàn thành (macOS Intel) |
| 02 | Industry HTTPS Client & API Contract | ✅ Code + test mock; chưa chạy với server Industry thật |
| 03 | Telegram Authentication & Session | ✅ Code + test mock; đã đăng nhập Telegram thật |
| 04 | Telegram Chat Monitoring & Media Download | ✅ Code + test mock; đã thử Telegram thật với 1 group (realtime + lịch sử) |
| 05 | Persistent Local Job Queue (SQLite + Tokio) | ✅ Code + test; đã thử tải/thử lại với Telegram thật, chưa thử tạm dừng/hủy/khởi động lại |
| 06 | Image Barcode Recognition | ✅ Code + test; đọc được 1 ảnh tem mẫu, chưa thử trên ảnh sản phẩm có tem, chưa build release |
| 07 | Video Barcode Recognition (FFmpeg) | ⏳ |
| 08 | Album Aggregation & Order Mapping | 🔶 Gom album, gán/bỏ gán đơn theo file; không barcode, không tự gán; debounce để lại Phase 09; chưa thử trên app đã build |
| 09 | Industry Upload Integration & Dry Run | 🔶 Upload tay + Pending Approval + 👍, dọn local và tự lấy đơn; đã test/build macOS; chưa kiểm chứng upload bản mới trên server thật |
| 10 | Media Processing | ⏳ |
| 11 | Manual Review Center | ⏳ |
| 12 | OCR | ⏳ |
| 13 | Artwork Synchronization & XFeat Matching (làm trước 07–12) | 🔶 XFeat-only + OCR, đã bỏ DINOv2/Candle; có tách nền portable; chất lượng trên đơn thật chưa đo đầy đủ |
| 14 | Hybrid Recognition | ⏳ |
| 15 | System Tray, Background & Monitoring | ⏳ |
| 16 | Production Hardening & Cross-platform Packaging | ⏳ |

## Phase 01 — acceptance criteria

- [x] Tauri 2 + React + Vite + TypeScript strict + Ant Design + TanStack Query.
- [x] Rust modules: core (error/state), config, database, security, storage, monitoring, audit, commands.
- [x] SQLite qua SQLx, versioned migrations embed lúc compile, WAL + foreign keys + busy timeout.
- [x] App data dirs từ Tauri path resolver, không hardcode.
- [x] Config JSON có validation, ghi atomic, file hỏng được backup và reset về mặc định.
- [x] Typed error `{ code, message }`, không lộ chi tiết driver/secret.
- [x] Structured logging JSON xoay vòng ngày (giữ 14 file).
- [x] `SecretStore` trait + OS keychain + in-memory (test).
- [x] Commands: health_check, get_system_info, get_app_paths, get_config, update_config, list_audit_events, check_secure_storage.
- [x] Capabilities tối thiểu (không shell/fs/http plugin), app command allowlist, CSP chặt.
- [x] Dashboard tiếng Việt.
- [x] Rust unit tests, frontend tests, lint, typecheck, build release trên macOS Intel.
- [ ] Kiểm chứng Windows x64, macOS Apple Silicon → Phase 16.

## Đầu vào cần cho Phase 02

Xem mục "Phase 02 prerequisites" trong [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#phase-02-prerequisites).
