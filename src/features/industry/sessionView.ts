import dayjs from "dayjs";
import type { Status } from "../../components/StatusTag";
import type { IndustrySession } from "../../types/api";

export interface SessionView {
  status: Status;
  label: string;
  detail: string | null;
}

const fmtExp = (exp: number | null) => (exp ? `hết hạn ${dayjs.unix(exp).format("DD/MM HH:mm")}` : null);

/** Human-readable (Vietnamese) state of the Industry session. */
export function describeSession(s: IndustrySession | undefined): SessionView {
  switch (s?.state) {
    case undefined:
      return { status: "pending", label: "Đang kiểm tra…", detail: null };
    case "notConfigured":
      return { status: "pending", label: "Chưa cấu hình URL", detail: null };
    case "loggedOut":
      return { status: "pending", label: "Chưa đăng nhập", detail: null };
    case "expired":
      return { status: "error", label: "Phiên hết hạn, cần đăng nhập lại", detail: null };
    case "active":
      return {
        status: "ok",
        label: `Đã đăng nhập: ${s.user.fullName ?? s.user.email ?? s.user.id}`,
        detail: fmtExp(s.expiresAt),
      };
    case "unverified":
      return {
        status: "pending",
        label: "Có phiên đã lưu, chưa xác minh với Industry",
        detail: [fmtExp(s.expiresAt), s.errorCode !== "NOT_VERIFIED" ? s.errorCode : null]
          .filter(Boolean)
          .join(" · ") || null,
      };
  }
}
