import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { QueryClient } from "@tanstack/react-query";
import { AppProviders } from "../../app/AppProviders";

const mocks = vi.hoisted(() => ({
  uploadOrder: vi.fn(),
  resendApproval: vi.fn(),
  libraryThumbnail: vi.fn(),
}));

vi.mock("../../services/backend", async (orig) => {
  const actual = await orig<typeof import("../../services/backend")>();
  return { ...actual, backend: mocks };
});

import { OrderCard } from "./OrderUploadReview";

describe("OrderUploadReview", () => {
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

});
