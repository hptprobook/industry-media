import type { Job, JobCategory, JobState } from "../../types/api";
import { mediaError } from "../telegram/mediaLabels";
import { SCAN_ERRORS } from "../recognition/scanLabels";
import { ARTWORK_ERRORS } from "../artwork/artworkLabels";

export const CATEGORY_LABELS: Record<JobCategory, string> = {
  telegram_sync: "Đồng bộ Telegram",
  download: "Tải media",
  recognition: "Nhận diện",
  artwork_index: "So artwork",
  image_processing: "Xử lý ảnh",
  video_processing: "Xử lý video",
  upload: "Upload",
  cleanup: "Dọn dẹp",
};

export const STATE_LABELS: Record<JobState, string> = {
  pending: "Đang chờ",
  running: "Đang chạy",
  completed: "Hoàn tất",
  failed: "Lỗi",
  cancelled: "Đã hủy",
};

const JOB_ERRORS: Record<string, string> = {
  JOB_TIMEOUT: "Quá thời gian cho phép",
  JOB_INTERRUPTED: "Bị gián đoạn, sẽ chạy lại",
  JOB_SHUTDOWN: "Tạm dừng do đóng ứng dụng",
  JOB_PAYLOAD: "Dữ liệu job không hợp lệ",
  CLEANUP_IO: "Không dọn được file tạm",
  TG_NOT_LOGGED_IN: "Chưa đăng nhập Telegram",
  ...SCAN_ERRORS,
  ...ARTWORK_ERRORS,
};

export const jobError = (code: string) =>
  JOB_ERRORS[code] ?? mediaError(code) ?? code;

export const canCancel = (job: Job) =>
  job.state === "pending" || job.state === "running" || job.state === "failed";
export const canRetry = (job: Job) =>
  job.state === "failed" || job.state === "cancelled";
