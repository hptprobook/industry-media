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
| `config` | Model + validation (HTTPS-only base URL, giới hạn concurrency/quota/retention, auto-upload theo đợt, mặc định tắt), load/save |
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

## Phase 06 — Image barcode recognition (đã gỡ)

Gỡ ngày 2026-12-09 theo yêu cầu. Migration `20261209000017_remove_barcode_recognition.sql` xoá job và bảng
cũ; app xoá `evidence/recognition/` khi khởi động. Quyết định cũ: [ADR 0010](adr/0010-image-barcode-recognition.md).

## Phase 13 — Artwork matching

Recognition is done by the ViLao vision model only ([ADR 0019](adr/0019-vilao-vision-model.md)).

- `sync.rs`: refreshes the pending queue, downloads artwork, makes thumbnails and video frames, then asks the model.
- `describe.rs` (2026-12-16): describe first, then match. Artworks are described ten to a question
  (number printed on each picture, echoed back as `band`, a mismatch is asked again), alongside the
  Telegram downloads. An album is described in one question once all its files are downloaded; nothing
  waits for other albums. Descriptions are JSON in one schema (`Profile`: product type, shape, layout,
  exact lettering, counts, motifs, colours, summary), saved per model and prompt `VERSION` in
  `ai_profiles` (migration 29), lettering copied to `ai_reads`. Matching compares descriptions only
  (text, at most 40 designs per question, sha prefixes as ids) for at most 2 candidates per file; a
  candidate is taken only when the model, shown that design beside the file, confirms it, and the
  confidence saved is that check's. Designs compared but not confirmed are saved as not matching.
  Version 2: each description has a product line (`category`: CLOCK, COLUMNS, TABLE DECORS, GLASS,
  FIRE ROASTED, BOOKEND, WIND CHIME, STAKE, SIGN, OTHER). An artwork takes it from the first words of
  its order's SKU (`category_of_sku`), a file from the model. Text matching compares a file with
  designs of its own line only (with all of them when the file is OTHER or no design has its line);
  the rest are saved as not matching, and the review button still looks at them. A picture left
  without a usable answer twice is not asked about again until the app restarts or the user asks. The picture
  check is told what to ignore for the line (`hint`: clock hands, column panels laid flat, glass
  colour codes, torch colours, chime bells, stakes, bases), and production hardware never counts as a
  difference. A design confirmed for one file of an album is tried first for its other files.
  Training notes list the candidates refused by the picture check first and include the JSON.
  Version 3 adds the lines WIND SPINNER, TROPHY, EMBLEM, LIGHT SIGN (neon, custom logo light box) and
  DISPENSER; lines with few orders stay OTHER. A sheet showing several copies with different names
  matches a product that agrees with any one copy. A Telegram photo the model marks PACKAGING (box,
  shipping label, packing slip, wrapped product) is deleted from the app like a library delete
  (`library::delete_packaging`, error code `MEDIA_PACKAGING`, audited as `media.deleted`); a video
  marked so is only left out of matching.
- `waiting.rs`: no longer gates matching; the stored wait is cleared at each run.
- `ai.rs`: the questions, and the cache of readings and verdicts per model (`ai_reads`, `ai_pairs`).
  `pick` (review of leftovers, AI trial page) numbers each design on its picture, offers at most 8,
  and checks every pick with the design alone.
- `matching.rs`: the model's matches and the user's confirmations, ranked by the confidence it reported.
  `identity_verified` is the gate for automatic upload: a match of at least 0.9 and, for artwork with
  distinctive lettering, the same lettering read on the product (`personalization.rs`).
- Nothing is recognized on this machine; there is no local OCR or model.
- Tables of the removed XFeat/OCR matching stay in the database (migrations are not rewritten).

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

## Batch automation (2026-12-09)

`artwork::automation` runs only after the artwork worker finishes a full scan, and only with an AI
model active. A shared pipeline mutex serializes queue refresh, scan and batch execution. While media
are still gathering for one question the run ends in the `waiting` phase. The barrier checks
outstanding downloads, the exact set of local files and artwork errors. Assignment resolves each file
across all queued orders, retaining manual choices and rejections, holding ties between different
orders and leaving matches that do not pass `identity_verified` to the user.

Albums are asked five at a time, the next starting as soon as any one ends (`describe::media`).
While the scan runs, `automation::early` assigns again after each settled album; once five orders
have every file settled in this run and verified, they are uploaded without waiting for the rest
(2026-12-17). Nothing goes early while artwork is missing or failed. Orders sent early are skipped
by the final batch.

The remaining upload list is frozen before its first upload. `commands::upload::execute_upload` reuses
receipts, approval, Telegram likes and local cleanup. Automatic uploads additionally refuse Review
verdicts at the final remote check, before QC replacement or any upload. A failed order does not stop
the rest. Cancellation/restart requires another full scan; exact remote names reconcile prior sends.
Configuration changes cannot switch Industry servers while the pipeline owns a scan/upload batch.

## Packaging OrderID automation (2026-12-09)

Migration 18 adds `telegram_chats.workflow` (default `media`) and packaging result/receipt tables. Packaging groups download images only. Artwork indexing, batch assignment, generic Media upload and reaction cleanup exclude packaging photos, including retained review rows after a group changes workflow.

`packaging::Handler` schedules an idempotent `packaging.scan` job in Category Upload. It waits for selected packaging-group history/downloads, scans a snapshot, and rechecks outstanding work/new photos before sending. The packaging mutex serializes scan/manual operations; the shared upload mutex serializes remote sends with Media. The automatic switch and active Telegram account are rechecked before each send.

Codes are read only by `Vilao`, both for the OrderID row and for a region boxed by hand: 30 photos per scan request (a photo left without an answer is asked alone). The order number is taken from the OrderID row (first row under GENERAL INFORMATION) and `order_id::from_ai` keeps it as printed, suffix included (`4271977225-2`). With AI off, photos stay unscanned and no pass is queued by itself; codes already read or typed can still be uploaded. Service errors (network, key, balance, model) leave photos unread and fail the pass after earlier-read photos upload; a bad answer holds that photo. Readings are marked `orderid-ai-v2`; codes left by the removed local OCR (`orderid-row-v3`) still count, and its photos without a code are read once more. A code is never inferred from neighbouring photos. `packaging::store` groups by account/chat/Telegram grouped_id, or a single message when no album exists.

`upload::packaging` uses existing Industry detail/sub-item/media/upload endpoints. Exact pwOrderId lookup is followed by the current Package/Shipping status whitelist (`qc`, `shipped`), permissions and local file validation. It never calls complete/Pending Approval, QC reset or media deletion. Remote SHA-256 file names reconcile retries, including an uncertain upload response. Successful sends are stored transactionally as receipts. Files stay local; the review UI allows explicit photo selection and a manual code. Global Industry connection failures appear in job/page status and leave the album available for retry.

Commands: `packaging_list`, `packaging_scan`, `packaging_upload`, `telegram_set_chat_workflow`. Configuration: `packagingAutoUploadEnabled`, default false, independent of the artwork switch. Runtime database migrations occur on the next launch; development tests use temporary databases only.

## Supplemental album photos (2026-12-09)

`upload::supplement` and `commands::supplement` implement explicit manual lookup/append independent of the pending queue. The selected photos must belong to one actual Telegram album and the active account, pass local validation, and be unassigned or owned by the same order. Read/edit permissions, exact order detail and all sub-item pages are checked again before sending. Existing captures are required; the established forward status allowlist is reused and QC-error orders are refused. A SHA-256 preview fingerprint binds the server, internal order, account, album and file hashes to the upload action.

Migration19 adds `supplement_media` reservations and uploaded/synced receipts. Reservations are excluded from normal artwork assignment, Media completion/cleanup and reaction cleanup, but remain visible with retry status in Album. Every send reconciles full or legacy content-hash names; uncertain upload responses reconcile before any retry. Partial success syncs only after at least one selected file was confirmed, and leaves failed files local.

`IndustryClient::sync_media` maps to existing `PUT /media/sync-crm`, which sends the full active media set to CRM with preserveStatus=true. It never calls complete, QC reset or remote deletion. No PUT retries are automatic. Sync failure keeps files/receipts; a manual retry verifies remote names then resyncs without resending known photos. Confirmed sync authorizes local cleanup of exactly the confirmed selection. Supplemental receipts never populate uploaded_orders, avoiding accidental Pending Approval retries. Completion notification runs before album invalidation so it remains visible even when the album disappears after cleanup.

## Cross-order media priority

Automation gathers every pending-order candidate per unassigned media after the scan barrier and takes
the most confident one (then the most shared words). Different media of one album may go to different
orders. A tie between distinct pwOrderIds stays unassigned; equal candidates of one order resolve by
sub-barcode. A media's rank within one order is never compared with ranks of other orders.

## Artwork assignment selection

Migration20 stores `assignment_source` (manual/automatic) and the scores on `artwork_confirmations`. Uploaded/approved ownership stays protected. Assignment recomputes replaceable automatic choices under a SQLite writer transaction and fills at most 5 images/2 videos per pwOrderId (same-order subitems share capacity). Unselected files stay in their albums.

`artwork/selection.rs` shares capacity with individual/bulk confirmation and Album assignment. An explicit manual choice can evict the weakest unsent automatic choice, never another manual/approved/uploaded choice. The main artwork uploader checks the exact chosen set before any remote writes and allows a valid subset of a legacy overfilled assignment. Packaging and supplement upload paths do not use this capacity rule.

## Personalized lettering acceptance

`personalization.rs` compares the lettering the model read on the artwork with what it read on the
product, without edit-distance tolerance: unknown tokens, missing words, altered names or dates, or a
mix of two designs do not pass. Exactness is deliberately conservative; such files stay for the user,
and Media shows them as needing a check (still selectable, included in Khớp hết).

## Retained selections

`store::orders` also lists orders that left the pending queue while chosen local media are still
there, as pinned entries with the stored order codes. They are outside automatic assignment and
upload; remote status and artwork metadata are not inferred.
