import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient } from "@tanstack/react-query";
import { AppProviders } from "../../app/AppProviders";

const mocks = vi.hoisted(() => ({
  artworkOverview: vi.fn(),
  getConfig: vi.fn(),
  updateConfig: vi.fn(),
  jobsOverview: vi.fn(),
  jobsSetPaused: vi.fn(),
  artworkSync: vi.fn(),
  artworkOrders: vi.fn(),
  artworkConfirm: vi.fn(),
  artworkConfirmAll: vi.fn(),
  artworkReject: vi.fn(),
  artworkRestoreRejected: vi.fn(),
  libraryVideo: vi.fn(),
  artworkAddOrder: vi.fn(),
  artworkRemoveOrder: vi.fn(),
  orderMedia: vi.fn(),
  albumAssign: vi.fn(),
  uploadCheck: vi.fn(),
  uploadOrder: vi.fn(),
  libraryThumbnail: vi.fn(),
}));

vi.mock("../../services/backend", async (orig) => {
  const actual = await orig<typeof import("../../services/backend")>();
  return { ...actual, backend: mocks };
});

import { ArtworkPage } from "./ArtworkPage";

const photo = (mediaId: string, rank: number, confirmed: boolean) => ({
  mediaId,
  rank,
  similarity: 0.84,
  words: [] as string[],
  picture: null,
  chatTitle: "Xưởng ảnh",
  messageDate: "2026-12-07T01:00:00Z",
  mediaType: "photo",
  mimeType: "image/jpeg",
  caption: "",
  confirmed,
});

describe("ArtworkPage", () => {
  beforeEach(() => {
    mocks.getConfig.mockResolvedValue({ autoUploadEnabled: false, dryRun: true });
    mocks.updateConfig.mockResolvedValue({ autoUploadEnabled: true, dryRun: false });
    mocks.jobsOverview.mockResolvedValue([]);
    mocks.orderMedia.mockResolvedValue({ assigned: [], siblings: [] });
    mocks.libraryThumbnail.mockResolvedValue(null);
    mocks.artworkOverview.mockResolvedValue({
      modelInstalled: true,
      ffmpegFound: true,
      syncing: false,
      syncError: "INDUSTRY_NOT_LOGGED_IN",
      errors: [],
      counts: {
        orders: 1,
        ordersWithoutArtwork: 0,
        picturesReady: 1,
        picturesFailed: 0,
        picturesUnsupported: 0,
        picturesWaiting: 0,
        lastSyncedAt: null,
        confirmed: 1,
        confirmedTop1: 1,
        confirmedTop5: 1,
        mediaTotal: 2,
        mediaReady: 2,
        mediaFailed: 0,
        mediaRead: 2,
      },
    });
    mocks.artworkOrders.mockResolvedValue({
      total: 1,
      items: [
        {
          order: {
            subBarcode: "SB-1",
            pwOrderId: "4250432992",
            orderName: "Đơn A",
            productType: null,
            sku: null,
          },
          artwork: ["data:image/jpeg;base64,AA=="],
          words: [],
          photos: [photo("m1", 1, true), photo("m2", 2, false)],
        },
      ],
    });
    mocks.artworkConfirm.mockResolvedValue(null);
  });

  it("enables batch automation without starting a per-order upload from the UI", async () => {
    const user = userEvent.setup();
    render(<AppProviders client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <ArtworkPage />
    </AppProviders>);
    const toggle = await screen.findByRole("switch", { name: "Tự động quét và upload theo đợt" });
    await waitFor(() => expect(toggle.hasAttribute("disabled")).toBe(false));
    await user.click(toggle);
    await waitFor(() => expect(mocks.updateConfig).toHaveBeenCalledWith({ autoUploadEnabled: true, dryRun: false }));
    expect(mocks.uploadOrder).not.toHaveBeenCalled();
  });

  it("lists orders with their closest photos and saves or takes back a choice", async () => {
    render(
      <AppProviders
        client={
          new QueryClient({ defaultOptions: { queries: { retry: false } } })
        }
      >
        <ArtworkPage />
      </AppProviders>,
    );
    expect(await screen.findByText(/Chưa đăng nhập Industry/)).toBeTruthy();
    expect(await screen.findByText("4250432992")).toBeTruthy();
    expect(screen.queryByText("SB-1")).toBeNull();
    expect(screen.queryByText(/0\.84|84%/)).toBeNull();

    await userEvent.click(
      screen.getByRole("button", { name: "Đúng ảnh đơn này" }),
    );
    await waitFor(() =>
      expect(mocks.artworkConfirm).toHaveBeenCalledWith({
        mediaId: "m2",
        subBarcode: "SB-1",
        rank: 2,
        similarity: 0.84,
      }),
    );
    await userEvent.click(screen.getByRole("button", { name: "Bỏ chọn" }));
    await waitFor(() =>
      expect(mocks.artworkConfirm).toHaveBeenLastCalledWith({ mediaId: "m1" }),
    );
  });

  it("shows text, photo and video matches together and lets the user confirm a geometry match", async () => {
    const list = await mocks.artworkOrders();
    mocks.artworkOrders.mockResolvedValue({
      ...list,
      items: [{
        ...list.items[0],
        words: ["MASON"],
        photos: [
          { ...photo("text", 1, false), words: ["MASON"], similarity: null },
          { ...photo("detail", 2, false), detailMatches: 18, similarity: null },
          { ...photo("video", 3, false), detailMatches: 15, similarity: null,
            mediaType: "video", mimeType: "video/mp4" },
        ],
      }],
    });
    render(
      <AppProviders client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <ArtworkPage />
      </AppProviders>,
    );
    expect(await screen.findByText("Ảnh/video gợi ý")).toBeTruthy();
    const choices = screen.getAllByRole("button", { name: "Đúng ảnh đơn này" });
    expect(choices).toHaveLength(3);
    expect(screen.getByText("18 điểm khớp")).toBeTruthy();
    expect(screen.getByText("15 điểm khớp")).toBeTruthy();
    await userEvent.click(choices[1] as HTMLElement);
    await waitFor(() => expect(mocks.artworkConfirm).toHaveBeenCalledWith({
      mediaId: "detail", subBarcode: "SB-1", rank: 2,
    }));
  });

  it("marks a wrong photo for an order and can take that back", async () => {
    mocks.artworkReject.mockResolvedValue(null);
    mocks.artworkRestoreRejected.mockResolvedValue(null);
    const list = await mocks.artworkOrders();
    mocks.artworkOrders.mockResolvedValue({
      ...list,
      items: [{ ...list.items[0], rejected: 1 }],
    });
    render(
      <AppProviders
        client={
          new QueryClient({ defaultOptions: { queries: { retry: false } } })
        }
      >
        <ArtworkPage />
      </AppProviders>,
    );
    // Only the photo without an answer can be marked wrong.
    await userEvent.click(
      await screen.findByRole("button", { name: "Nhầm, không phải đơn này" }),
    );
    await waitFor(() =>
      expect(mocks.artworkReject).toHaveBeenCalledWith({
        mediaId: "m2",
        subBarcode: "SB-1",
      }),
    );
    const undo = screen.getByRole("button", { name: "Hoàn tác" });
    await waitFor(() => expect(undo.hasAttribute("disabled")).toBe(false));
    await userEvent.click(undo);
    await waitFor(() =>
      expect(mocks.artworkRestoreRejected).toHaveBeenCalledWith("SB-1"),
    );
  });

  it("confirms every photo of an order that has no answer yet", async () => {
    mocks.artworkConfirmAll.mockResolvedValue(null);
    render(
      <AppProviders
        client={
          new QueryClient({ defaultOptions: { queries: { retry: false } } })
        }
      >
        <ArtworkPage />
      </AppProviders>,
    );
    await userEvent.click(
      await screen.findByRole("button", { name: "Khớp hết (1)" }),
    );
    await waitFor(() =>
      expect(mocks.artworkConfirmAll).toHaveBeenCalledWith({
        subBarcode: "SB-1",
        picks: [{ mediaId: "m2", rank: 2, similarity: 0.84 }],
      }),
    );
  });

  it("marks a video with a play button and loads it only when opened", async () => {
    URL.createObjectURL = vi.fn(() => "blob:video");
    URL.revokeObjectURL = vi.fn();
    mocks.libraryVideo.mockResolvedValue(new ArrayBuffer(4));
    const page = await mocks.artworkOrders();
    const video = {
      ...photo("v1", 2, false),
      mediaType: "video",
      mimeType: "video/mp4",
    };
    mocks.artworkOrders.mockResolvedValue({
      total: 1,
      items: [{ ...page.items[0], photos: [photo("m1", 1, false), video] }],
    });
    render(
      <AppProviders
        client={
          new QueryClient({ defaultOptions: { queries: { retry: false } } })
        }
      >
        <ArtworkPage />
      </AppProviders>,
    );
    const play = await screen.findByRole("button", { name: "Phát video 2" });
    expect(screen.queryByRole("button", { name: "Phát video 1" })).toBeNull();
    expect(mocks.libraryVideo).not.toHaveBeenCalled();
    await userEvent.click(play);
    await waitFor(() =>
      expect(document.querySelector("video")?.getAttribute("src")).toBe(
        "blob:video",
      ),
    );
    expect(mocks.libraryVideo).toHaveBeenCalledWith("v1");
  });

  it("shows partial suggestions and allows confirmation while media are still being read", async () => {
    const overview = await mocks.artworkOverview();
    mocks.artworkOverview.mockResolvedValue({
      ...overview,
      syncing: true,
      counts: { ...overview.counts, mediaReady: 1, mediaRead: 1 },
    });
    render(
      <AppProviders
        client={
          new QueryClient({ defaultOptions: { queries: { retry: false } } })
        }
      >
        <ArtworkPage />
      </AppProviders>,
    );
    const reading = await screen.findByRole("region", { name: "Đọc chữ" });
    expect(within(reading).getByText("1 / 2")).toBeTruthy();
    await screen.findByText("4250432992");
    expect(within(reading).getByText("50%")).toBeTruthy();
    await userEvent.click(
      screen.getByRole("button", { name: "Đúng ảnh đơn này" }),
    );
    await waitFor(() =>
      expect(mocks.artworkConfirm).toHaveBeenCalledWith({
        mediaId: "m2",
        subBarcode: "SB-1",
        rank: 2,
        similarity: 0.84,
      }),
    );
    expect(screen.getByRole("button", { name: "Bỏ chọn" })).toBeTruthy();
  });

  it("shows text and appearance matches while image analysis is still running", async () => {
    const overview = await mocks.artworkOverview();
    // Image analysis still running: an order matched by text does not wait for it.
    mocks.artworkOverview.mockResolvedValue({
      ...overview,
      syncing: true,
      counts: { ...overview.counts, mediaReady: 0 },
    });
    const order = (subBarcode: string, pwOrderId: string) => ({
      subBarcode,
      pwOrderId,
      orderName: null,
      productType: null,
      sku: null,
    });
    mocks.artworkOrders.mockResolvedValue({
      total: 2,
      items: [
        {
          order: order("SB-2", "4262570954"),
          artwork: ["data:image/jpeg;base64,AA=="],
          words: ["ISAMARIE"],
          photos: [
            { ...photo("m3", 1, false), similarity: null, words: ["ISAMARIE"] },
          ],
        },
        {
          order: order("SB-3", "4258442085"),
          artwork: ["data:image/jpeg;base64,AA=="],
          words: ["MASON"],
          photos: [{ ...photo("m4", 1, false), words: [] }],
        },
      ],
    });
    render(
      <AppProviders
        client={
          new QueryClient({ defaultOptions: { queries: { retry: false } } })
        }
      >
        <ArtworkPage />
      </AppProviders>,
    );
    expect(await screen.findByText(/#1 · “ISAMARIE”/)).toBeTruthy();
    expect(screen.getByText(/Chưa khớp chữ/)).toBeTruthy();
    const buttons = screen.getAllByRole("button", { name: "Đúng ảnh đơn này" });
    expect(buttons).toHaveLength(2);
    const first = buttons[0];
    if (!first) throw new Error("Missing text match confirmation");
    await userEvent.click(first);
    await waitFor(() =>
      expect(mocks.artworkConfirm).toHaveBeenCalledWith({
        mediaId: "m3",
        subBarcode: "SB-2",
        rank: 1,
      }),
    );
  });

  it("offers look-alikes when no photo carries the artwork text", async () => {
    const page = await mocks.artworkOrders();
    mocks.artworkOrders.mockResolvedValue({
      total: 1,
      items: [{ ...page.items[0], words: ["MASON"] }],
    });
    render(
      <AppProviders
        client={
          new QueryClient({ defaultOptions: { queries: { retry: false } } })
        }
      >
        <ArtworkPage />
      </AppProviders>,
    );
    expect(await screen.findByText(/Chưa khớp chữ/)).toBeTruthy();
    expect(
      screen.getByRole("button", { name: "Đúng ảnh đơn này" }),
    ).toBeTruthy();
  });

  it("fetches an order by its code", async () => {
    mocks.artworkAddOrder.mockResolvedValue(1);
    render(
      <AppProviders
        client={
          new QueryClient({ defaultOptions: { queries: { retry: false } } })
        }
      >
        <ArtworkPage />
      </AppProviders>,
    );
    await userEvent.type(
      screen.getByLabelText("Mã đơn"),
      " 4256497989 {Enter}",
    );
    await waitFor(() =>
      expect(mocks.artworkAddOrder).toHaveBeenCalledWith("4256497989"),
    );
    expect(await screen.findByText(/Đã lấy đơn/)).toBeTruthy();
  });

  it("adds the rest of a group and uploads from the order", async () => {
    mocks.orderMedia.mockResolvedValue({
      assigned: [{ mediaId: "m1", mimeType: "image/jpeg" }],
      siblings: [{ mediaId: "m3", mimeType: "image/jpeg" }],
    });
    mocks.albumAssign.mockResolvedValue(null);
    mocks.uploadCheck.mockResolvedValue({
      orders: [
        {
          key: "4250432992",
          pwOrderId: "4250432992",
          status: "finish",
          existing: 0,
          problem: null,
          qcError: false,
          toRemove: 0,
          files: [
            {
              mediaId: "m1",
              mimeType: "image/jpeg",
              size: 1,
              verdict: "upload",
              reasons: [],
            },
          ],
        },
      ],
    });
    mocks.uploadOrder.mockResolvedValue({
      uploaded: ["m1"],
      failed: [],
      reopened: false,
      removed: [],
      approval: null,
    });
    const user = userEvent.setup();
    render(
      <AppProviders client={new QueryClient()}>
        <ArtworkPage />
      </AppProviders>,
    );

    await user.click(
      await screen.findByRole("button", { name: "Thêm hết vào đơn" }),
    );
    expect(mocks.albumAssign).toHaveBeenCalledWith("SB-1", ["m3"]);

    expect(mocks.uploadCheck).not.toHaveBeenCalled();
    // One click: no dialog and no second question.
    await user.click(screen.getByRole("button", { name: /Upload đơn này$/ }));
    const queue = await screen.findByRole("region", {
      name: "Hàng đợi upload",
    });
    expect(
      await within(queue).findByText("Industry đã nhận 1 file."),
    ).toBeTruthy();
    expect(mocks.uploadOrder).toHaveBeenCalledWith("4250432992", ["m1"]);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("queues orders one after another and holds a file that needs a look", async () => {
    mocks.orderMedia.mockResolvedValue({
      assigned: [{ mediaId: "m1", mimeType: "image/jpeg" }],
      siblings: [],
    });
    const data = await mocks.artworkOrders();
    const other = {
      ...data.items[0],
      order: {
        ...data.items[0].order,
        subBarcode: "SB-2",
        pwOrderId: "4250000000",
      },
    };
    mocks.artworkOrders.mockResolvedValue({
      total: 2,
      items: [data.items[0], other],
    });
    const plan = (pwOrderId: string, verdict: string) => ({
      orders: [
        {
          key: pwOrderId,
          pwOrderId,
          status: "finish",
          existing: 0,
          problem: null,
          qcError: false,
          toRemove: 0,
          files: [
            {
              mediaId: "m1",
              mimeType: "image/jpeg",
              size: 1,
              verdict,
              reasons: verdict === "review" ? ["Có thể đã upload rồi"] : [],
            },
          ],
        },
      ],
    });
    let release = () => {};
    mocks.uploadCheck
      .mockReset()
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            release = () => resolve(plan("4250432992", "upload"));
          }),
      )
      .mockResolvedValueOnce(plan("4250000000", "review"));
    mocks.uploadOrder.mockReset().mockResolvedValue({
      uploaded: ["m1"],
      failed: [],
      reopened: false,
      removed: [],
      approval: null,
    });
    const user = userEvent.setup();
    render(
      <AppProviders client={new QueryClient()}>
        <ArtworkPage />
      </AppProviders>,
    );

    await waitFor(() =>
      expect(
        screen.getAllByRole("button", { name: /Upload đơn này$/ }),
      ).toHaveLength(2),
    );
    const [first, second] = screen.getAllByRole("button", {
      name: /Upload đơn này$/,
    });
    await user.click(first as HTMLElement);
    await user.click(second as HTMLElement);
    // The second waits for the first.
    expect(mocks.uploadCheck).toHaveBeenCalledTimes(1);
    release();
    expect(await screen.findByText(/1 file cần xem lại/)).toBeTruthy();
    expect(mocks.uploadOrder).toHaveBeenCalledTimes(1);
    expect(mocks.uploadOrder).toHaveBeenCalledWith("4250432992", ["m1"]);
  });
  it("keeps the current scan active when pausing only future queue work", async () => {
    const data = await mocks.artworkOverview();
    mocks.artworkOverview.mockResolvedValue({
      ...data,
      syncing: true,
      counts: { ...data.counts, mediaReady: 1, mediaRead: 1 },
    });
    mocks.jobsOverview.mockResolvedValue([
      { category: "artwork_index", paused: true, running: 1 },
    ]);
    render(
      <AppProviders
        client={
          new QueryClient({ defaultOptions: { queries: { retry: false } } })
        }
      >
        <ArtworkPage />
      </AppProviders>,
    );
    expect(await screen.findByText("Dừng sau lượt này")).toBeTruthy();
    const progress = screen.getByRole("region", { name: "Phân tích XFeat" });
    expect(within(progress).getByText("Đang chạy")).toBeTruthy();
    expect(within(progress).queryByText("Tạm dừng")).toBeNull();
  });
  it("shows geometry-only review files and excludes them from Khớp hết", async () => {
    const list=await mocks.artworkOrders();
    mocks.artworkOrders.mockResolvedValue({...list,items:[{...list.items[0],words:["NIGHTOWL"],photos:[
      {...photo("safe",1,false),words:["NIGHTOWL"]},
      {...photo("review",2,false),needsReview:true,detailMatches:32},
    ]}]});
    render(<AppProviders client={new QueryClient({defaultOptions:{queries:{retry:false}}})}><ArtworkPage /></AppProviders>);
    expect(await screen.findByText("Hình khớp, cần kiểm tra chữ")).toBeTruthy();
    expect(screen.getAllByRole("button",{name:"Đúng ảnh đơn này"})).toHaveLength(2);
    await userEvent.click(screen.getByRole("button",{name:"Khớp hết (1)"}));
    await waitFor(()=>expect(mocks.artworkConfirmAll).toHaveBeenCalledWith({subBarcode:"SB-1",picks:[{mediaId:"safe",rank:1,similarity:0.84}]}));
  });

  it("keeps every geometry-only file manual when no lettering is verified", async () => {
    const list=await mocks.artworkOrders();
    mocks.artworkOrders.mockResolvedValue({...list,items:[{...list.items[0],words:["NIGHTOWL"],photos:[1,2,3].map((rank)=>({...photo(`review-${rank}`,rank,false),needsReview:true,detailMatches:30}))}]});
    render(<AppProviders client={new QueryClient({defaultOptions:{queries:{retry:false}}})}><ArtworkPage /></AppProviders>);
    expect(await screen.findAllByText("Hình khớp, cần kiểm tra chữ")).toHaveLength(3);
    expect(screen.queryByRole("button",{name:/Khớp hết/})).toBeNull();
    expect(mocks.artworkConfirmAll).not.toHaveBeenCalled();
    expect(mocks.artworkConfirm).not.toHaveBeenCalled();
    expect(screen.getAllByRole("button",{name:"Đúng ảnh đơn này"})).toHaveLength(3);
  });

});
