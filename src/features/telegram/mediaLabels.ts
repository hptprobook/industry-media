import type { DownloadStatus } from "../../types/api";

export const STATUS_LABELS: Record<DownloadStatus, string> = {
  pending: "Chờ tải",
  downloading: "Đang tải",
  completed: "Đã tải",
  failed: "Lỗi",
  skipped: "Bỏ qua",
};

const ERRORS: Record<string, string> = {
  PACKAGING_PHOTOS_ONLY: "Group đóng gói chỉ tải ảnh",
  MEDIA_PROTECTED: "Nội dung bị chặn lưu hoặc tự hủy",
  MEDIA_LIKED: "Đã có người like, không tải",
  MEDIA_TYPE: "Định dạng không hỗ trợ",
  MEDIA_SIGNATURE: "Nội dung file không đúng định dạng khai báo",
  MEDIA_QUOTA: "Vượt hạn mức đĩa",
  MEDIA_DISK: "Không ghi được file",
  TG_MEDIA_UNAVAILABLE: "Tin nhắn hoặc file không còn",
  TG_FLOOD_WAIT: "Telegram yêu cầu chờ",
  TG_NETWORK: "Lỗi mạng",
  JOB_CANCELLED: "Đã hủy trong hàng đợi",
  CHAT_UNMONITORED: "Chat không còn được theo dõi",
};

export const mediaError = (code: string | null) => (code ? (ERRORS[code] ?? code) : null);

export function formatBytes(bytes: number | null): string {
  if (bytes === null) return "—";
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes;
  let unit = -1;
  do {
    value /= 1024;
    unit += 1;
  } while (value >= 1024 && unit < units.length - 1);
  return `${value.toFixed(1)} ${units[unit]}`;
}
