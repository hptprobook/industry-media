import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient } from "@tanstack/react-query";
import { AppProviders } from "../../app/AppProviders";

const mocks = vi.hoisted(() => ({
  uploadDryRun: vi.fn(),
  uploadOrder: vi.fn(),
  resendApproval: vi.fn(),
  libraryThumbnail: vi.fn(),
}));

vi.mock("../../services/backend", async (orig) => {
  const actual = await orig<typeof import("../../services/backend")>();
  return { ...actual, backend: mocks };
});

import { OrderCard, UploadPage } from "./UploadPage";

const file = (mediaId: string, verdict: string, reasons: string[] = [], mimeType = "image/jpeg") => ({
  mediaId,
  mimeType,
  size: 10,
  verdict,
  reasons,
});

describe("UploadPage", () => {
  it("checks on request and uploads one order after a confirmation", async () => {
    mocks.libraryThumbnail.mockResolvedValue(null);
    mocks.uploadDryRun.mockResolvedValue({
      orders: [
        {
          key: "SB-1",
          pwOrderId: "4250432992",
          status: "finish",
          existing: 2,
          problem: null,
          qcError: true,
          toRemove: 2,
          files: [
            file("a", "upload"),
            file("b", "review", ["Có thể đã upload"], "video/mp4"),
          ],
        },
        {
          key: "SB-2",
          pwOrderId: "4259999999",
          status: "printed",
          existing: 0,
          problem: "Đơn chưa hoàn thiện",
          qcError: false,
          toRemove: 0,
          files: [file("c", "blocked", ["Đơn chưa hoàn thiện"])],
        },
      ],
    });
    mocks.uploadOrder.mockResolvedValue({
      uploaded: ["a", "b"],
      failed: [],
      reopened: true,
      removed: ["old-1", "old-2"],
      approval: {
        state: "confirmed",
        reason: null,
        like: { liked: 1, notes: ["Chưa like một nhóm ảnh"] },
      },
    });
    const user = userEvent.setup();
    render(
      <AppProviders client={new QueryClient()}>
        <UploadPage />
      </AppProviders>,
    );
    expect(mocks.uploadDryRun).not.toHaveBeenCalled();

    await user.click(
      screen.getByRole("button", { name: "Kiểm tra và dọn file đã upload" }),
    );
    expect(await screen.findByText("Đơn sẵn sàng")).toBeTruthy();
    expect(screen.getByText("File chờ upload")).toBeTruthy();
    expect(screen.getByText("Đã có 2 media trên Industry")).toBeTruthy();
    expect(screen.getByText("QC Lỗi → Hoàn Thiện")).toBeTruthy();
    expect(screen.getByText("Sẽ xoá 2 media cũ")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Chi tiết file" }));
    expect(await screen.findByText("Có thể đã upload")).toBeTruthy();
    expect(await screen.findByText("Đơn chưa hoàn thiện")).toBeTruthy();
    // The order that cannot receive media has no button.
    expect(
      screen.getAllByRole("button", { name: /Upload đơn này/ }),
    ).toHaveLength(1);
    mocks.uploadDryRun.mockResolvedValue({ orders: [] });

    await user.click(
      screen.getByRole("button", { name: "Upload đơn này (2)" }),
    );
    expect(mocks.uploadOrder).not.toHaveBeenCalled();
    await user.click(await screen.findByRole("button", { name: "Upload" }));
    expect(await screen.findByText("Industry đã nhận 2 file.")).toBeTruthy();
    // Everything else the upload did is in the same notice.
    expect(
      screen.getByText(
        "Đã chuyển QC Lỗi → Hoàn Thiện. Đã xoá 2 media cũ. Đơn đã sang Pending Approval trên CRM. Đã 👍 1 bài trên Telegram. Chưa like một nhóm ảnh",
      ),
    ).toBeTruthy();
    expect(mocks.uploadOrder).toHaveBeenCalledWith("4250432992", ["a", "b"]);
    expect(mocks.uploadDryRun).toHaveBeenCalledTimes(2);
    expect(
      await screen.findByText("Không còn file được gán đơn đang chờ upload."),
    ).toBeTruthy();
    expect(screen.queryByText("Đơn 4250432992")).toBeNull();
  });

  it("disables approval retry when the server reports a missing image/video pair", () => {
    const approve = vi.fn();
    render(<AppProviders client={new QueryClient()}>
      <OrderCard order={{
        key: "PW-HELD", pwOrderId: "PW-HELD", status: "media", existing: 1,
        problem: "Thiếu video: mỗi đơn cần ít nhất 1 ảnh và 1 video", qcError: false,
        toRemove: 0, files: [],
      }} busy={false} onUpload={vi.fn()} onApprove={approve} />
    </AppProviders>);
    expect(screen.getByRole("button", { name: "Gửi lại Pending Approval" }).hasAttribute("disabled")).toBe(true);
    expect(approve).not.toHaveBeenCalled();
  });

  it("keeps approval retry available after local media has been removed", async () => {
    mocks.uploadDryRun.mockResolvedValue({
      orders: [
        {
          key: "PW-RETRY",
          pwOrderId: "PW-RETRY",
          status: "media",
          existing: 3,
          problem: null,
          qcError: false,
          toRemove: 0,
          files: [],
        },
      ],
    });
    const user = userEvent.setup();
    render(
      <AppProviders client={new QueryClient()}>
        <UploadPage />
      </AppProviders>,
    );
    await user.click(
      screen.getByRole("button", { name: "Kiểm tra và dọn file đã upload" }),
    );
    expect(await screen.findByText(/Chờ Pending Approval/)).toBeTruthy();
    expect(
      screen.getByRole("button", { name: "Gửi lại Pending Approval" }),
    ).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Upload đơn này/ })).toBeNull();
  });
});
