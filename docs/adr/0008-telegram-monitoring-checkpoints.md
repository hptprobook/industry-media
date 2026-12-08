# ADR 0008 — Giám sát Telegram dựa trên checkpoint

Trạng thái: Accepted (Phase 04)

## Quyết định
- Chỉ có một đường nạp tin: đọc tin sau `last_message_id` của từng chat đã chọn. Update realtime chỉ là
  tín hiệu "chat X có tin mới"; poll toàn bộ mỗi 120 giây. Khôi phục tin bị lỡ dùng chung đường này.
- Danh sách chờ tải là các dòng `pending` trong SQLite, tải tuần tự từng file. Job queue để Phase 05.
- Lấy lại message trước khi tải để có `file_reference` mới.
- Không để thư viện tự retry: FLOOD_WAIT được trả về và monitor tạm dừng toàn bộ.
- Chat mới chọn bắt đầu từ tin mới nhất; bật lại thì đặt lại checkpoint. Lịch sử chỉ quét khi yêu cầu
  (tối đa 2000 tin mỗi lần).
- Chỉ group/channel; chat chặn lưu nội dung bị từ chối; media chặn lưu/tự hủy bị bỏ qua.
- Tên file do ứng dụng đặt (`<account>/<chat>/<message>.<ext>`), allowlist MIME + magic bytes,
  ghi `.part` rồi rename, chặn theo hạn mức đĩa.

## Hệ quả
- Không nhân đôi, không cần lưu `pts` của Telegram. Tin bị xóa trước khi quét sẽ không lấy được.
- Sửa nội dung tin cũ (edit) không được phát hiện.
- Một file lớn làm chậm các file sau cho tới Phase 05.
