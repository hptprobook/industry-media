import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient } from "@tanstack/react-query";
import { AppProviders } from "../../app/AppProviders";
import type { DesktopSettings } from "../../types/api";

const mocks = vi.hoisted(() => ({ desktopGetSettings: vi.fn(), desktopUpdateSettings: vi.fn() }));
vi.mock("../../services/backend", async (orig) => ({
  ...await orig<typeof import("../../services/backend")>(), backend: mocks,
}));
import { DesktopSettingsCard } from "./DesktopSettingsCard";

function mount() {
  render(<AppProviders client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><DesktopSettingsCard /></AppProviders>);
}

describe("DesktopSettingsCard", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.desktopGetSettings.mockResolvedValue({ runInBackground: false, launchAtLogin: false });
    mocks.desktopUpdateSettings.mockImplementation(async (settings: DesktopSettings) => settings);
  });
  it("only changes startup and background preferences when saved", async () => {
    const user = userEvent.setup();
    mount();
    const background = await screen.findByRole("switch", { name: "Tiếp tục chạy khi đóng cửa sổ" });
    const startup = screen.getByRole("switch", { name: "Khởi động cùng Windows/macOS" });
    expect(background.getAttribute("aria-checked")).toBe("false");
    expect(startup.getAttribute("aria-checked")).toBe("false");
    await user.click(background);
    await user.click(startup);
    expect(mocks.desktopUpdateSettings).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Lưu cài đặt chạy nền" }));
    await waitFor(() => expect(mocks.desktopUpdateSettings.mock.calls[0]?.[0]).toEqual({ runInBackground: true, launchAtLogin: true }));
  });
  it("allows both preferences to be disabled again", async () => {
    mocks.desktopGetSettings.mockResolvedValue({ runInBackground: true, launchAtLogin: true });
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("switch", { name: "Tiếp tục chạy khi đóng cửa sổ" }));
    await user.click(screen.getByRole("switch", { name: "Khởi động cùng Windows/macOS" }));
    await user.click(screen.getByRole("button", { name: "Lưu cài đặt chạy nền" }));
    await waitFor(() => expect(mocks.desktopUpdateSettings.mock.calls[0]?.[0]).toEqual({ runInBackground: false, launchAtLogin: false }));
  });
  it("shows a failed save without reporting success", async () => {
    mocks.desktopUpdateSettings.mockRejectedValue({ code: "CONFIG", message: "Login item bị từ chối" });
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("switch", { name: "Khởi động cùng Windows/macOS" }));
    await user.click(screen.getByRole("button", { name: "Lưu cài đặt chạy nền" }));
    expect(await screen.findByText(/Login item bị từ chối/)).toBeTruthy();
    expect(screen.queryByText("Đã lưu cài đặt chạy nền")).toBeNull();
  });
});
