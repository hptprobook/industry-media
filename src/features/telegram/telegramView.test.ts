import { describe, expect, it } from "vitest";
import type { TelegramStatus } from "../../types/api";
import { describeTelegram } from "./telegramView";

const base: TelegramStatus = {
  state: "loggedOut",
  apiId: 1,
  phoneMasked: null,
  passwordHint: null,
  user: null,
  hasStoredSession: false,
  errorCode: null,
};

describe("describeTelegram", () => {
  it("covers every state", () => {
    expect(describeTelegram(undefined).label).toBe("Đang kiểm tra…");
    expect(describeTelegram({ ...base, state: "notConfigured" }).label).toMatch(/API ID/);
    expect(describeTelegram(base).label).toBe("Chưa đăng nhập");
    expect(describeTelegram({ ...base, state: "awaitingCode", phoneMasked: "+84•••67" }).detail).toBe("+84•••67");
    expect(describeTelegram({ ...base, state: "awaitingPassword" }).label).toMatch(/2FA/);
    expect(describeTelegram({ ...base, state: "offline" }).status).toBe("error");
  });

  it("keeps a 64-bit id out of the label and shows the user", () => {
    const v = describeTelegram({
      ...base,
      state: "authorized",
      user: { id: "9007199254740993", displayName: "Media Bot", username: "mbot", phoneMasked: "+84•••67" },
    });
    expect(v).toEqual({ status: "ok", label: "Đã đăng nhập: Media Bot", detail: "@mbot · +84•••67" });
  });
});
