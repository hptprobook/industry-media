import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient } from "@tanstack/react-query";
import { AppProviders } from "../../app/AppProviders";

const mocks = vi.hoisted(() => ({
  libraryList: vi.fn(),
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

    await userEvent.click(within(dialog).getByRole("button", { name: "Xoá" }));
    await waitFor(() => expect(mocks.libraryDelete).toHaveBeenCalledWith(["a", "bb", "ccc"]));
    expect(await screen.findByRole("button", { name: /Xoá đã chọn \(0\)/ })).toBeTruthy();
  });
});
