import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient } from "@tanstack/react-query";
import { AppProviders } from "../../app/AppProviders";
const mocks = vi.hoisted(() => ({ getConfig: vi.fn(), updateConfig: vi.fn(), packagingList: vi.fn(), packagingScan: vi.fn(), packagingSetStep: vi.fn(), packagingUpload: vi.fn(), packagingSetIgnored: vi.fn(), telegramMonitorStatus: vi.fn(), libraryThumbnail: vi.fn() }));
vi.mock("../../services/backend", async (orig) => ({ ...await orig<typeof import("../../services/backend")>(), backend: mocks }));
import { PackagingPage } from "./PackagingPage";
function show() { render(<AppProviders client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><PackagingPage /></AppProviders>); }
describe("PackagingPage", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.packagingSetIgnored.mockResolvedValue(1);
    mocks.getConfig.mockResolvedValue({ packagingAutoUploadEnabled: false, dryRun: true });
    mocks.updateConfig.mockResolvedValue({ packagingAutoUploadEnabled: true, dryRun: false });
    mocks.telegramMonitorStatus.mockResolvedValue({ chats: [{ chatId: "2", workflow: "packaging" }] });
    mocks.libraryThumbnail.mockResolvedValue(null);
    mocks.packagingSetStep.mockResolvedValue(null);
    mocks.packagingList.mockResolvedValue({ downloading: true, scanning: false, counts: { toDownload: 3, toScan: 1, toUpload: 0 }, status: { running: false, phase: "done", total: 1, scanned: 1, ready: 0, uploaded: 0, failed: 0, held: 1, message: null },
      albums: { total: 1, items: [{ key: "1:2:g77", chatTitle: "Packing", messageDate: "2026-12-09", monitored: true,
        photos: [{ mediaId: "one", mimeType: "image/jpeg", downloadStatus: "completed", state: "review", ignored: false, detectedCode: null, manualCode: null, reason: "Không thấy nhãn OrderID rõ ràng" }] }] } });
  });
  it("stops downloading and starts scanning independently", async () => {
    const user = userEvent.setup(); show();
    await user.click(await screen.findByRole("button", { name: "Dừng tải ảnh" }));
    await waitFor(() => expect(mocks.packagingSetStep).toHaveBeenCalledWith("download", false));
    const scan = screen.getByRole("button", { name: "Bắt đầu quét mã" });
    await waitFor(() => expect(scan.hasAttribute("disabled")).toBe(false));
    await user.click(scan);
    await waitFor(() => expect(mocks.packagingSetStep).toHaveBeenCalledWith("scan", true));
    expect(mocks.updateConfig).not.toHaveBeenCalled();
  });
  it("starts uploading without uploading from a card", async () => {
    const user = userEvent.setup(); show();
    const start = await screen.findByRole("button", { name: "Bắt đầu upload" });
    await waitFor(() => expect(start.hasAttribute("disabled")).toBe(false));
    await user.click(start);
    await waitFor(() => expect(mocks.updateConfig).toHaveBeenCalledWith({ packagingAutoUploadEnabled: true, dryRun: false }));
    expect(mocks.packagingUpload).not.toHaveBeenCalled();
  });
  it("keeps an OCR failure in its album and allows manual upload of the selected photo", async () => {
    mocks.packagingUpload.mockResolvedValue({ uploaded: ["one"], failed: [] });
    const user = userEvent.setup(); show();
    expect(await screen.findByText("Không thấy nhãn OrderID rõ ràng")).toBeTruthy();
    const button = screen.getByRole("button", { name: /Upload \(1\)/ });
    expect(button.hasAttribute("disabled")).toBe(true);
    await user.type(screen.getByRole("textbox", { name: "Mã đơn album 1:2:g77" }), "4244230949");
    await user.click(button);
    await waitFor(() => expect(mocks.packagingUpload).toHaveBeenCalledWith({ albumKey: "1:2:g77", orderCode: "4244230949", mediaIds: ["one"] }));
  });
  it("skips only selected photos without uploading or requiring an order code", async () => {
    const value = await mocks.packagingList();
    value.albums.items[0].photos.push({ ...value.albums.items[0].photos[0], mediaId: "two" });
    mocks.packagingList.mockResolvedValue(value);
    const user = userEvent.setup(); show();
    const boxes = await screen.findAllByRole("checkbox", { name: "Chọn ảnh" });
    await user.click(boxes[1] as HTMLElement);
    await user.click(screen.getByRole("button", { name: "Bỏ qua (1)" }));
    await waitFor(() => expect(mocks.packagingSetIgnored).toHaveBeenCalledWith({ albumKey: "1:2:g77", mediaIds: ["one"], ignored: true }));
    expect(mocks.packagingUpload).not.toHaveBeenCalled();
  });
  it("restores an ignored photo without making it eligible for upload before refresh", async () => {
    const value = await mocks.packagingList(); value.albums.items[0].photos[0].ignored = true;
    mocks.packagingList.mockResolvedValue(value);
    const user = userEvent.setup(); show();
    await user.click(await screen.findByRole("button", { name: "Khôi phục ảnh" }));
    await waitFor(() => expect(mocks.packagingSetIgnored).toHaveBeenCalledWith({ albumKey: "1:2:g77", mediaIds: ["one"], ignored: false }));
    expect(screen.queryByRole("button", { name: /Upload \(/ })).toBeNull();
    expect(mocks.packagingUpload).not.toHaveBeenCalled();
  });
  it("keeps manual actions open while automatic is running", async () => {
    const value = await mocks.packagingList(); value.status.running = true;
    mocks.packagingList.mockResolvedValue(value); show();
    expect(await screen.findByRole("button", { name: "Bỏ qua ảnh" })).toHaveProperty("disabled", false);
  });

  it("lists manual uploads and cancels one that is still waiting", async () => {
    const value = await mocks.packagingList();
    value.queue = [{ mediaId: "one", albumKey: "1:2:g77", orderCode: "4244230949", sending: false }];
    mocks.packagingList.mockResolvedValue(value);
    const user = userEvent.setup(); show();
    await user.click(await screen.findByRole("button", { name: "Huỷ upload ảnh đơn 4244230949" }));
    await waitFor(() => expect(mocks.packagingSetIgnored).toHaveBeenCalledWith({ albumKey: "1:2:g77", mediaIds: ["one"], ignored: true }));
  });

  it("returns to the first page after skipping so the last page cannot become stranded", async () => {
    const value = await mocks.packagingList(); value.albums.total = 11;
    mocks.packagingList.mockResolvedValue(value);
    const user = userEvent.setup(); show();
    await user.click(within(await screen.findByTitle("2")).getByRole("button"));
    await waitFor(() => expect(mocks.packagingList).toHaveBeenCalledWith("review", 10, 10));
    await user.click(await screen.findByRole("button", { name: "Bỏ qua ảnh" }));
    await waitFor(() => expect(mocks.packagingSetIgnored).toHaveBeenCalled());
    await waitFor(() => expect(mocks.packagingList).toHaveBeenLastCalledWith("review", 10, 0));
  });

});
