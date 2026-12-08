import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient } from "@tanstack/react-query";
import { AppProviders } from "../../app/AppProviders";

const CHAT_ID = "-9007199254740993";

const mocks = vi.hoisted(() => ({
  telegramGetStatus: vi.fn(),
  telegramListChats: vi.fn(),
  telegramSetChatMonitored: vi.fn(),
  telegramSyncHistory: vi.fn(),
  telegramMonitorStatus: vi.fn(),
  telegramListMedia: vi.fn(),
  telegramRetryFailedMedia: vi.fn(),
  listAuditEvents: vi.fn(async () => []),
}));

vi.mock("../../services/backend", async (orig) => {
  const actual = await orig<typeof import("../../services/backend")>();
  return { ...actual, backend: mocks };
});

import { formatBytes } from "./mediaLabels";
import { TelegramPage } from "./TelegramPage";

const status = (state: string) => ({
  state,
  apiId: 123456,
  phoneMasked: null,
  passwordHint: null,
  user: null,
  hasStoredSession: true,
  errorCode: null,
});

const chat = (over: object) => ({
  chatId: CHAT_ID,
  kind: "supergroup",
  title: "Xưởng ảnh",
  username: null,
  protected: false,
  monitored: false,
  ...over,
});

const renderPage = () =>
  render(
    <AppProviders
      client={
        new QueryClient({ defaultOptions: { queries: { retry: false } } })
      }
    >
      <TelegramPage />
    </AppProviders>,
  );

describe("TelegramPage", () => {
  beforeEach(() => {
    Object.values(mocks).forEach((m) => m.mockReset());
    mocks.telegramGetStatus.mockResolvedValue(status("authorized"));
    mocks.telegramListChats.mockResolvedValue([
      chat({}),
      chat({ chatId: "-2", title: "Kênh khóa", protected: true }),
    ]);
    mocks.telegramMonitorStatus.mockResolvedValue({
      connected: true,
      pausedSeconds: 42,
      lastErrorCode: null,
      quotaExceeded: false,
      chats: [],
      counts: {
        pending: 0,
        downloading: 0,
        completed: 0,
        failed: 0,
        skipped: 0,
        completedBytes: 0,
      },
      usedBytes: 0,
      quotaBytes: 1024,
    });
    mocks.telegramListMedia.mockResolvedValue({ items: [], total: 0 });
    mocks.telegramSetChatMonitored.mockResolvedValue(undefined);
  });

  it("does not load chats before login", async () => {
    mocks.telegramGetStatus.mockResolvedValue(status("loggedOut"));
    renderPage();
    await screen.findByText("Chưa đăng nhập");
    expect(mocks.telegramListChats).not.toHaveBeenCalled();
  });

  it("asks for the rights confirmation before monitoring, keeping the id as a string", async () => {
    const user = userEvent.setup();
    renderPage();
    await user.click(
      await screen.findByRole(
        "switch",
        { name: "Theo dõi Xưởng ảnh" },
        { timeout: 5000 },
      ),
    );
    expect(mocks.telegramSetChatMonitored).not.toHaveBeenCalled();
    await user.click(
      await screen.findByRole(
        "button",
        { name: "Tôi có quyền, bật theo dõi" },
        { timeout: 5000 },
      ),
    );
    await waitFor(() =>
      expect(mocks.telegramSetChatMonitored).toHaveBeenCalled(),
    );
    expect(mocks.telegramSetChatMonitored.mock.calls[0]?.[0]).toEqual({
      chatId: CHAT_ID,
      monitored: true,
      rightsConfirmed: true,
    });
  });

  it("offers no switch for protected chats and shows the flood wait", async () => {
    renderPage();
    await screen.findByText("Chặn lưu nội dung", {}, { timeout: 5000 });
    expect(
      screen.queryByRole("switch", { name: "Theo dõi Kênh khóa" }),
    ).toBeNull();
    await screen.findByText(/Tiếp tục sau 42 giây/);
  });

  it("formats sizes", () => {
    expect(formatBytes(null)).toBe("—");
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(20480 * 1024 * 1024)).toBe("20.0 GB");
  });
});
