import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient } from "@tanstack/react-query";
import { AppProviders } from "../../app/AppProviders";

const mocks = vi.hoisted(() => ({
  albumList: vi.fn(),
  albumAssign: vi.fn(),
  albumUnassign: vi.fn(),
  libraryThumbnail: vi.fn(),
  libraryVideo: vi.fn(),
  libraryDelete: vi.fn(),
  uploadCheck: vi.fn(),
  uploadOrder: vi.fn(),
}));

vi.mock("../../services/backend", async (orig) => {
  const actual = await orig<typeof import("../../services/backend")>();
  return { ...actual, backend: mocks };
});

import { AlbumsPage } from "./AlbumsPage";

const suggestion = { subBarcode: "SB-1", similarity: 0.71, words: [] as string[] };

describe("AlbumsPage", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.libraryDelete.mockResolvedValue({ deleted: 1, failed: 0 });
    mocks.uploadCheck.mockResolvedValue({ orders: [{ pwOrderId: "4259999999", problem: null, files: [
      { mediaId: "m1", verdict: "upload", reasons: [] }, { mediaId: "m3", verdict: "upload", reasons: [] },
    ] }] });
    mocks.uploadOrder.mockResolvedValue({ uploaded: ["m1", "m3"], failed: [], approval: null });
    mocks.libraryThumbnail.mockResolvedValue(null);
    mocks.albumAssign.mockResolvedValue(null);
    mocks.albumUnassign.mockResolvedValue(null);
    mocks.albumList.mockResolvedValue({
      total: 1,
      orders: [{ subBarcode: "SB-1", pwOrderId: "4250432992", picture: null }],
      items: [
        {
          key: "m1",
          chatTitle: "Xưởng ảnh",
          messageDate: "2026-12-08T01:00:00Z",
          caption: "",
          downloading: 0,
          failed: 0,
          files: [
            {
              mediaId: "m1",
              mimeType: "image/jpeg",
              assigned: { subBarcode: "SB-9", pwOrderId: "4259999999" },
              suggestions: [],
            },
            { mediaId: "m2", mimeType: "image/jpeg", assigned: null, suggestions: [suggestion] },
            { mediaId: "m3", mimeType: "video/mp4", assigned: null, suggestions: [] },
          ],
        },
      ],
    });
  });

  it("assigns only what the user picked", async () => {
    const user = userEvent.setup();
    render(
      <AppProviders client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <AlbumsPage />
      </AppProviders>,
    );

    expect(await screen.findByText("Gán một phần 1/3")).toBeTruthy();
    expect(screen.getByText("Đơn 4259999999")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Phát video 3" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Gán đơn" })).toHaveProperty("disabled", true);

    await user.click(screen.getByRole("button", { name: "Gán 1 file gợi ý cho 4250432992" }));
    await waitFor(() => expect(mocks.albumAssign).toHaveBeenCalledWith("SB-1", ["m2"]));

    await user.click(screen.getByRole("checkbox", { name: "File 1" }));
    await user.click(screen.getByRole("button", { name: "Bỏ gán" }));
    await waitFor(() => expect(mocks.albumUnassign).toHaveBeenCalledWith(["m1"]));
  });
  it("shows lettering review without including it in bulk suggested assignment", async () => {
    mocks.albumList.mockResolvedValue({ total: 1,
      orders: [{ subBarcode: "SB-1", pwOrderId: "4233607945-ITC", picture: null }],
      items: [{ key: "m2", chatTitle: "Media", messageDate: "2026-12-09T10:00:00Z", caption: "", downloading: 0, failed: 0,
        files: [{ mediaId: "m2", mimeType: "image/jpeg", assigned: null,
          suggestions: [{ ...suggestion, detailMatches: 21, needsReview: true }] }] }] });
    render(<AppProviders client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><AlbumsPage /></AppProviders>);
    expect(await screen.findByText(/Hình khớp, cần kiểm tra chữ 4233607945-ITC/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: /file gợi ý cho/ })).toBeNull();
    expect(mocks.albumAssign).not.toHaveBeenCalled();
  });

  function setup() {
    return render(<AppProviders client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><AlbumsPage /></AppProviders>);
  }
  it("keeps supplement controls collapsed and deletes only the confirmed selection", async () => {
    const user = userEvent.setup(); setup();
    await screen.findByText("Gán một phần 1/3");
    expect(screen.queryByRole("textbox", { name: /Mã đơn bổ sung/ })).toBeNull();
    await user.click(screen.getByRole("checkbox", { name: "File 2" }));
    await user.click(screen.getByRole("button", { name: /Xoá \(1\)/ }));
    const dialog = await screen.findByRole("dialog");
    expect(mocks.libraryDelete).not.toHaveBeenCalled();
    await user.click(within(dialog).getByRole("button", { name: "Huỷ" }));
    expect(mocks.libraryDelete).not.toHaveBeenCalled();
  });
  it("deletes only confirmed files and expands supplement controls on demand", async () => {
    const user = userEvent.setup(); setup();
    await screen.findByText("Gán một phần 1/3");
    await user.click(screen.getByRole("checkbox", { name: "File 2" }));
    await user.click(screen.getByRole("button", { name: /Xoá \(1\)/ }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Xoá file" }));
    await waitFor(() => expect(mocks.libraryDelete).toHaveBeenCalledWith(["m2"]));
    expect(mocks.uploadOrder).not.toHaveBeenCalled();
    await user.click(screen.getByText("Bổ sung ảnh/video vào đơn đã upload"));
    expect(await screen.findByRole("textbox", { name: /Mã đơn bổ sung/ })).toBeTruthy();
  });
  it("uploads just the chosen photo and video belonging to one order", async () => {
    const value = await mocks.albumList();
    value.items[0].files[2].assigned = { subBarcode: "SB-9", pwOrderId: "4259999999" };
    mocks.albumList.mockResolvedValue(value);
    const user = userEvent.setup(); setup();
    await screen.findByText("Gán một phần 2/3");
    await user.click(screen.getByRole("checkbox", { name: "File 1" }));
    expect(screen.getByRole("button", { name: /Upload \(1\)/ })).toHaveProperty("disabled", false);
    await user.click(screen.getByRole("checkbox", { name: "File 3 · video" }));
    await user.click(screen.getByRole("button", { name: /Upload \(2\)/ }));
    await waitFor(() => expect(mocks.uploadOrder).toHaveBeenCalledWith("4259999999", ["m1", "m3"]));
    expect(mocks.albumAssign).not.toHaveBeenCalled();
    expect(mocks.libraryDelete).not.toHaveBeenCalled();
  });
  it.each(["image/jpeg", "video/mp4"])("manually uploads one %s without requiring the other kind", async (mimeType) => {
    const value = await mocks.albumList();
    value.items[0].files = [{ ...value.items[0].files[0], mimeType }];
    mocks.albumList.mockResolvedValue(value);
    mocks.uploadOrder.mockResolvedValue({ uploaded: ["m1"], failed: [], approval: null });
    const user = userEvent.setup(); setup();
    await screen.findByText("Đơn 4259999999");
    await user.click(screen.getByRole("checkbox", { name: mimeType.startsWith("video/") ? "File 1 · video" : "File 1" }));
    await user.click(screen.getByRole("button", { name: /Upload \(1\)/ }));
    await waitFor(() => expect(mocks.uploadOrder).toHaveBeenCalledWith("4259999999", ["m1"]));
  });
  it("does not upload mixed or unassigned files without choosing a target order", async () => {
    const user = userEvent.setup(); setup();
    await screen.findByText("Gán một phần 1/3");
    await user.click(screen.getByRole("checkbox", { name: /Chọn hết/ }));
    expect(screen.getByRole("button", { name: /Upload \(3\)/ })).toHaveProperty("disabled", true);
    expect(mocks.uploadCheck).not.toHaveBeenCalled();
  });
  it("assigns an explicit target before queueing only the selected files", async () => {
    const user = userEvent.setup(); setup();
    await screen.findByText("Gán một phần 1/3");
    await user.click(screen.getByRole("checkbox", { name: "File 2" }));
    await user.click(screen.getByRole("checkbox", { name: "File 3 · video" }));
    await user.click(screen.getByRole("combobox", { name: "Đơn để gán" }));
    await user.click(await screen.findByText("4250432992", { selector: ".ant-select-item-option-content *" }));
    await user.click(screen.getByRole("button", { name: /Gán & upload/ }));
    await waitFor(() => expect(mocks.albumAssign).toHaveBeenCalledWith("SB-1", ["m2", "m3"]));
    await waitFor(() => expect(mocks.uploadCheck).toHaveBeenCalledWith("4250432992"));
    expect(mocks.albumAssign.mock.invocationCallOrder[0]).toBeLessThan(mocks.uploadCheck.mock.invocationCallOrder[0] ?? 0);
    await waitFor(() => expect(mocks.uploadOrder).toHaveBeenCalledWith("4250432992", ["m2", "m3"]));
  });

});
