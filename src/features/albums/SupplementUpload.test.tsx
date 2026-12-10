import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient } from "@tanstack/react-query";
import { AppProviders } from "../../app/AppProviders";
const mocks = vi.hoisted(() => ({ supplementCheck: vi.fn(), supplementUpload: vi.fn() }));
vi.mock("../../services/backend", async (orig) => {
  const actual = await orig<typeof import("../../services/backend")>();
  return { ...actual, backend: mocks };
});
import { SupplementUpload } from "./SupplementUpload";
const CODE = "4244230949";
describe("append missing album photos", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.supplementCheck.mockResolvedValue({ fingerprint: "checked-server-file", pwOrderId: CODE, status: "qc", existing: 2,
      files: [{ mediaId: "left", mimeType: "image/jpeg", size: 24, verdict: "upload", reasons: [] }], problem: null });
    mocks.supplementUpload.mockResolvedValue({ uploaded: ["left"], alreadyPresent: [], failed: [], crmSynced: true, syncProblem: null, cleanupFailed: 0 });
  });
  function setup(ids = ["left"]) {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } });
    const view = (mediaIds: string[]) => <AppProviders client={client}><SupplementUpload albumKey="album" mediaIds={mediaIds} disabled={false} /></AppProviders>;
    return { ...render(view(ids)), view };
  }
  async function find() {
    const user = userEvent.setup();
    await user.type(screen.getByRole("textbox", { name: "Mã đơn bổ sung album" }), CODE);
    await user.click(screen.getByRole("button", { name: "Tìm đơn để bổ sung" }));
    await screen.findByText("Đã có 2 media");
    return user;
  }
  it("finds an advanced order without uploading and sends only selected leftovers on an explicit click", async () => {
    setup();
    const user = await find();
    expect(mocks.supplementCheck).toHaveBeenCalledWith({ albumKey: "album", pwOrderId: CODE, mediaIds: ["left"] });
    expect(mocks.supplementUpload).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Upload bổ sung (1)" }));
    await waitFor(() => expect(mocks.supplementUpload).toHaveBeenCalledWith({ albumKey: "album", pwOrderId: CODE, mediaIds: ["left"], expectedFingerprint: "checked-server-file" }));
  });
  it("previews and uploads a selected video", async () => {
    mocks.supplementCheck.mockResolvedValue({ fingerprint: "checked-server-file", pwOrderId: CODE, status: "qc", existing: 2,
      files: [{ mediaId: "left", mimeType: "video/mp4", size: 24, verdict: "upload", reasons: [] }], problem: null });
    setup(); const user = await find();
    expect(screen.getByText("Video 1: Sẽ thêm file")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Upload bổ sung (1)" }));
    await waitFor(() => expect(mocks.supplementUpload).toHaveBeenCalledWith({ albumKey: "album", pwOrderId: CODE, mediaIds: ["left"], expectedFingerprint: "checked-server-file" }));
  });
  it("requires another lookup when the photo selection changes", async () => {
    const { rerender, view } = setup();
    await find();
    rerender(view(["another"]));
    expect(screen.getByRole("button", { name: "Upload bổ sung (1)" })).toHaveProperty("disabled", true);
    expect(mocks.supplementUpload).not.toHaveBeenCalled();
  });
  it("keeps the CRM sync failure visible and allows an explicit retry", async () => {
    mocks.supplementUpload.mockResolvedValue({ uploaded: ["left"], alreadyPresent: [], failed: [], crmSynced: false,
      syncProblem: "Chưa đồng bộ CRM; ảnh vẫn giữ trong album.", cleanupFailed: 0 });
    setup(); const user = await find();
    await user.click(screen.getByRole("button", { name: "Upload bổ sung (1)" }));
    await screen.findByText("Chưa đồng bộ CRM; ảnh vẫn giữ trong album.");
    await user.click(screen.getByRole("button", { name: "Upload bổ sung (1)" }));
    await waitFor(() => expect(mocks.supplementUpload).toHaveBeenCalledTimes(2));
  });
});
