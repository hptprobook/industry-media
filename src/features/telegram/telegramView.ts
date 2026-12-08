import type { Status } from "../../components/StatusTag";
import type { TelegramStatus } from "../../types/api";

export interface TelegramView {
  status: Status;
  label: string;
  detail: string | null;
}

/** Human-readable (Vietnamese) state of the Telegram session. */
export function describeTelegram(s: TelegramStatus | undefined): TelegramView {
  switch (s?.state) {
    case undefined:
      return { status: "pending", label: "Đang kiểm tra…", detail: null };
    case "notConfigured":
      return { status: "pending", label: "Chưa nhập API ID / API hash", detail: null };
    case "loggedOut":
      return { status: "pending", label: "Chưa đăng nhập", detail: null };
    case "awaitingCode":
      return { status: "pending", label: "Đang chờ mã xác nhận", detail: s.phoneMasked };
    case "awaitingPassword":
      return { status: "pending", label: "Đang chờ mật khẩu 2FA", detail: s.phoneMasked };
    case "authorized":
      return {
        status: "ok",
        label: `Đã đăng nhập: ${s.user?.displayName ?? "Telegram"}`,
        detail: [s.user?.username ? `@${s.user.username}` : null, s.user?.phoneMasked ?? null]
          .filter(Boolean)
          .join(" · ") || null,
      };
    case "offline":
      return {
        status: "error",
        label: "Có phiên đã lưu nhưng không kết nối được Telegram",
        detail: null,
      };
  }
}
