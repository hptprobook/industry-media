import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient } from "@tanstack/react-query";
import { AppProviders } from "../../app/AppProviders";

const mocks = vi.hoisted(() => ({
  libraryList: vi.fn(),
  libraryImport: vi.fn(),
  libraryIds: vi.fn(),
  libraryThumbnail: vi.fn(),
  libraryDelete: vi.fn(),
}));

vi.mock("../../services/backend", async (orig) => {
  const actual = await orig<typeof import("../../services/backend")>();
  return { ...actual, backend: mocks };
});

import { LibraryPage } from "./LibraryPage";

const item = (id: string, mimeType: string) => ({
  id,
  chatTitle: "Xưởng ảnh",
  messageDate: `2026-12-07T0${id.length}:00:00Z`,
  mimeType,
  fileSize: 2048,
  caption: "",
  confirmed: false,
});

describe("LibraryPage", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.libraryImport.mockResolvedValue({ mediaId: "local-one" });
    mocks.libraryList.mockResolvedValue({
      total: 30,
      totalBytes: 61440,
      items: [item("a", "image/jpeg"), item("bb", "video/mp4")],
    });
    mocks.libraryIds.mockResolvedValue(["a", "bb", "ccc"]);
    mocks.libraryThumbnail.mockResolvedValue("data:image/jpeg;base64,AA==");
    mocks.libraryDelete.mockResolvedValue({ deleted: 3, failed: 0 });
  });

  it("selects every file and deletes them only after confirming", async () => {
    render(
      <AppProviders client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <LibraryPage />
      </AppProviders>,
    );
    expect(await screen.findByText("Video", { selector: "span.ant-tag" })).toBeTruthy();

    await userEvent.click(screen.getByRole("button", { name: /Chọn tất cả/ }));
    await userEvent.click(await screen.findByRole("button", { name: /Xoá đã chọn \(3\)/ }));
    const dialog = await screen.findByRole("dialog");
    expect(mocks.libraryDelete).not.toHaveBeenCalled();

    await userEvent.click(within(dialog).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(mocks.libraryDelete).toHaveBeenCalledWith(["a", "bb", "ccc"]));
    expect(await screen.findByRole("button", { name: /Xoá đã chọn \(0\)/ })).toBeTruthy();
  });
  it("imports selected images and redraws the image library", async () => {
    const user = userEvent.setup();
    render(<AppProviders client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><LibraryPage /></AppProviders>);
    const first = new File(["photo"], "Ảnh.png", { type: "image/png" });
    const second = new File(["photo"], "second.jpg", { type: "image/jpeg" });
    await user.upload(screen.getByLabelText("Chọn ảnh từ máy"), [first, second]);
    expect(await screen.findByText("Đã thêm 2 ảnh từ máy")).toBeTruthy();
    expect(mocks.libraryImport).toHaveBeenNthCalledWith(1, first);
    expect(mocks.libraryImport).toHaveBeenNthCalledWith(2, second);
    await waitFor(() => expect(mocks.libraryList).toHaveBeenCalledWith({ kind: "image", limit: 24, offset: 0 }));
  });

  it("reports a failed image and still imports the next file", async () => {
    mocks.libraryImport.mockRejectedValueOnce({ code: "VALIDATION", message: "Ảnh bị lỗi" });
    const user = userEvent.setup();
    render(<AppProviders client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><LibraryPage /></AppProviders>);
    await user.upload(screen.getByLabelText("Chọn ảnh từ máy"), [new File(["bad"], "bad.png", { type: "image/png" }), new File(["ok"], "ok.png", { type: "image/png" })]);
    expect(await screen.findByText("bad.png: Ảnh bị lỗi")).toBeTruthy();
    expect(await screen.findByText("Đã thêm 1 ảnh từ máy")).toBeTruthy();
    expect(mocks.libraryImport).toHaveBeenCalledTimes(2);
  });

  it("rejects an oversized image before reading or sending its bytes", async () => {
    const user = userEvent.setup();
    render(<AppProviders client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><LibraryPage /></AppProviders>);
    const file = new File(["image"], "large.png", { type: "image/png" });
    Object.defineProperty(file, "size", { value: 20 * 1024 * 1024 + 1 });
    await user.upload(screen.getByLabelText("Chọn ảnh từ máy"), file);
    expect(await screen.findByText(/large.png:.*20 MB/)).toBeTruthy();
    expect(mocks.libraryImport).not.toHaveBeenCalled();
  });

});
