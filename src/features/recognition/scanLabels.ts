import type { BarcodeKind, ScanFilter } from "../../types/api";

export const KIND_LABELS: Record<BarcodeKind, string> = {
  sub_barcode: "Sub barcode",
  order_code: "Mã đơn PW",
  tracking: "Mã vận chuyển",
  product_code: "Mã sản phẩm (EAN)",
  unknown: "Cần đối chiếu Industry",
};

export const FILTER_LABELS: Record<ScanFilter, string> = {
  all: "Tất cả ảnh đã quét",
  found: "Có barcode",
  multiple: "Nhiều mã khác nhau",
  none: "Không thấy barcode",
  failed: "Không quét được",
};

export const SCAN_ERRORS: Record<string, string> = {
  SCAN_FILE_MISSING: "Không còn file ảnh",
  SCAN_TOO_LARGE: "Ảnh quá lớn",
  SCAN_CORRUPT: "File ảnh hỏng",
  SCAN_UNSUPPORTED: "Định dạng chưa hỗ trợ",
  SCAN_PATH: "Đường dẫn file không hợp lệ",
  SCAN_PANIC: "Bộ đọc barcode gặp lỗi",
  SCAN_EVIDENCE_IO: "Không ghi được ảnh bằng chứng",
  SCAN_FAILED: "Quét lỗi",
  JOB_CANCELLED: "Đã hủy",
};
