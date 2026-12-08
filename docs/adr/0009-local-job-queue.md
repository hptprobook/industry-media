# ADR 0009 — Job queue cục bộ trên SQLite + Tokio

Trạng thái: Accepted (Phase 05). Thay phần "danh sách chờ tải, tải tuần tự" của ADR 0008.

## Quyết định
- Một bảng `jobs`; claim bằng một câu `UPDATE ... RETURNING` nên không có hai worker nhận cùng job.
- Job đang chạy có lease 60 giây, gia hạn mỗi giây. Kết quả chỉ được ghi khi worker còn giữ job.
  Khởi động lại thì job `running` được trả về `pending`.
- Ba kết cục khi chưa xong: `Retry` (tính lượt, backoff 5 giây nhân đôi, tối đa 300 giây), `Defer`
  (chờ điều kiện như FLOOD_WAIT, chưa đăng nhập, hết quota; không tính lượt), `Fail`.
- Tạm dừng theo category được lưu lại; chỉ chặn nhận job mới, job đang chạy chạy tiếp.
- `idempotency_key` unique để không tạo trùng job.
- Dọn dẹp chỉ xóa job `completed`/`cancelled` quá `retention_days` và file `.part` cũ; không xóa media.

## Hệ quả
- Không cần Redis. Chỉ đúng cho một process ứng dụng trên một máy.
- Handler phải chạy lại được an toàn. Upload (Phase 09) không được tự retry mù.
