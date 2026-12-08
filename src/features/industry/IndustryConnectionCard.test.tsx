import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient } from "@tanstack/react-query";
import { AppProviders } from "../../app/AppProviders";
import type { IndustrySession } from "../../types/api";

const mocks = vi.hoisted(() => ({
  industryGetSession: vi.fn(),
  industryLogin: vi.fn(),
  industryLogout: vi.fn(),
  industryTestConnection: vi.fn(),
  listAuditEvents: vi.fn(async () => []),
}));

vi.mock("../../services/backend", async (orig) => {
  const actual = await orig<typeof import("../../services/backend")>();
  return { ...actual, backend: mocks };
});

import { BackendError } from "../../services/backend";
import { IndustryConnectionCard } from "./IndustryConnectionCard";

const active: IndustrySession = {
  state: "active",
  user: {
    id: "u1",
    email: "media@example.test",
    fullName: "Media Operator",
    role: { name: "Media", code: "MEDIA" },
    factory: null,
    permission: ["PWM-ORDERS-READ"],
  },
  expiresAt: null,
  canReadOrders: true,
  canUploadMedia: false,
};

const renderCard = (
  baseUrl: string | null = "https://industry.example.test/api/v1",
) =>
  render(
    <AppProviders
      client={
        new QueryClient({ defaultOptions: { queries: { retry: false } } })
      }
    >
      <IndustryConnectionCard baseUrl={baseUrl} />
    </AppProviders>,
  );

describe("IndustryConnectionCard", () => {
  beforeEach(() => {
    Object.values(mocks).forEach((m) => m.mockReset());
    mocks.listAuditEvents.mockResolvedValue([]);
  });

  it("asks for a base URL first", () => {
    mocks.industryGetSession.mockResolvedValue({ state: "notConfigured" });
    renderCard(null);
    expect(screen.getByText(/Chưa có địa chỉ Industry/)).toBeTruthy();
  });

  it("logs in, clears the password field and shows the user and permissions", async () => {
    mocks.industryGetSession.mockResolvedValue({ state: "loggedOut" });
    mocks.industryLogin.mockResolvedValue(active);
    const user = userEvent.setup({ delay: null });
    renderCard();
    expect(await screen.findByText("Chưa đăng nhập")).toBeTruthy();
    await user.type(
      screen.getByPlaceholderText("Email Industry"),
      " media@example.test ",
    );
    const pw = screen.getByPlaceholderText("Mật khẩu");
    await user.type(pw, "s3cret");
    await user.click(screen.getByRole("button", { name: /Đăng nhập/ }));
    await waitFor(() =>
      expect(mocks.industryLogin).toHaveBeenCalledWith({
        email: "media@example.test",
        password: "s3cret",
      }),
    );
    expect(
      await screen.findByText("Đã đăng nhập: Media Operator"),
    ).toBeTruthy();
    expect(screen.getByText("Đọc hàng đợi Media")).toBeTruthy();
    expect(screen.getByText("Không có quyền upload")).toBeTruthy();
    expect(screen.queryByPlaceholderText("Mật khẩu")).toBeNull();
  });

  it("shows the backend error on failed login and keeps the user logged out", async () => {
    mocks.industryGetSession.mockResolvedValue({ state: "loggedOut" });
    mocks.industryLogin.mockRejectedValue(
      new BackendError(
        "INDUSTRY_REJECTED",
        "Industry từ chối dữ liệu: Sai mật khẩu",
      ),
    );
    const user = userEvent.setup({ delay: null });
    renderCard();
    await user.type(
      await screen.findByPlaceholderText("Email Industry"),
      "media@example.test",
    );
    await user.type(screen.getByPlaceholderText("Mật khẩu"), "bad");
    await user.click(screen.getByRole("button", { name: /Đăng nhập/ }));
    expect(
      await screen.findByText("Industry từ chối dữ liệu: Sai mật khẩu"),
    ).toBeTruthy();
    expect(
      (screen.getByPlaceholderText("Mật khẩu") as HTMLInputElement).value,
    ).toBe("");
  });

  it("tests the connection and logs out", async () => {
    mocks.industryGetSession.mockResolvedValue(active);
    mocks.industryTestConnection.mockResolvedValue({
      health: { status: "ok", db: "ok" },
      latencyMs: 42,
    });
    mocks.industryLogout.mockResolvedValue({ state: "loggedOut" });
    const user = userEvent.setup({ delay: null });
    renderCard();
    await user.click(
      await screen.findByRole("button", { name: /Kiểm tra kết nối/ }),
    );
    expect(await screen.findByText("Kết nối Industry OK (42 ms)")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: /Đăng xuất/ }));
    expect(await screen.findByText("Chưa đăng nhập")).toBeTruthy();
    expect(mocks.industryLogout).toHaveBeenCalledTimes(1);
  });
});
