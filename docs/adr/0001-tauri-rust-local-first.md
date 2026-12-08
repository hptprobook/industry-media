# ADR 0001 — Tauri 2 + Rust core, local-first, không backend server

- Trạng thái: Chấp nhận (2026-12-07)

## Bối cảnh
Ứng dụng chạy trên máy nhân viên (Windows x64, macOS Intel/ARM), cấu hình trung bình, cần chạy nền,
bộ nhớ thấp, không phụ thuộc Docker/Node/Python runtime khi chạy.

## Quyết định
- Tauri 2.x (stable, hiện 2.13) thay vì Electron: dùng WebView hệ thống, binary nhỏ, RAM thấp, Rust core.
  Tauri 3 đang alpha → không dùng.
- Toàn bộ logic nghiệp vụ trong Rust (Tokio). Frontend React chỉ hiển thị và gọi command qua IPC.
- Không tạo HTTP server local / NestJS backend riêng.

## Hệ quả
- Phải build riêng cho từng target (macOS x64/arm64, Windows x64).
- WebView khác nhau theo OS (WKWebView / WebView2) → cần kiểm chứng UI trên từng OS ở Phase 16.
