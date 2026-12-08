import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient } from "@tanstack/react-query";
import { AppProviders } from "../../app/AppProviders";

const mocks = vi.hoisted(() => ({
  albumList: vi.fn(),
  albumAssign: vi.fn(),
  albumUnassign: vi.fn(),
  libraryThumbnail: vi.fn(),
  libraryVideo: vi.fn(),
}));

vi.mock("../../services/backend", async (orig) => {
  const actual = await orig<typeof import("../../services/backend")>();
  return { ...actual, backend: mocks };
});

import { AlbumsPage } from "./AlbumsPage";

const suggestion = { subBarcode: "SB-1", similarity: 0.71, words: [] as string[] };

describe("AlbumsPage", () => {
  beforeEach(() => {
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
});
