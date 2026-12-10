import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ConfigProvider } from "antd";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { MediaGallery, type GalleryItem } from "./MediaGallery";
import { MediaPreview } from "./MediaPreview";

const mocks = vi.hoisted(() => ({ libraryThumbnail: vi.fn(), libraryVideo: vi.fn() }));
vi.mock("../services/backend", async (orig) => ({
  ...await orig<typeof import("../services/backend")>(), backend: mocks,
}));
const photo = (mediaId: string): GalleryItem => ({ mediaId, mimeType: "image/jpeg", label: mediaId, picture: `data:image/jpeg;base64,${mediaId}` });
const video: GalleryItem = { mediaId: "video", mimeType: "video/mp4", label: "video" };
function Group({ title, items, loadItems }: { title: string; items: GalleryItem[]; loadItems?: () => Promise<GalleryItem[]> }) {
  return <MediaGallery title={title} items={items} {...(loadItems && { loadItems })}>
    {items.map(item => <MediaPreview key={item.mediaId} {...item} picture={item.picture ?? null} label={item.label ?? item.mediaId} width={100} height={100} />)}
  </MediaGallery>;
}
function mount(children: React.ReactNode) {
  return render(<QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}><ConfigProvider theme={{ token: { motion: false } }}>{children}</ConfigProvider></QueryClientProvider>);
}

describe("MediaGallery", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.libraryVideo.mockResolvedValue(new Uint8Array([1, 2]));
    mocks.libraryThumbnail.mockResolvedValue(null);
    URL.createObjectURL = vi.fn(() => "blob:gallery-video");
    URL.revokeObjectURL = vi.fn();
  });
  it("navigates photos and video with mouse and keyboard within the current group, and closes with Escape", async () => {
    const user = userEvent.setup();
    mount(<><Group title="Đơn A" items={[photo("one"), video, photo("three")]} /><Group title="Đơn B" items={[photo("other")]} /></>);
    expect(mocks.libraryVideo).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Xem one" }));
    expect(await screen.findByText("Đơn A · 1/3")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "right" }));
    expect(await screen.findByText("Đơn A · 2/3")).toBeTruthy();
    await waitFor(() => expect(document.querySelector("video")?.getAttribute("src")).toBe("blob:gallery-video"));
    fireEvent.keyDown(screen.getByLabelText("video"), { key: "ArrowRight", keyCode: 39 });
    expect(await screen.findByText("Đơn A · 3/3")).toBeTruthy();
    expect(URL.revokeObjectURL).toHaveBeenCalledWith("blob:gallery-video");
    await user.keyboard("{ArrowRight}");
    expect(screen.getByText("Đơn A · 3/3")).toBeTruthy();
    await user.keyboard("{ArrowLeft}");
    expect(await screen.findByText("Đơn A · 2/3")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "left" }));
    expect(await screen.findByText("Đơn A · 1/3")).toBeTruthy();
    fireEvent.keyDown(window, { key: "Escape", keyCode: 27 });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await user.click(screen.getByRole("button", { name: "Xem other" }));
    expect(await screen.findByText("Đơn B · 1/1")).toBeTruthy();
    await user.keyboard("{ArrowLeft}{ArrowRight}");
    expect(screen.getByText("Đơn B · 1/1")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Đóng xem media" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });
  it("expands library metadata beyond the grid page while keeping the clicked item selected", async () => {
    const user = userEvent.setup();
    mount(<Group title="Thư viện" items={[photo("middle")]} loadItems={async () => [photo("first"), photo("middle"), photo("last")]} />);
    await user.click(screen.getByRole("button", { name: "Xem middle" }));
    expect(await screen.findByText("Thư viện · 2/3")).toBeTruthy();
    await user.keyboard("{ArrowRight}");
    expect(await screen.findByText("Thư viện · 3/3")).toBeTruthy();
    expect(mocks.libraryVideo).not.toHaveBeenCalled();
  });
  it("does not create a video URL if loading finishes after closing", async () => {
    let finish!: (bytes: Uint8Array<ArrayBuffer>) => void;
    mocks.libraryVideo.mockReturnValue(new Promise<Uint8Array<ArrayBuffer>>(resolve => { finish = resolve; }));
    const user = userEvent.setup();
    mount(<Group title="Album" items={[video]} />);
    await user.click(screen.getByRole("button", { name: "Phát video" }));
    await waitFor(() => expect(mocks.libraryVideo).toHaveBeenCalledWith("video"));
    fireEvent.keyDown(window, { key: "Escape", keyCode: 27 });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await act(async () => finish(new Uint8Array([1])));
    expect(URL.createObjectURL).not.toHaveBeenCalled();
  });
  it("keeps navigation available when a video cannot be loaded", async () => {
    mocks.libraryVideo.mockRejectedValue(new Error("File mất"));
    const user = userEvent.setup();
    mount(<Group title="Album" items={[video, photo("next")]} />);
    await user.click(screen.getByRole("button", { name: "Phát video" }));
    expect(await screen.findByText("Không mở được video")).toBeTruthy();
    await user.keyboard("{ArrowRight}");
    expect(await screen.findByText("Album · 2/2")).toBeTruthy();
  });
});
