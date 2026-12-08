# ADR 0002 — SQLite qua SQLx, migrations embed lúc compile

- Trạng thái: Chấp nhận (2026-12-07)

## Quyết định
- SQLite tại app data dir, SQLx 0.9 (`runtime-tokio`, `sqlite`, `migrate`).
- Dùng query runtime (`sqlx::query`, `query_as`) thay vì macro `query!` để không cần `DATABASE_URL`/offline
  metadata khi build.
- Migrations versioned trong `src-tauri/migrations`, embed bằng `sqlx::migrate!`, chạy khi khởi động.
  Migration đã phát hành không được sửa; thay đổi bằng migration mới.
- Pragmas: WAL, `synchronous=NORMAL`, `foreign_keys=ON`, `busy_timeout=5s`; bảng `STRICT`; pool tối đa 4 kết nối.
- Không lưu media dạng BLOB.

## Hệ quả
- Không có compile-time check cho SQL → bù bằng unit test chạy trên DB tạm.
