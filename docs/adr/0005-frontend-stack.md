# ADR 0005 — Frontend: React 19 + Vite 8 + antd 6 + TanStack Query 5, TypeScript 6

- Trạng thái: Chấp nhận (2026-12-07)

## Quyết định
- Dùng bản stable mới nhất tại thời điểm tạo: React 19, Vite 8, antd 6 (locale `vi_VN`), TanStack Query 5.
- TypeScript **6.x** thay vì 7.0: `typescript-eslint` 8.74 chưa hỗ trợ TS 7 (báo lỗi khi chạy). Nâng cấp
  khi typescript-eslint hỗ trợ.
- Không dùng router: 3 trang, điều hướng bằng state + antd `Menu`. Thêm router khi số trang tăng.
- Server state qua TanStack Query; service `backend.ts` là điểm duy nhất gọi `invoke`.
- Test: Vitest + Testing Library + jsdom, mock lớp `backend`.
