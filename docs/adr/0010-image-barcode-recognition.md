# ADR 0010 — Đọc barcode trên ảnh bằng rxing, chạy cục bộ

Trạng thái: Superseded — tính năng đã gỡ ngày 2026-12-09 theo yêu cầu người dùng.

## Quyết định
- Decoder: `rxing` (port Rust của ZXing, Apache-2.0), nhận mảng luma; ảnh do `image` giải mã. Không cần
  thư viện native hay model. Định dạng: Code128, Code39 (tối thiểu 4 ký tự), EAN-13, EAN-8, QR, Data Matrix.
- Hai tầng: toàn ảnh + 4 ô chồng lấn phóng to; chỉ khi không thấy gì mới thử thu nhỏ, tăng tương phản,
  threshold, sharpen và xoay. Ngân sách 30 giây mỗi ảnh; hết giờ thì đánh dấu `incomplete`.
- Luôn quét file gốc, trước mọi crop/nén/watermark. Không sửa file gốc.
- Kết quả lưu ở `recognition_scans` và `recognition_barcodes`; ảnh bằng chứng (có khung đỏ) nằm trong
  `evidence/recognition/`, chỉ tạo khi thấy mã.
- `BarcodeParser` chỉ phân loại hình thức mã. Không suy ra đơn hàng; việc đối chiếu Industry là Phase 08.
- Không lưu điểm số: decode có hoặc không, không có xác suất.
- Release dùng `panic = "unwind"` để lỗi panic của decoder không làm tắt ứng dụng.

## Hệ quả
- `ENGINE_VERSION` đổi khi đổi decoder hoặc tiền xử lý; chưa có chức năng quét lại.
- Ảnh không có mã tốn thời gian nhất vì chạy hết cả hai tầng.
- HEIC/HEIF chưa đọc được. Khung của mã 1D chỉ là đường quét của decoder.
- Ảnh bằng chứng chưa được dọn theo retention. Đổi số luồng nhận diện phải mở lại ứng dụng.
