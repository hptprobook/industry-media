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

- `local_features.rs`: XFeat ONNX qua RTen CPU, model nhúng trong binary. Không dùng Candle/DINOv2.
- `sync.rs`: đọc hàng chờ Media, dùng lại thumbnail/OCR đã cache, trích XFeat trên ảnh và view tách nền.
  OCR và XFeat dùng chung lần decode ảnh/2 frame video. Ghi summary/evidence tăng dần mỗi media.
- `service.rs`: summary64 (mean-pool local descriptors, L2 normalize) chỉ lấy shortlist20, không làm
  confidence. `detail_cache.rs`: yêu cầu MNN descriptor + ratio ambiguity xác minh độc lập, sau đó chỉ dùng correspondence chung với LighterGlue (six layers, confidence >0.1) + RANSAC trên tối đa ba frame có summary gần nhất cho từng artwork view;
  bằng chứng phải có >=12 inliers, tỷ lệ >=35%, diện tích convex hull >=8% cả hai ảnh (không dùng bounding rectangle).
- `matching.rs`: xét từng media độc lập; gộp OCR khớp chữ, XFeat geometry hợp lệ và media đã confirmed. Điểm hình học đã verified hiện trước; OCR-only là fallback. Media chưa khớp chữ vẫn được so XFeat trong shortlist riêng, kể cả khi cùng đơn đã có media khớp chữ.
  Không dùng cutoff cosine0.6. `similarity` giữ ở DTO cho tương thích, trả null cho kết quả XFeat.
- Bảng summary `artwork_embeddings`/`media_embeddings` vẫn giữ tên schema cũ, model_version dùng chung XFeat/LighterGlue và phiên bản view/cache; không đọc evidence của bản cũ.
  Migration11 thêm `artwork_pair_scores`; media bị xoá sẽ mất evidence và không được ghi lại bởi late worker.
  Cả Album và So artwork đọc chung evidence từ SQLite, không chạy model khi refresh page.
- Cache descriptor JSON theo version ở artwork/detail; cache cũ và confirmation giữ nguyên.
- Commands artwork_* giữ nguyên API; modelInstalled luôn true vì model đóng kèm.
- Quyết định hiện tại: [ADR 0017](adr/0017-conservative-artwork-consensus.md), sửa [ADR 0016](adr/0016-lighterglue.md), kế thừa [ADR 0012](adr/0012-xfeat-only.md); [ADR 0011](adr/0011-artwork-matching-dinov2-candle.md) là lịch sử.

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

`artwork::automation` runs only after the artwork worker finishes a full scan. A shared pipeline mutex
serializes queue refresh, scan and batch execution. The barrier checks outstanding downloads, the exact
set of local files, artwork/vector/OCR completion and errors. Automatic scans compare all candidates
without the manual shortlist limit. Assignment resolves each file across all queued orders, retaining
manual choices and rejections and holding strongest-evidence ties between different orders.

The complete upload list is frozen before the first upload. `commands::upload::execute_upload` reuses
receipts, approval, Telegram likes and local cleanup. Automatic uploads additionally refuse Review
verdicts at the final remote check, before QC replacement or any upload. A failed order does not stop
the rest. Cancellation/restart requires another full scan; exact remote names reconcile prior sends.
Configuration changes cannot switch Industry servers while the pipeline owns a scan/upload batch.

## Packaging OrderID automation (2026-12-09)

Migration 18 adds `telegram_chats.workflow` (default `media`) and packaging result/receipt tables. Packaging groups download images only. Artwork indexing, batch assignment, generic Media upload and reaction cleanup exclude packaging photos, including retained review rows after a group changes workflow.

`packaging::Handler` schedules an idempotent `packaging.scan` job in Category Upload. It waits for selected packaging-group history/downloads, scans a snapshot, and rechecks outstanding work/new photos before sending. The packaging mutex serializes scan/manual operations; the shared upload mutex serializes remote sends with Media. The automatic switch and active Telegram account are rechecked before each send.

`artwork::ocr::read_blocks` exposes normalized text boxes from the installed PP-OCRv6 models on all platforms (`ocr/paddle.rs`). `packaging::order_id` associates exact code candidates with the OrderID label (including clipped labels); missing or conflicting candidates are retained for review. If a small label/value is missed, up to eight candidate-row strips are enlarged and read again; all observations are mapped back to original coordinates and merged, so conflicts remain review cases. Only label I/l confusion or missing I is tolerated, never changes to order-code digits. It does not infer a code from neighbouring photos. `packaging::store` groups by account/chat/Telegram grouped_id, or a single message when no album exists.

`upload::packaging` uses existing Industry detail/sub-item/media/upload endpoints. Exact pwOrderId lookup is followed by the current Package/Shipping status whitelist (`qc`, `shipped`), permissions and local file validation. It never calls complete/Pending Approval, QC reset or media deletion. Remote SHA-256 file names reconcile retries, including an uncertain upload response. Successful sends are stored transactionally as receipts. Files stay local; the review UI allows explicit photo selection and a manual code. Global Industry connection failures appear in job/page status and leave the album available for retry.

Commands: `packaging_list`, `packaging_scan`, `packaging_upload`, `telegram_set_chat_workflow`. Configuration: `packagingAutoUploadEnabled`, default false, independent of the artwork switch. Runtime database migrations occur on the next launch; development tests use temporary databases only.

## Multi-design artwork sheets (2026-12-09)

`cutout::artwork_views` retains the original and optional design cutout, then adds up to four panels from `cutout::sheet`. The splitter works on a bounded 640px flat-background mask. It searches broad empty gutters horizontally/vertically, requires substantial content on both sides, rejects small dimension labels and keeps each panel's original background. It is conservative when a sheet has no clear gutter.

Fresh artwork indexing, cached re-embedding, missing descriptor reconstruction and closer-look decoding share these views. Re-embedding/reconstruction prefer the existing full artwork JPEG over the thumbnail. The v3 feature version invalidates summaries/descriptors/pair scores without deleting manual confirmations or old files.

`compare_views` budgets up to three photo/video frames per artwork view so newly added panels cannot evict a previously checked original pair. Normal still artwork has at most six views (original, cutout, four panels), hence at most18 geometric comparisons per media pair; every accepted pair still needs12 inliers,35% agreement and8% coverage. The stricter closer-look rule remains30 inliers/60% agreement. No acceptance by cosine and no changes to upload eligibility or automation barriers.

## Supplemental album photos (2026-12-09)

`upload::supplement` and `commands::supplement` implement explicit manual lookup/append independent of the pending queue. The selected photos must belong to one actual Telegram album and the active account, pass local validation, and be unassigned or owned by the same order. Read/edit permissions, exact order detail and all sub-item pages are checked again before sending. Existing captures are required; the established forward status allowlist is reused and QC-error orders are refused. A SHA-256 preview fingerprint binds the server, internal order, account, album and file hashes to the upload action.

Migration19 adds `supplement_media` reservations and uploaded/synced receipts. Reservations are excluded from normal artwork assignment, Media completion/cleanup and reaction cleanup, but remain visible with retry status in Album. Every send reconciles full or legacy content-hash names; uncertain upload responses reconcile before any retry. Partial success syncs only after at least one selected file was confirmed, and leaves failed files local.

`IndustryClient::sync_media` maps to existing `PUT /media/sync-crm`, which sends the full active media set to CRM with preserveStatus=true. It never calls complete, QC reset or remote deletion. No PUT retries are automatic. Sync failure keeps files/receipts; a manual retry verifies remote names then resyncs without resending known photos. Confirmed sync authorizes local cleanup of exactly the confirmed selection. Supplemental receipts never populate uploaded_orders, avoiding accidental Pending Approval retries. Completion notification runs before album invalidation so it remains visible even when the album disappears after cleanup.

## Cross-order media priority (2026-12-09)

`service::evidence_strength` is shared by final match ranking, Album suggestions and automatic ownership selection. Verified geometric inlier counts are primary. OCR character evidence is used only when no verified geometry is available, and does not break geometric ties across different remote order codes. Summary cosine remains shortlist-only; a media's rank within one order is never compared with ranks from other orders.

Automation gathers every eligible pending-order candidate per unassigned media after the complete scan barrier, then selects the highest score. Different media in the same album may select different orders. A strongest-score tie between distinct pwOrderIds remains unassigned. Equal candidates for the same remote order are resolved by a stable sub-barcode key, avoiding iteration-dependent ownership. Existing confirmations and rejections are preserved; this change does not reshuffle already assigned/uploaded media or admit arbitrary pinned-order lookups to automatic upload.

## Artwork assignment selection

Migration20 stores `assignment_source` (manual/automatic), geometric inlier score and text fallback score on `artwork_confirmations`. Historical origins default to manual unless a matching system assignment audit is at least as recent as the confirmation. Uploaded/approved ownership stays protected.

Exhaustive indexing clears replaceable automatic ownership in its matching snapshot so every order can be compared again. Assignment then recomputes those automatic choices under a SQLite writer transaction, resolves best order per media, sorts by shared evidence strength, and fills at most 4 images/1 video per pwOrderId (same-order subitems share capacity). Equal scores retain existing choices before stable media-id ordering; a cross-order tie remains unassigned. Unselected files retain their physical albums. The cap never supplies evidence to admit otherwise unqualified media.

`artwork/selection.rs` shares capacity with individual/bulk confirmation and Album assignment. An explicit manual choice can evict the weakest unsent automatic choice, never another manual/approved/uploaded choice. The main artwork uploader checks the exact chosen set before any remote writes and allows a valid subset of a legacy overfilled assignment. Packaging and supplement upload paths do not use this capacity rule.

## Personalized lettering acceptance

Migration21 caches OCR strings per artwork panel, built from cached full JPEGs during indexing. Single designs use one identity. OCR engine invalidation also clears this cache. A missing cache falls back to the complete whole-picture text, never to geometry-only acceptance for readable personalized artwork.

`personalization.rs` verifies complete expected token sets against OCR without edit-distance tolerance. Entirely expected glued words may be segmented; unknown tokens, missing expected words, altered names/dates or a mixture of recipients from different panels cannot establish identity. Matching applies this independently per artwork picture in Album/UI/automatic candidate lists before geometry ranking. Artwork without meaningful lettering still uses the geometric checks. Existing geometry tests for unreadable personalized media now verify that descriptors may be cached while admission stays blocked.

Automatic finish also checks personalized identity for already confirmed files and keeps the entire order out of the send batch if any chosen file is unverified. Manual ownership remains available for review instead of silently being removed. Exact OCR matching is deliberately conservative and can send legitimate files to manual review when recognition contains noise. Significant-word normalization is augmented by preserved short initials and rejoined vertical-letter runs.

## Suspended sign hardware exclusion

`cutout/hanging.rs` segments a substantial suspended face below an asymmetric wall mounting plate/arm. Analysis is bounded to512px; thresholding separates flat artwork foreground or dark hardware on a light photo background, then opening removes thin chain links. A sustained narrow side plate distinguishes the mounting arm from a circular face or ordinary rectangular frame. Fine face strokes are recovered within the independently seeded face bounds.

Artwork/photo additional views contain only the face when confidently detected. The extractor also masks hardware on original frames while preserving their pixel coordinate system for localization/zoom. A mounting-plate detection without a separable face fills the detected hardware and its one-pixel morphology fringe with the median border background while retaining other image content. A small amount of remaining ink never causes an unmasked-original fallback, and small products are not erased wholesale. Images without a detected bracket keep the existing pipeline. This is conservative geometric detection for visible detached bracket/face assemblies, not a general learned segmentation guarantee for all fixtures/backgrounds.

Feature version v9 hardware-mask invalidates summary/descriptor/pair evidence so older empty/unmasked descriptor caches are not reused. Migration22 clears derived OCR variants to rebuild them from the face-focused views. Original preview files are preserved, and the strict lettering/assignment-capacity checks still apply. Real cached dog/bakery versus loon photo/video regression rejects every checked view after exclusion (former32/13inliers become0); face self-matches remain verified.

Verified lettering now ranks before geometry-only evidence across competing orders. Within the verified-lettering class, geometric inliers determine strength; an equal geometric score is not broken by text length. Automatic provenance stores geometric and verified-text scores separately, and explicit-choice capacity eviction uses the same priority.

Group-photo acceptance permits multiple complete approved variants. Unique words must form coherent complete identity runs, and every observed word must belong to the completed variants. A simple union of two panel token bags is insufficient because it would accept swapped recipients. Unreadable/interleaved ambiguous OCR remains for review.

Vertical single-letter OCR runs are rejoined before personalized verification, and Picture retains raw OCR instead of relying only on the old ≥3-character keyword list. Generic words such as FAMILY/HOME/WELCOME are consistency checks: they cannot create text-only admission or outrank geometric evidence as an identity. A generic-only match needs independent verified geometry; a partial/mismatched surname remains unverified. The regression set includes both ELITE BODIES vs39-point STRENGTH/POWER and PHAM/FAMILY vsPEYTON FAMILY.


### Exact OCR recovery after geometric verification

`artwork/identity_recheck.rs` runs after detail indexing and before automatic assignment. Only failed single-design identities with >=40 inliers, >=65% agreement and >=15% coverage qualify. Bounded line crops replace all name lines together; no line/name can be dropped merely to manufacture a match. The original artwork OCR anchors the identity and needs corroboration by a fresh full/crop reading. Photos need two complete matching readings; video frames vote separately and require a strict majority, at least two frames. Names and dates remain exact; no fuzzy suffix removal or cross-media album inheritance is used. Multi-design sheets retain existing per-panel validation.

Migration `20261209000023` stores pair-specific recovery decisions including negative results. Source fingerprints bind raw artwork text, panel variants and media OCR; model and reader versions bind cache compatibility. `Matching` uses recovered words only while the same source and strong geometry remain valid, sharing evidence between review ranking, automatic assignment and the upload identity gate. Original OCR, confirmations and remote media are unchanged. Recovery errors retain unverified pairs for review.


### Shared OCR on macOS, Windows and Linux

`SystemTextReader` and `read_blocks` now route through the same PP-OCRv6 medium ONNX/rten backend on every target. `tauri.conf.json` bundles the pinned detector, recognizer, dictionary, license and checksums for macOS as well. Release model paths resolve from the app resource directory, without relying on the source checkout. Apple Vision remains only for foreground segmentation in cutout.

The `ocr-engine` marker now applies to macOS too. An engine change transaction clears artwork_texts, artwork_text_variants, media_texts and artwork_identity_rechecks, including negative recheck decisions, while retaining confirmations, upload receipts, Telegram media and geometric evidence. Existing Windows/Linux markers stay compatible, so their cache is not unnecessarily cleared. Local tests verify reset-once behavior and preservation of a manual choice.


Video sampling now uses two frames at25% and75% of duration; the single preview uses the first of these. OCR and geometry share those two decoded frames. Exact OCR recovery requires both frames to agree when both decode successfully (a lone decoded video frame cannot satisfy its minimum of two). Migration24 invalidates only video-derived text, summaries, pair scores and identity rechecks; per-video feature cache keys include the sampling count so old six-frame descriptors cannot leak into the new pass. Photo/artwork caches and ownership/receipts are preserved.


### Remaining neon and repeated-object misses (December 9)

Single-design identity uses meaningful raw artwork OCR as its reference, so a damaged crop cannot replace OPEN with PEN or Cooper with Coopers. Exact whole-token concatenation tolerates OCR spacing and apostrophes only when the complete ordered letters/digits agree. Multi-design sheets retain independent panel identities.

Media descriptors keep parent links for additional separated product components. The bounded white-background component splitter removes one-pixel bridges for component detection, then restores each component's own fringe. At most four substantial components are considered. A group contributes evidence only if every component verifies against the same artwork view; the weakest component score is retained. Original/product views remain available. Video still decodes only two frames; these crops do not introduce additional timestamps.

Closer-look reconstructs the same raw/product/component view ordering before applying a feature index or crop coordinates. Component fragments cannot independently enter closer-look and bypass the complete-group check. Feature version v9 invalidates earlier geometry evidence.


### Reflective metal and Album lettering review

Vision foreground cutouts preserve pale foreground material. When most selected pixels are pale neutral material, the additional product view inverts luminance inside the subject mask; outside remains white. This aligns silver emblems with dark design drawings without discarding their reflective faces. Original frames remain comparison inputs. Feature version v10-silver-subject invalidates geometry caches; OCR and manual choices are preserved.

Album suggestions include a separate `needsReview` group when geometry verifies but exact lettering does not. These candidates appear with “Hình khớp, cần kiểm tra chữ”, sort after fully verified candidates and are excluded from the bulk suggested-assignment buttons. They never enter Matching::ranked or automatic ownership/upload. A manual selection is still required; incomplete/conflicting names do not become automatically verified.


### Exact rectified proof for missed single-word lettering

A separate `rectified-single-design-v1` proof fills a detector omission on a single-design sheet. It cannot replace meaningful text detected on the original full artwork. The cleaned design must have one confident complete single-word identity and agree with a whole-design reading. The media pair must already satisfy normal geometry. Per-product projection only locates OCR; it cannot create or increase geometric evidence. Small crops normalize resolution before alignment. Bounded ink-valley splits propose near-touching objects, and every proposed product in every decoded frame must independently align and return the entire exact word in two distinct OCR bands. There are no spelling aliases or fuzzy name changes. Both video frames remain mandatory.

These decisions use the existing pair cache with a separate reader version and the original text/model fingerprint. Existing strong line-crop rereads keep their original geometry requirement. A valid rectified proof is shared by normal ranked suggestions and the automatic upload identity gate; failures retain Album lettering review.


### Media review and retained selections

Media uses a display-only merge of normal ranked matches and geometry-verified lettering-review candidates, with `needsReview` on each file. Review files remain manually selectable but are excluded from Khớp hết and automatic assignment/upload; those paths continue to use strict ranked/identity verification. Already chosen orders sort first. Completed assigned files remain visible even before OCR/features finish. If queue refresh removed an assigned order, the retained assignment appears as a pinned, non-automatic display entry with its stored order code; remote status/artwork metadata are not inferred.

Failed photo geometry has a bounded binary128 product-view comparison. Component groups still require every sibling to verify against the same reference and retain the weakest score. Photo pair-policy keys invalidate old misses without invalidating compatible descriptors, video evidence or valid previous matches. Binary descriptors are cached per media and cleaned with it. A geometry-only result does not verify lettering.
