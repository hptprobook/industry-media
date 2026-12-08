# ADR 0006 — Industry HTTP client & session

Status: Accepted (Phase 02)

## Quyết định
- Client reqwest + rustls, luôn verify TLS; `https_only`; không follow redirect; không log header; Authorization đánh dấu sensitive.
- Retry/backoff chỉ cho GET. upload-batch không idempotent và `PUT /media/complete` đổi trạng thái sản xuất nên không bao giờ retry tự động.
- Trait `IndustryClient` + `MockIndustryClient` để test không cần server thật.
- Session: chỉ lưu `{baseUrl,userId,token}` trong keychain; không lưu email/password. Industry chỉ có JWT, không refresh/logout endpoint → logout là xoá token local.
- Response 200 với `success:false` được map thành lỗi `Rejected`.

## Hệ quả
- Upload thất bại từng file được báo qua `failed[]`; không đánh dấu COMPLETED khi chưa xác nhận.
- Cần Industry bổ sung các API ở INDUSTRY_API_CONTRACT.md mục B.
