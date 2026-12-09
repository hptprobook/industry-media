# Roadmap

Mỗi phase phải có acceptance criteria, tests và tài liệu. Không bắt đầu phase tiếp theo khi chưa được duyệt.

| Phase | Nội dung | Trạng thái |
|---|---|---|
| 01 | Desktop Foundation | ✅ Hoàn thành (macOS Intel) |
| 02 | Industry HTTPS Client & API Contract | ✅ Client + session và test mock; đã dùng lấy đơn/upload trên Industry thật |
| 03 | Telegram Authentication & Session | ✅ Code + test mock; đã đăng nhập Telegram thật |
| 04 | Telegram Chat Monitoring & Media Download | ✅ Code + test mock; đã thử Telegram thật với 1 group (realtime + lịch sử) |
| 05 | Persistent Local Job Queue (SQLite + Tokio) | ✅ Code + test; đã thử tải/thử lại với Telegram thật, chưa thử tạm dừng/hủy/khởi động lại |
| 06 | Image Barcode Recognition | ✅ Code + test; đã build release macOS, đọc được ảnh tem mẫu; chưa đo đầy đủ trên tem sản phẩm thật |
| 07 | Video Barcode Recognition (FFmpeg) | ⏳ |
| 08 | Album Aggregation & Order Mapping | 🔶 Gom album, gán/bỏ gán đơn và thêm media cùng nhóm ngay tại So artwork; đã test/build macOS; chưa tự gán bằng barcode |
| 09 | Industry Upload Integration & Dry Run | 🔶 Upload tay + tự động theo đợt sau toàn bộ quét, Pending Approval + 👍 và dọn local; chế độ tự động mới chưa build/chưa thử server thật |
| 10 | Media Processing | ⏳ Chưa có pipeline chuẩn hóa/nén file upload; tách nền phục vụ so ảnh đã có tại Phase 13 |
| 11 | Manual Review Center | 🔶 Có chọn/xem lại media tại đơn và hộp upload; chưa có trung tâm review chuyên biệt |
| 12 | OCR | 🔶 macOS dùng Vision; Windows/Linux dùng PP-OCRv6 medium đi kèm bộ cài; đã test trên ảnh mẫu tại máy macOS; chờ build và kiểm chứng Windows thật |
| 13 | Artwork Synchronization & XFeat Matching (làm trước 07–12) | 🔶 XFeat-only + OCR, đã bỏ DINOv2/Candle; có tách nền portable; chất lượng trên đơn thật chưa đo đầy đủ |
| 14 | Hybrid Recognition | ⏳ Chưa ghép đầy đủ barcode + OCR + XFeat; hiện ưu tiên OCR rồi XFeat fallback |
| 15 | System Tray, Background & Monitoring | 🔶 Có worker nền khi app mở, tự kiểm tra like/lấy đơn; chưa có tray hoặc tự khởi động cùng OS |
| 16 | Production Hardening & Cross-platform Packaging | 🔶 Có DMG Intel và Apple Silicon; Windows đang chuẩn bị. Chưa kiểm chứng đầy đủ máy thật, ký phát hành/notarize và hardening |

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

## Ảnh đóng gói theo OrderID — 2026-12-09

Đã thêm workflow group Telegram, trang/công tắc riêng, OCR có tọa độ, quét hết lượt trước upload, tra đúng mã ở Đóng gói/Vận chuyển và giữ album lỗi để upload thủ công. Chỉ ảnh, giữ nguyên trạng thái đơn; không dùng artwork/Pending Approval. Đã qua test local/mock và 4 ảnh mẫu trên cả Vision macOS lẫn OCR portable (chạy tại máy phát triển); chưa build phát hành hoặc upload server thật.

## Artwork nhiều mẫu trên cùng sheet — 2026-12-09

Thêm phân vùng theo khoảng trống cho sheet nền phẳng, giữ nền từng vùng và original/cutout. Mỗi vùng có ngân sách frame riêng; bump cache XFeat v3 và ưu tiên artwork đầy đủ khi quét lại. Ca con mực nhận khớp ở cả ảnh gốc và JPEG cache;4ảnh không liên quan đều bị từ chối;175test Rust đã qua. Chưa build phát hành.

## Bổ sung ảnh còn sót — 2026-12-09

Album có tìm mã đơn ngoài queue và upload bổ sung ảnh sau Media/QC Pass, giữ trạng thái và ảnh cũ. Có fingerprint trước gửi, receipt/reconcile, đồng bộ CRM bằng sync-crm giữ status, retry và dọn đúng ảnh thành công. Đã qua test local/mock; chưa build/cài hoặc upload server thật.

## Ưu tiên đơn có điểm media cao hơn — 2026-12-09

Dùng chung cách xếp điểm cho Media, Album và auto-assign: điểm hình học verified cao hơn thắng; OCR-only là fallback. Xét từng media độc lập trên toàn queue, giữ gán hiện có/rejection, giữ hòa giữa các đơn khác nhau để xử lý tay. Không đổi ngưỡng xác nhận hay điều kiện upload.
