# ADR 0011 — So khớp artwork bằng DINOv2-small trên candle, chỉ gợi ý

Trạng thái: Superseded bởi [ADR 0012 — XFeat-only](0012-xfeat-only.md). Nội dung bên dưới là lịch sử.

## Quyết định
- Model: `facebook/dinov2-small` (Apache-2.0), commit `ed25f3a`, `model.safetensors` 88.249.960 byte, SHA-256
  `ae1e99fcefd534ed978cdeb8326f08030c96e28b7a81ffcbc98a857c84d14be1`, kiểm lại mỗi lần nạp. Đặt tại
  `<app data>/models/dinov2-small/`. App chưa tự tải model.
- Runtime: `candle` (Rust thuần, CPU), tự dựng ViT-S/14. Không dùng ONNX Runtime như spec gợi ý vì `ort`
  từ rc.11 bỏ bản dựng sẵn cho Intel macOS.
- Nguồn artwork: chỉ `design[].media` có sẵn trong `GET /orders/get-list-sub-barcode`, chỉ đọc, chỉ
  đơn đang chờ Media (tối đa 3.000, lookback mặc định của app). Không gửi token Industry tới máy chủ ảnh.
  Không dùng `mockup`: trên dữ liệu thật đó là ảnh sản phẩm mẫu của listing (tên khác tên khách).
- Chiều so khớp đi từ đơn: mỗi đơn hiện artwork và 8 ảnh/video đã tải gần nhất (người dùng yêu cầu).
- Tải ảnh: chỉ https, chặn địa chỉ không công khai (kể cả sau DNS và redirect), tối đa 25 MB. Cache
  thumbnail theo SHA-256; ảnh trùng nội dung chỉ so một lần.
- Embedding lưu trong SQLite kèm `model_version`; cosine similarity tính chính xác, không cần vector DB.
- Video: 6 khung chia đều qua FFmpeg (pipe, không ghi file tạm); mỗi artwork lấy điểm cao nhất trong các khung.
- Chỉ gợi ý cho người xác nhận. Không tự gán, không upload. Điểm giống không phải xác suất.
- Mỗi xác nhận lưu hạng của ảnh trong danh sách của đơn. Trường hợp ảnh đúng không nằm trong danh sách chưa
  được ghi, nên số này không phải độ chính xác.

## Bổ sung: so theo chữ trên ảnh (người dùng duyệt 2026-12-07)
- Đọc chữ của artwork và của ảnh/video đã tải bằng macOS Vision (`objc2-vision`), tắt tự sửa chính tả,
  chỉ giữ chữ Latin/tiếng Việt và số.
- Đơn có chữ (từ 4 ký tự): chỉ đề xuất ảnh có ít nhất một nửa số chữ đó. Từ 5–7 chữ cái cho sai 1 ký tự,
  từ 8 cho sai 2; số và từ ngắn phải khớp tuyệt đối. Không có ảnh khớp thì báo chưa có ảnh, không đưa ảnh khác.
- Đơn không có chữ: vẫn so theo hình.
- Chỉ có trên macOS. Windows chưa có bộ đọc chữ, mọi đơn so theo hình.
- Thử trên bản sao database thật (453 ảnh/video): 2 đơn khớp, mỗi đơn 2 ảnh đúng tên; các đơn có chữ còn lại
  không có đề xuất. Chưa đo độ chính xác trên bộ có đáp án (kể cả ảnh đúng bị bỏ sót).

## Bổ sung: so thêm bản đã tách nền (2026-12-07)
- Mỗi ảnh có thể có hai "view": ảnh gốc và bản chỉ còn sản phẩm trên nền trắng. Điểm là cặp view giống nhất.
  Bản tách nền chỉ thêm vào, không thay ảnh gốc.
- Artwork: chỉ tách khi nền một màu (≥90% viền); bỏ khối nhỏ như nhãn kích thước. Ảnh/khung video: macOS Vision
  foreground mask (macOS 14+); vùng sáng nhạt xuyên qua sản phẩm cũng thành trắng. Windows chưa có.
- `model_version` đổi thành `dinov2-small@ed25f3a/pad224+cutout1`, mọi embedding được tính lại. Cột `view_count` (migration 09).
- Đo trên đơn 4256497989 (27/46 artwork có bản tách): ảnh đúng 0,51 → 0,79; video đúng 0,53–0,56 → 0,81–0,84;
  artwork sai giống nhất với hai file này 0,35–0,42 → 0,40–0,45. Cặp sai cùng kiểu (bảng tên kim loại đen) cũng tăng,
  cao nhất khoảng 0,65. Mới có một cặp đúng được xác nhận nên không đặt ngưỡng.

## Bổ sung: tách nền portable (2026-12-08)

- `cutout/portable.rs`: thumbnail tối đa 640px, lấy cụm màu chiếm ít nhất 65% viền ảnh,
  xác định dung sai từ độ biến thiên màu rồi flood fill nền nối với viền. Loại mask quá nhỏ/lớn,
  chạm viền nhiều, hoặc không có màu nền chiếm ưu thế; giữ khối sản phẩm chính và đặt nền trắng.
- Windows/Linux dùng portable; macOS ưu tiên Vision và dùng portable nếu Vision không trả được view.
  Áp dụng cho ảnh và tất cả frame video qua `with_views` hiện có; ảnh gốc vẫn được giữ bên cạnh.
- Đây là xử lý màu cho nền tương đối đồng màu, không phải model semantic segmentation cho nền phức tạp.
  Không thêm dependency hoặc runtime. Không thay OCR Windows (vẫn chưa có).
- `model_version` đổi thành `dinov2-small@ed25f3a/pad224+cutout2`. Lượt đồng bộ tiếp theo tính lại
  embedding một lần; OCR và confirmation không bị xoá. Các counter xác nhận theo model mới chỉ tính
  lần xác nhận mang version mới, không phải toàn bộ lựa chọn lịch sử.
- Có regression cases nền không đều nhẹ, crop/giữ màu, nền trắng ở vùng bị xoá, bỏ qua ảnh không phù hợp
  và đường gọi non-macOS. Chưa chạy test/build theo yêu cầu người dùng; chưa đo trên media thật hay Windows thật.

## Hệ quả hiện tại
- Điểm số bị chi phối nhiều bởi loại sản phẩm và nền: hai thiết kế đồng hồ khác nhau đạt 0,84. Độ chính
  xác so với artwork **chưa đo**.
- Chưa đối chiếu số học đầu ra của bản tự dựng với bản tham chiếu Hugging Face.
- Đổi nội dung ảnh sau cùng một URL không được phát hiện. Artwork nằm trên mạng nội bộ bị chặn.
- Thông số cắt khung video đang là hằng số. FFmpeg dùng bản cài trên máy, chưa đóng gói kèm (Phase 16).
