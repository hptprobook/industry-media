# ADR 0012 — So ảnh bằng XFeat và OCR, bỏ DINOv2

Trạng thái: Accepted, 2026-12-08. Thay ADR 0011 theo yêu cầu người dùng vì DINOv2 quá chậm.

- Xoá implementation DINO và dependency Candle. Không tải/nạp DINO weights, kể cả fallback hoặc benchmark runtime.
- XFeat dense ONNX đóng kèm chạy RTen CPU. Mỗi view tối đa 192 descriptor64, input128..512px.
- Summary mean-pool/L2 chỉ dùng shortlist20; không phải learned global embedding hoặc confidence.
  Không áp dụng ngưỡng cosine0.6. Chất lượng shortlist cần kiểm chứng trên dữ liệu thật.
- Xét từng media: ưu tiên kết quả OCR khớp chữ; media còn lại tiếp tục so XFeat mutual nearest
  neighbours/ambiguity filtering và RANSAC homography hai chiều. Giữ điều kiện >=12 inliers,
  tỷ lệ >=35%, độ phủ >=8% ở cả hai ảnh; chỉ kiểm tra ba cặp view có summary gần nhất để giới hạn chi phí video.
- Giữ ảnh gốc, thêm view tách nền; dùng chung decode cho OCR/XFeat. Descriptor chỉ trích một lần và cache theo version.
- Dùng bảng summary hiện có với version XFeat-only; schema cũ không bị xoá. Migration11 thêm bảng pair evidence
  để Album và So artwork dùng cùng kết quả. Ghi evidence sau từng pair/media; refresh UI chỉ đọc DB.
- Cache thumbnail/OCR cũ được dùng lại; xác nhận của người dùng giữ nguyên và luôn có quyền ưu tiên.
  Model/cache DINO cũ nằm trên máy không còn được app sử dụng; không tự xoá dữ liệu cũ của người dùng.
- Không tự xác nhận đơn hoặc tự upload. Windows chưa được kiểm chứng trực tiếp.

## Điều chỉnh 2026-12-08 — ghép kết quả theo từng media

Một media khớp OCR không dừng so hình cho cả đơn. Danh sách ứng viên giữ cả media khớp chữ và ứng viên hình; shortlist geometry chỉ tính media chưa khớp chữ. Kết quả hiển thị là hợp OCR, geometry đã xác minh và lựa chọn của người dùng, với OCR đứng trước. Không tự xác nhận hoặc tự upload. Pair cache được dùng lại; các cặp trước đây bị bỏ qua được tính ở lượt quét tiếp theo.
