import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient } from "@tanstack/react-query";
import { AppProviders } from "../../app/AppProviders";
import type { TelegramStatus } from "../../types/api";

const mocks = vi.hoisted(() => ({
  telegramGetStatus: vi.fn(),
  telegramSaveCredentials: vi.fn(),
  telegramClearCredentials: vi.fn(),
  telegramRequestCode: vi.fn(),
  telegramSubmitCode: vi.fn(),
  telegramSubmitPassword: vi.fn(),
  telegramCancelLogin: vi.fn(),
  telegramLogout: vi.fn(),
  telegramRestore: vi.fn(),
  listAuditEvents: vi.fn(async () => []),
}));

vi.mock("../../services/backend", async (orig) => {
  const actual = await orig<typeof import("../../services/backend")>();
  return { ...actual, backend: mocks };
});

import { BackendError } from "../../services/backend";
import { TelegramConnectionCard } from "./TelegramConnectionCard";

const st = (over: Partial<TelegramStatus>): TelegramStatus => ({
  state: "loggedOut",
  apiId: 123456,
  phoneMasked: null,
  passwordHint: null,
  user: null,
  hasStoredSession: false,
  errorCode: null,
  ...over,
});

const HASH = "0123456789abcdef0123456789abcdef";

const renderCard = () =>
  render(
    <AppProviders client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <TelegramConnectionCard />
    </AppProviders>,
  );

/** Fake backend: a command's result becomes what later `get_status` refetches return. */
let current: TelegramStatus;
const serve = (initial: TelegramStatus) => {
  current = initial;
  mocks.telegramGetStatus.mockImplementation(async () => current);
};
const answer = (fn: ReturnType<typeof vi.fn>, next: TelegramStatus) =>
  fn.mockImplementation(async () => (current = next));

describe("TelegramConnectionCard", () => {
  beforeEach(() => {
    Object.values(mocks).forEach((m) => m.mockReset());
    mocks.listAuditEvents.mockResolvedValue([]);
  });

  it("validates the API hash and sends credentials, clearing the field", async () => {
    serve(st({ state: "notConfigured", apiId: null }));
    answer(mocks.telegramSaveCredentials, st({}));
    const user = userEvent.setup({ delay: null });
    renderCard();
    await user.type(await screen.findByPlaceholderText("API ID"), "123456");
    await user.type(screen.getByPlaceholderText("API hash"), "not-hex");
    await user.click(screen.getByRole("button", { name: /Lưu API/ }));
    expect(await screen.findByText("API hash gồm 32 ký tự hex")).toBeTruthy();
    expect(mocks.telegramSaveCredentials).not.toHaveBeenCalled();

    const hash = screen.getByPlaceholderText("API hash");
    await user.clear(hash);
    await user.type(hash, HASH);
    await user.click(screen.getByRole("button", { name: /Lưu API/ }));
    await waitFor(() =>
      expect(mocks.telegramSaveCredentials).toHaveBeenCalledWith({ apiId: 123456, apiHash: HASH }),
    );
    expect(await screen.findByPlaceholderText("Số điện thoại (+84…)")).toBeTruthy();
    expect(screen.queryByText(HASH)).toBeNull();
  });

  it("walks phone → code → 2FA → authorized and clears secret fields", async () => {
    serve(st({}));
    answer(mocks.telegramRequestCode, st({ state: "awaitingCode", phoneMasked: "+84•••67" }));
    answer(mocks.telegramSubmitCode, st({ state: "awaitingPassword", passwordHint: "thú cưng" }));
    answer(
      mocks.telegramSubmitPassword,
      st({
        state: "authorized",
        user: { id: "9007199254740993", displayName: "Media Bot", username: null, phoneMasked: "+84•••67" },
      }),
    );
    const user = userEvent.setup({ delay: null });
    renderCard();
    await user.type(await screen.findByPlaceholderText("Số điện thoại (+84…)"), "+84901234567");
    await user.click(screen.getByRole("button", { name: /Gửi mã/ }));
    await waitFor(() => expect(mocks.telegramRequestCode).toHaveBeenCalledWith("+84901234567"));

    await user.type(await screen.findByPlaceholderText("Mã xác nhận"), "12345");
    await user.click(screen.getByRole("button", { name: /Xác nhận/ }));
    await waitFor(() => expect(mocks.telegramSubmitCode).toHaveBeenCalledWith("12345"));

    expect(await screen.findByText("Gợi ý: thú cưng")).toBeTruthy();
    await user.type(screen.getByPlaceholderText("Mật khẩu 2FA"), "hunter2");
    await user.click(screen.getByRole("button", { name: /Đăng nhập/ }));
    await waitFor(() => expect(mocks.telegramSubmitPassword).toHaveBeenCalledWith("hunter2"));

    expect(await screen.findByText("Đã đăng nhập: Media Bot")).toBeTruthy();
    expect(screen.getByText("9007199254740993")).toBeTruthy();
    expect(screen.queryByPlaceholderText("Mật khẩu 2FA")).toBeNull();
  });

  it("shows the backend error (FLOOD_WAIT) and stays on the same step", async () => {
    serve(st({}));
    mocks.telegramRequestCode.mockRejectedValue(
      new BackendError("TG_FLOOD_WAIT", "Telegram yêu cầu chờ 420 giây trước khi thử lại"),
    );
    const user = userEvent.setup({ delay: null });
    renderCard();
    await user.type(await screen.findByPlaceholderText("Số điện thoại (+84…)"), "+84901234567");
    await user.click(screen.getByRole("button", { name: /Gửi mã/ }));
    expect((await screen.findAllByText(/chờ 420 giây/)).length).toBeGreaterThan(0);
    expect(screen.getByPlaceholderText("Số điện thoại (+84…)")).toBeTruthy();
  });

  it("offers retry when offline and logout when authorized", async () => {
    serve(st({ state: "offline", errorCode: "TG_NETWORK" }));
    answer(
      mocks.telegramRestore,
      st({ state: "authorized", user: { id: "1", displayName: "A", username: null, phoneMasked: null } }),
    );
    const user = userEvent.setup({ delay: null });
    renderCard();
    await user.click(await screen.findByRole("button", { name: /Thử kết nối lại/ }));
    expect(await screen.findByText("Đã đăng nhập: A")).toBeTruthy();
    expect(screen.getByRole("button", { name: /Đăng xuất/ })).toBeTruthy();
  });
});
