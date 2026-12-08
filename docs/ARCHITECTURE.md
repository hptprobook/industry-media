# Architecture (Phase 01)

## Tổng quan

```
┌───────────────────────── Tauri process ─────────────────────────┐
│  WebView (React + antd + TanStack Query)                         │
│     services/backend.ts ── invoke() ──┐   (IPC, không mở port)   │
│                                       ▼                          │
│  Rust core (Tokio)                                               │
│   commands/ ─ validation, AppError → { code, message }           │
│   config/   ─ AppConfig (config.json, atomic write)              │
│   database/ ─ SqlitePool (WAL, FK, busy_timeout) + migrations    │
│   audit/    ─ audit_events (append-only, redacted detail)        │
│   security/ ─ SecretStore (OS keychain) + redaction              │
│   storage/  ─ AppPaths (per-OS dirs) + safe_join                 │
│   monitoring/ ─ tracing (JSON file) + sysinfo                    │
└──────────────────────────────────────────────────────────────────┘
```

- Local-first, không HTTP server local, không mở network port (Vite chỉ chạy khi dev).
- Frontend chỉ gọi Rust qua Tauri commands; mọi command được liệt kê trong `build.rs` (`AppManifest`)
  và phải được cấp trong `capabilities/default.json`. Command không được cấp sẽ bị Tauri chặn.
- Tác vụ blocking (sysinfo đo CPU ~200 ms, keychain, ghi file) chạy trong `spawn_blocking`.

## Module Rust

| Module | Trách nhiệm |
|---|---|
| `core::error` | `AppError` (thiserror), serialize thành `{code, message}`; lỗi DB chỉ trả message chung |
| `core::state` | `AppState`: paths, pool, `RwLock<AppConfig>`, `Arc<dyn SecretStore>`, started_at |
| `config` | Model + validation (HTTPS-only base URL, giới hạn concurrency/quota/retention, auto-upload bị khóa), load/save |
| `database` | Mở pool, pragmas, `sqlx::migrate!` embed `src-tauri/migrations`, status |
| `audit` | Ghi/đọc `audit_events`, redaction key nhạy cảm trước khi lưu |
| `security` | `SecretStore` trait, `KeyringSecretStore`, `MemorySecretStore`, `probe`, `redact_json` |
| `storage` | `AppPaths::from_roots` + `ensure_all` (sessions 0700 trên Unix), `safe_join` chống path traversal |
| `monitoring` | `logging::init` (JSON lines, daily rotation, 14 file), `system::collect` |
| `commands` | Tauri command handlers |

Module cho phase sau (telegram, industry, jobs, media, recognition, upload, review...) **chưa tạo** — chỉ
thêm khi phase tương ứng bắt đầu.

## Database

Migration `20261207000001_init.sql`:

- `app_kv(key PK, value, updated_at)` — state nhỏ, không chứa secret.
- `audit_events(id PK, occurred_at, actor CHECK user|system, action, target, detail, correlation_id)` + index.

Bảng `STRICT`. Pragmas: `journal_mode=WAL`, `synchronous=NORMAL`, `foreign_keys=ON`, `busy_timeout=5s`.
Media không lưu BLOB trong SQLite (sẽ lưu file trong `media/`).

Backup/restore và persistent jobs: chưa làm (Phase 05/16).

## Tauri commands

| Command | Input | Output |
|---|---|---|
| `health_check` | — | `HealthReport` (DB status, ghi thử temp dir, config validity, secure storage backend) |
| `get_system_info` | — | `SystemInfo` (OS, arch, CPU %, RAM, RAM/CPU của process, disk chứa data dir) |
| `get_app_paths` | — | `AppPaths` |
| `get_config` | — | `AppConfig` |
| `update_config` | `{ update: ConfigUpdate }` (deny unknown fields) | `AppConfig`; ghi audit chỉ tên field |
| `list_audit_events` | `limit` 1..200, `offset` | `AuditEvent[]` |
| `check_secure_storage` | — | `SecureStorageCheck` (ghi/đọc/xóa khóa thử trong keychain) |

Kiểu TypeScript tương ứng: `src/types/api.ts` (đồng bộ thủ công).

## Bảo mật

- Capability `main-window`: chỉ `core:app|event|window:default` + 7 app command. Không shell, fs, http, dialog plugin.
- CSP: `default-src 'self'`, `script-src 'self'`, `connect-src ipc: http://ipc.localhost`, `object-src 'none'`,
  `frame-ancestors 'none'`. `style-src` cần `'unsafe-inline'` vì antd CSS-in-JS. `freezePrototype: false`
  (bật sẽ làm crash dependency frontend, xem ADR 0004).
- Không remote URL trong WebView; capability đặt `local: true`.
- Secret chỉ nằm trong OS keychain (service = identifier app). Lỗi keychain chỉ trả loại lỗi.
- Log không chứa giá trị config nhạy cảm; audit chỉ ghi tên field thay đổi; `redact_json` che các key như
  `password`, `token`, `session`, `api_hash`, `otp`, `cookie`.
- Industry URL: bắt buộc `https`, không credential trong URL, không query/fragment.

## Phase 02 prerequisites

Cần trước khi implement `IndustryClient`:

1. Quyền đọc `industry/industry-be` (đặc biệt `src/modules/media`, `auth`, `order`, `orderItem`, `storage`)
   và `industry-fe` (`src/pages/Production/Media`) để lập `INDUSTRY_API_CONTRACT.md`.
2. Base URL môi trường test (staging) và tài khoản test có quyền Media — do user cung cấp, không hardcode.
3. Cơ chế auth thực tế (JWT bearer / refresh / cookie / Lark SSO) và thời hạn token.
4. Endpoint tra barcode → order item, upload media (multipart? presigned storage?), giới hạn kích thước,
   idempotency (có hay không) — nếu thiếu, viết đề xuất endpoint dưới dạng tài liệu, không tự sửa Industry.
5. Chính sách: có được đổi trạng thái sản xuất sau upload không (mặc định: không).

## Phase 02 — Industry HTTPS client & session

- `src-tauri/src/industry/`: trait `IndustryClient` (client.rs), `HttpIndustryClient` + `HttpTransport` (http.rs), `MockIndustryClient` (mock.rs), DTO/error typed, `session.rs` (token trong keychain, key `industry.session`, gắn với base URL; 401 → xoá).
- Chỉ GET được retry (backoff + jitter, honour Retry-After). Login, upload, complete là single attempt. Không follow redirect, HTTPS bắt buộc, body tối đa 16 MiB, rate limit 20 req/s.
- Commands: `industry_test_connection`, `industry_login`, `industry_logout`, `industry_get_session`, `industry_list_pending_media`, `industry_find_media_by_barcode`. Chưa có command upload/complete (Phase sau).
- Chi tiết quyết định: [ADR 0006](adr/0006-industry-http-client-session.md).

## Phase 03 — Telegram authentication & session

- `src-tauri/src/telegram/`: `service.rs` (state machine, credentials, restore/logout), `backend.rs` (trait `TelegramBackend` + `BackendFactory`), `grammers_backend.rs` (triển khai thật), `session.rs` + `crypto.rs` (session mã hóa ChaCha20-Poly1305, master key trong keychain), `mock.rs` (test).
- Commands: `telegram_get_status`, `telegram_restore`, `telegram_save_credentials`, `telegram_clear_credentials`, `telegram_request_code`, `telegram_submit_code`, `telegram_submit_password`, `telegram_cancel_login`, `telegram_logout`.
- UI: thẻ Telegram trong Cài đặt, trạng thái trên Dashboard. Chưa liệt kê chat/monitor (Phase 04).
- Chi tiết: [ADR 0007](adr/0007-telegram-grammers-encrypted-session.md).

## Phase 04 — Telegram monitoring & media download

- `telegram/monitor.rs`: tác vụ nền Tokio (sync, nhận activity, download). `telegram/store.rs`: SQL.
  `telegram/media_policy.rs`: MIME allowlist, magic bytes, đường dẫn file.
- Bảng `telegram_chats` (checkpoint) và `telegram_media` (unique `account_id, chat_id, message_id`);
  file nằm trong thư mục media gốc, DB chỉ lưu đường dẫn tương đối.
- Commands: `telegram_list_chats`, `telegram_set_chat_monitored`, `telegram_sync_history`,
  `telegram_monitor_status`, `telegram_list_media`, `telegram_retry_failed_media`.
- Telegram ID qua IPC là chuỗi. Quyết định chi tiết: [ADR 0008](adr/0008-telegram-monitoring-checkpoints.md).

## Phase 05 — Local job queue

- `jobs/store.rs` (SQL), `jobs/engine.rs` (dispatcher, worker, lease, backoff, shutdown),
  `jobs/cleanup.rs` (job dọn dẹp hằng ngày). Bảng `jobs` và `job_pauses`.
- Hai worker: `download` (2 job song song, `telegram/download.rs`) và `cleanup` (1). Các category còn lại
  đã có trong schema, chưa có worker.
- Tin mới và job tải được ghi trong cùng transaction; media tồn từ Phase 04 được bổ sung job lúc khởi động.
- `telegram_sync` vẫn là vòng lặp checkpoint của Phase 04, không đi qua queue.
- Commands: `jobs_overview`, `jobs_list`, `jobs_cancel`, `jobs_retry`, `jobs_retry_failed`,
  `jobs_set_paused`. Payload không gửi ra frontend.
- Giới hạn: tải bị ngắt thì tải lại từ đầu; chưa chặn mở hai instance. Quyết định:
  [ADR 0009](adr/0009-local-job-queue.md).

## Phase 06 — Image barcode recognition

- `recognition/engine.rs` (giải mã, tiền xử lý), `parser.rs` (phân loại mã), `handler.rs` (job
  `recognition`), `store.rs` (SQL). Migration `20261207000004_recognition.sql`.
- Scheduler của queue (30 giây) tạo job cho ảnh đã tải mà chưa quét, kể cả ảnh tải trước Phase 06.
- Việc nặng chạy trong `spawn_blocking`, giới hạn bởi cấu hình số luồng nhận diện.
- Commands: `recognition_overview`, `recognition_list`, `recognition_evidence` (nhận `mediaId`, không
  nhận đường dẫn). Quyết định: [ADR 0010](adr/0010-image-barcode-recognition.md).

## Phase 13 — Artwork matching

- `local_features.rs`: XFeat ONNX qua RTen CPU, model nhúng trong binary. Không dùng Candle/DINOv2.
- `sync.rs`: đọc hàng chờ Media, dùng lại thumbnail/OCR đã cache, trích XFeat trên ảnh và view tách nền.
  OCR và XFeat dùng chung lần decode ảnh/6 frame video. Ghi summary/evidence tăng dần mỗi media.
- `service.rs`: summary64 (mean-pool local descriptors, L2 normalize) chỉ lấy shortlist20, không làm
  confidence. `detail_cache.rs`: so mutual nearest neighbours + RANSAC trên ba cặp view có summary gần nhất;
  bằng chứng phải có >=12 inliers, tỷ lệ >=35%, độ phủ >=8% cả hai ảnh.
- `matching.rs`: xét từng media độc lập; gộp OCR khớp chữ, XFeat geometry hợp lệ và media đã confirmed. OCR hiện trước; media chưa khớp chữ vẫn được so XFeat trong shortlist riêng, kể cả khi cùng đơn đã có media khớp chữ.
  Không dùng cutoff cosine0.6. `similarity` giữ ở DTO cho tương thích, trả null cho kết quả XFeat.
- Bảng summary `artwork_embeddings`/`media_embeddings` vẫn giữ tên schema cũ, model_version là XFeat-only.
  Migration11 thêm `artwork_pair_scores`; media bị xoá sẽ mất evidence và không được ghi lại bởi late worker.
  Cả Album và So artwork đọc chung evidence từ SQLite, không chạy model khi refresh page.
- Cache descriptor JSON theo version ở artwork/detail; cache cũ và confirmation giữ nguyên.
- Commands artwork_* giữ nguyên API; modelInstalled luôn true vì model đóng kèm.
- Quyết định hiện tại: [ADR 0012](adr/0012-xfeat-only.md); [ADR 0011](adr/0011-artwork-matching-dinov2-candle.md) là lịch sử.

## Quản lý ảnh/video đã tải

- `telegram/library.rs`, `commands/library.rs` (`library_list`, `library_ids`, `library_thumbnail`,
  `library_delete`; chỉ nhận id), trang `features/library/LibraryPage.tsx`.
- Xoá file trước, rồi đánh dấu dòng `skipped` / `MEDIA_DELETED` và xoá dữ liệu suy ra trong một transaction.
  Dòng được giữ để đồng bộ lịch sử không tải lại. Audit `media.deleted`.
- `telegram/liked_cleanup.rs`: worker độc lập khởi động cùng background workers; kiểm tra media completed
  của tài khoản hiện tại và các chat đang theo dõi, nghỉ 120 giây sau mỗi lượt. Đọc tin/reaction mới bằng
  `messages_by_id`, tối đa 100 id/request, giãn request 300 ms; lấy thêm vùng lân cận album như open_media.
  Một tin có 👍 thì xoá toàn bộ media local cùng grouped_id của chat đó qua library::delete, kể cả confirmed.
  Không coi tin thiếu hoặc lỗi request là like; lỗi chat bị từ chối không chặn các chat khác; dùng pause
  FLOOD_WAIT và xử lý session revoked hiện có. Audit system `media.liked_cleanup` ghi số deleted/failed.
- OCR/vector và confirmation chỉ được lưu khi media vẫn completed; worker quét dọn preview/evidence
  trả về muộn nếu file đã bị xoá. UI thư viện/album tự cập nhật; So artwork đổi query khi mediaTotal/confirmed đổi.
