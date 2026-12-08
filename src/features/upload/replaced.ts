import type { UploadOutcome } from "../../types/api";

/** What was done to a QC Lỗi order before its files were sent; empty for any other order. */
export function replaced({ reopened, removed }: UploadOutcome): string {
  return [
    reopened ? "Đã chuyển QC Lỗi → Hoàn Thiện." : "",
    removed.length > 0 ? `Đã xoá ${removed.length} media cũ.` : "",
  ]
    .filter(Boolean)
    .join(" ");
}
