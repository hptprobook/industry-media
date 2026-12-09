# Industry API Contract (as-is, đọc từ source)

Nguồn: `industry/industry-be` và `industry/industry-fe`, đọc ngày 2026-12-07. Desktop **chỉ** gọi các endpoint ở mục A.
Mục B là đề xuất: chưa tồn tại trên Industry, desktop chưa gọi. Không truy cập DB Industry.

## 0. Quy ước chung
| Mục | Giá trị |
|---|---|
| Base URL | Người dùng cấu hình, HTTPS bắt buộc, gồm global prefix, ví dụ `https://<industry-host>/api/v1` (`main.ts`: `setGlobalPrefix('api/v1')`). Không hardcode trong app. |
| Auth | `Authorization: Bearer <JWT>` (passport-jwt). Không cookie session, không refresh token, không OAuth/Lark SSO phía BE. |
| Hạn token | Claim `exp` trong JWT (`JWT_EXPIRATION_TIME`, ví dụ 3600s). Response login không trả `expiresIn`. |
| Header khác | `X-Requested-With: vi` (FE dùng để chọn ngôn ngữ message). `Accept: application/json`. |
| Envelope thành công | `{ success: boolean, data?: any, message?: string, total?: number, totalCount?: number }` |
| Envelope lỗi | `{ statusCode: number, success: false, message: string, stackTrace?: string }` (CustomExceptionFilter). Validation → `422`. |
| Chú ý | Một số service trả **HTTP 200 với `success:false`** → client phải xét `success`. |
| Permission | `@Permission([a,b])` = có một trong các mã; role "Admin"/"Super Admin" luôn qua. Thiếu quyền → `403`. Token sai/hết hạn → `401`. |
| Rate limit | 5001 request/phút/IP (`express-rate-limit`) → `429`. |
| Body limit | JSON 10mb; multipart media ≤128MB/file, ≤50 file/request. |

## A. Endpoint có thật

### A1. `GET /health` — public
Response `200` (không bọc envelope): `{ status: "ok"|"degraded", db: "ok"|"down", uptimeSec, rssMB, heapUsedMB, httpPool, timestamp }`.
Desktop dùng cho `test_connection` (chỉ đọc `status`, `db`).

### A2. `POST /auth/login` — public
Body `{ "email": string(email), "password": string }`.
- `200` `{ success: true, data: { userId: string, accessToken: string } }`
- `400` sai định dạng email hoặc sai email/password (message đã dịch).
Desktop: không lưu password; chỉ lưu `accessToken` vào OS keychain.

### A3. `GET /auth/me` — `@Auth()`
`200` `{ success: true, data: UserDto }`. Trường desktop dùng: `_id`/`id`, `email`, `fullName`, `role{_id,name,code}`,
`factory{name,code}`, `permission: string[]`. `401` khi token hết hạn/sai, user không active.

### A4. Logout
**Không có endpoint.** JWT stateless → desktop xóa token khỏi keychain. Token cũ vẫn hợp lệ phía server tới `exp`.

### A5. `GET /orders/get-list-sub-barcode` — PWM-ORDERS-READ
Query (hàng đợi Media giống `TableStageOrders status="finish"` của industry-fe):
`status=finish`, `includeQcErrorReturnFor=media`, `orderType=normal`, `sortPriorityFirst=true`,
`startDate`, `endDate` (bắt buộc, chuỗi UTC ISO), `pageIndex` (≥1), `totalItem` (1..100), `q?` (subBarcode/pwOrderId/sku, phân tách dấu phẩy).
`200` `{ success, data: Row[] }`. Row là projection, không có DTO chính thức; trường FE dùng:
`subBarcode, pwOrderId, status, sku, quantity, orderName, productType, design, priority, dateReceived, hasTicket, orderId{_id, isCustoms, hasTicket}`.
Phase 13 dùng thêm `design[].media.{url, thumb_url}`: service không `select` field nên Row có sẵn. Đã đối chiếu
với server thật (2026-12-07, 22 đơn). `mockup` cũng có trong Row nhưng là ảnh sản phẩm mẫu của listing, app không dùng.

### A6. `GET /orders/count-list-sub-barcode` — PWM-ORDERS-READ
Cùng query với A5. `200` `{ success, data: [{ totalSub: number }] }`.

### A7. `GET /orders/detail-order?pwOrderId=` — PWM-ORDERS-READ
`200` `{ success, data }` — chi tiết đơn (shape lớn, desktop giữ dạng JSON thô ở Phase 02).
Desktop đọc `data.children[]`: `itemId` (= `orderItemId`), `sku`, `productType`, `design`. Không có sub barcode.

### A7b. `GET /orders/detail-order-sub-barcode?orderItemId=&pageIndex=&totalItem=` — PWM-ORDERS-READ
`200` `{ success, data: { total, data: [{ subBarcode, status, sku, ... }] } }`. Lỗi trả `success: false`.
Dùng ở upload dry run (Phase 09) để biết sub barcode và trạng thái thật của đơn.

### A8. `GET /media/by-barcode/:subBarcode` — PWM-ORDERS-READ
`200` `{ success: true, data: MediaCapture[] }`. MediaCapture: `_id, subBarcode, subOrderItemId, orderItemId, orderId,
pwOrderId, fileUrl, fileName, mimeType, size, uploadedBy{_id,email,fullName}, createdAt`.
Dùng để reconcile trước/ sau upload (thay cho verify_upload).

### A9. `GET /media/by-order/:orderId` — PWM-ORDERS-READ
Như A8 theo `orderId` (Mongo ObjectId). orderId không hợp lệ → `200 {success:false, data:[]}`.

### A10. `PUT /media/upload-batch` — PWM-ORDERS-EDIT | PWM-PACKAGE-EDIT
`multipart/form-data`: `files` (lặp lại, ≤50, ≤128MB/file), `barcodes` = JSON string mảng subBarcode cùng thứ tự file.
`200` `{ success: true, data: { uploaded: MediaCapture[], failed: [{ subBarcode, reason }] } }` — **lỗi từng file vẫn HTTP 200**.
Điều kiện: SubOrderItem tồn tại và `status ∈ {finish, media, qc, packaged, assize, labeled, shipped}`, ngược lại `failed` với reason `Đơn chưa hoàn thiện`.
**Không idempotent**: mỗi lần gọi lưu file mới `<timestamp>_<subBarcode>_<originalname>` → không retry tự động.
Desktop (Phase 09): gửi mỗi request một file, chỉ khi user bấm upload; tên file `tele_<sha256[..16]>.<ext>` để reconcile qua A8.

### A11. `PUT /media/complete` — PWM-ORDERS-EDIT | PWM-PACKAGE-EDIT
Body `{ orderIds: string[] }` (ObjectId). Chuyển order FINISH→MEDIA, đẩy CRM Pending Approval, verify CRM.
`200` `{ success, data: { completedOrderIds, skippedOrderIds, statusSkippedOrderIds, failedOrderIds, completedOrders, skippedOrders[{orderId,reason}], failedOrders[{orderId,crmStatus,reason}] } }`
hoặc `200 {success:false, message}`. **Thay đổi trạng thái sản xuất** → desktop chỉ gọi sau upload user đã xác nhận (hoặc nút gửi lại); chỉ coi là hoàn tất khi
`orderId ∈ completedOrderIds`.

### A12. `PUT /orders/:orderId/force-status` — PWM-ORDERS-EDIT
Body `{ "status": "finish", "fromQcError": true }`. Chỉ chuyển các sub item đang `qc-error`; đặt `itemStatus` mọi order item; không ghi `Order.status` nên không sync CRM. Desktop chỉ gọi cho đơn QC Lỗi, trước khi xoá media. `upload-batch` (A10) từ chối item còn `qc-error`.

### A13. `DELETE /media/:mediaId` — PWM-ORDERS-EDIT | PWM-PACKAGE-EDIT
Body `{ "pwOrderId", "fileUrl" }`. Gỡ liên kết ở CRM rồi soft-delete; gọi lại được (idempotent). Desktop không tự retry.

Hàng đợi QC Lỗi: A5/A6 với `status=qc-error`, **không** gửi `includeQcErrorReturnFor` (đơn Hoàn Thiện vẫn là `status=finish&includeQcErrorReturnFor=media`).

### A14. `PUT /media/sync-crm` — PWM-ORDERS-EDIT | PWM-PACKAGE-EDIT

Body `{ orderIds: [ObjectId] }`. Response `{ success, data: { syncedOrderIds, skippedOrderIds, failedOrderIds } }`.
For explicit photo supplementation only: `syncMediaToCrm` forwards all current active captures with `preserveStatus=true`; CRM persists media while skipping approval auto-transition. A selected order is confirmed synced only when present in `syncedOrderIds` and absent from failed/skipped lists. No automatic PUT retry; files remain local until sync is confirmed. Does not call A11 or reopen QC.

### Không dùng
`PUT /media/complete-pending-approval` (admin), `POST /auth/register`.

## B. Đề xuất cho Industry (tài liệu, chưa implement, không sửa source Industry)
| Interface spec | Hiện trạng | Đề xuất |
|---|---|---|
| refresh_session | Không có refresh token | `POST /auth/refresh` với refresh token xoay vòng, hoặc chấp nhận đăng nhập lại khi hết hạn (desktop đang làm vậy). |
| logout | Không có | `POST /auth/logout` revoke token (nếu cần thu hồi phiên máy trạm). |
| find_order_by_barcode | Gián tiếp qua `q` của A5 hoặc A8 | `GET /orders/by-sub-barcode/:subBarcode` trả SubOrderItem + order tối thiểu (status, orderId, pwOrderId). |
| get_order_item | Không có endpoint riêng | Gộp vào đề xuất trên. |
| get_order_artworks / download_artwork | Link artwork nằm trong field `design` của row | Endpoint trả danh sách artwork có checksum + URL tải có ký; desktop chỉ tải từ host allowlist. |
| validate_media_upload | Chỉ biết sau khi upload (`failed[]`) | `POST /media/validate` (dry-run: barcode tồn tại, status hợp lệ, quyền). |
| Idempotency upload | Không có | Header `Idempotency-Key` cho `PUT /media/upload-batch`, hoặc field `clientUploadId` lưu trên MediaCapture để reconcile. |
| verify_upload | Reconcile qua A8 bằng fileName/size | Trả `sha256` trong MediaCapture để đối chiếu checksum. |
| notify_media_completed | A11 (có đổi trạng thái) | Giữ A11; desktop gọi sau khi user bấm upload và xác nhận, khi mọi file đã vào (hoặc bấm gửi lại). |
| Streaming upload lớn | Multer memory storage (buffer toàn file trong RAM) | Upload trực tiếp lên storage bằng presigned URL. |
