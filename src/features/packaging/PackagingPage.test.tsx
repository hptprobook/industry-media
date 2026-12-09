import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient } from "@tanstack/react-query";
import { AppProviders } from "../../app/AppProviders";
const mocks = vi.hoisted(() => ({ getConfig: vi.fn(), updateConfig: vi.fn(), packagingList: vi.fn(), packagingScan: vi.fn(), packagingUpload: vi.fn(), telegramMonitorStatus: vi.fn(), libraryThumbnail: vi.fn() }));
vi.mock("../../services/backend", async (orig) => ({ ...await orig<typeof import("../../services/backend")>(), backend: mocks }));
import { PackagingPage } from "./PackagingPage";
function show() { render(<AppProviders client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><PackagingPage /></AppProviders>); }
describe("PackagingPage", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.getConfig.mockResolvedValue({ packagingAutoUploadEnabled: false, dryRun: true });
    mocks.updateConfig.mockResolvedValue({ packagingAutoUploadEnabled: true, dryRun: false });
    mocks.telegramMonitorStatus.mockResolvedValue({ chats: [{ chatId: "2", workflow: "packaging" }] });
    mocks.libraryThumbnail.mockResolvedValue(null);
    mocks.packagingList.mockResolvedValue({ status: { running: false, phase: "done", scanned: 1, uploaded: 0, held: 1, message: null },
      albums: { total: 1, items: [{ key: "1:2:g77", chatTitle: "Packing", messageDate: "2026-12-09", monitored: true,
        photos: [{ mediaId: "one", mimeType: "image/jpeg", downloadStatus: "completed", state: "review", detectedCode: null, manualCode: null, reason: "Không thấy nhãn OrderID rõ ràng" }] }] } });
  });
  it("enables the independent photo-only switch without uploading from a card", async () => {
    const user = userEvent.setup(); show();
    const toggle = await screen.findByRole("switch", { name: "Tự động upload ảnh đóng gói" });
    await waitFor(() => expect(toggle.hasAttribute("disabled")).toBe(false));
    await user.click(toggle);
    await waitFor(() => expect(mocks.updateConfig).toHaveBeenCalledWith({ packagingAutoUploadEnabled: true, dryRun: false }));
    expect(mocks.packagingUpload).not.toHaveBeenCalled();
  });
  it("keeps an OCR failure in its album and allows manual upload of the selected photo", async () => {
    mocks.packagingUpload.mockResolvedValue({ uploaded: ["one"], failed: [] });
    const user = userEvent.setup(); show();
    expect(await screen.findByText("Không thấy nhãn OrderID rõ ràng")).toBeTruthy();
    const button = screen.getByRole("button", { name: /Upload ảnh đã chọn \(1\)/ });
    expect(button.hasAttribute("disabled")).toBe(true);
    await user.type(screen.getByRole("textbox", { name: "Mã đơn album 1:2:g77" }), "4244230949");
    await user.click(button);
    await waitFor(() => expect(mocks.packagingUpload).toHaveBeenCalledWith({ albumKey: "1:2:g77", orderCode: "4244230949", mediaIds: ["one"] }));
  });
});
