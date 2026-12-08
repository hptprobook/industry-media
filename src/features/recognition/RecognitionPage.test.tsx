import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient } from "@tanstack/react-query";
import { AppProviders } from "../../app/AppProviders";

const mocks = vi.hoisted(() => ({
  recognitionOverview: vi.fn(),
  recognitionList: vi.fn(),
  recognitionEvidence: vi.fn(),
}));

vi.mock("../../services/backend", async (orig) => {
  const actual = await orig<typeof import("../../services/backend")>();
  return { ...actual, backend: mocks };
});

import { RecognitionPage } from "./RecognitionPage";

const code = (rawValue: string, kind: string) => ({
  rawValue,
  format: "CODE_128",
  kind,
  x: 1,
  y: 1,
  width: 10,
  height: 1,
});

describe("RecognitionPage", () => {
  beforeEach(() => {
    mocks.recognitionOverview.mockResolvedValue({
      waiting: 3,
      scanned: 1,
      withBarcode: 1,
      multiple: 1,
      failed: 0,
      averageMs: 120,
      maxMs: 120,
    });
    mocks.recognitionList.mockResolvedValue({
      total: 1,
      items: [
        {
          mediaId: "m1",
          chatTitle: "Xưởng ảnh",
          messageId: "7",
          messageDate: "2026-12-07T01:00:00Z",
          status: "completed",
          engineVersion: "rxing-test",
          barcodeCount: 2,
          elapsedMs: 120,
          incomplete: false,
          hasEvidence: true,
          errorCode: null,
          barcodes: [code("42000000000001", "sub_barcode"), code("PW-9", "order_code")],
        },
      ],
    });
    mocks.recognitionEvidence.mockResolvedValue("data:image/jpeg;base64,AA==");
  });

  it("shows codes, warns about several and opens the evidence on demand", async () => {
    render(
      <AppProviders client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
        <RecognitionPage />
      </AppProviders>,
    );
    expect(await screen.findByText("42000000000001")).toBeTruthy();
    expect(screen.getByText("PW-9")).toBeTruthy();
    expect(screen.getByText(/Nhiều mã khác nhau — cần kiểm tra/)).toBeTruthy();
    expect(mocks.recognitionEvidence).not.toHaveBeenCalled();

    await userEvent.click(screen.getByRole("button", { name: /Bằng chứng/ }));
    const image = await screen.findByAltText("Ảnh có khung đánh dấu barcode");
    expect(image.getAttribute("src")).toBe("data:image/jpeg;base64,AA==");
    expect(mocks.recognitionEvidence).toHaveBeenCalledWith("m1");
  });
});
