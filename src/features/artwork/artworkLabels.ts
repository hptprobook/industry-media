/** Codes from the artwork sync job, including the Industry ones it can end with. */
export const ARTWORK_ERRORS: Record<string, string> = {
  ARTWORK_FULL_SCAN_FAILED: "Chưa so khớp xong toàn bộ; chưa upload đợt này",
  AUTOMATION_WAITING_FOR_MEDIA: "Chờ tải xong rồi quét toàn bộ trước khi upload",
  ARTWORK_URL: "Link artwork không hợp lệ (chỉ nhận https)",
  ARTWORK_BLOCKED_HOST: "Link trỏ tới địa chỉ nội bộ, bị chặn",
  ARTWORK_HTTP: "Máy chủ artwork từ chối",
  ARTWORK_NETWORK: "Không tải được artwork",
  ARTWORK_TOO_LARGE: "File artwork quá lớn",
  ARTWORK_NOT_IMAGE: "File không phải ảnh đọc được",
  ARTWORK_FFMPEG_MISSING: "Chưa cài FFmpeg nên không đọc được video",
  ARTWORK_OCR_FAILED: "Không đọc được chữ trong ảnh",
  ARTWORK_MEDIA_UNREADABLE: "Không đọc được ảnh/video đã tải",
  ARTWORK_CACHE_IO: "Không ghi được cache artwork",
  ARTWORK_AI_UNAVAILABLE: "Không kết nối được ViLao. Hãy kiểm tra mạng",
  ARTWORK_AI_KEY: "API key ViLao chưa nhập hoặc không đúng",
  ARTWORK_AI_BALANCE: "Tài khoản ViLao đã hết số dư",
  ARTWORK_AI_FAILED: "Model AI trả lời lỗi. Hãy thử model trong Cài đặt",
  INDUSTRY_NOT_CONFIGURED: "Chưa nhập địa chỉ server Industry (trang Cài đặt)",
  INDUSTRY_NOT_LOGGED_IN: "Chưa đăng nhập Industry (trang Cài đặt)",
  INDUSTRY_UNAUTHORIZED: "Phiên Industry hết hạn, hãy đăng nhập lại",
  INDUSTRY_FORBIDDEN: "Tài khoản không có quyền xem danh sách đơn",
  INDUSTRY_NETWORK: "Không kết nối được Industry",
  INDUSTRY_TIMEOUT: "Industry phản hồi quá lâu",
  INDUSTRY_SERVER_ERROR: "Industry báo lỗi máy chủ",
  INDUSTRY_DECODE: "Dữ liệu Industry trả về không đúng định dạng",
};

export const artworkError = (code: string) => ARTWORK_ERRORS[code] ?? code;
