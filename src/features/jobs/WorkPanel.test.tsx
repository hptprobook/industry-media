import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient } from "@tanstack/react-query";
import { AppProviders } from "../../app/AppProviders";

const mocks = vi.hoisted(() => ({
  jobsList: vi.fn(),
  jobsOverview: vi.fn(),
  jobsSetPaused: vi.fn(),
  jobsCancel: vi.fn(),
}));
vi.mock("../../services/backend", async (original) => ({
  ...(await original<typeof import("../../services/backend")>()),
  backend: mocks,
}));
import { WorkPanel } from "./WorkPanel";

const renderPanel = () =>
  render(
    <AppProviders
      client={
        new QueryClient({ defaultOptions: { queries: { retry: false } } })
      }
    >
      <WorkPanel />
    </AppProviders>,
  );

describe("WorkPanel", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.jobsList.mockImplementation(async ({ state }: { state: string }) => ({
      items: [
        {
          id: state,
          label: state === "running" ? "Đối chiếu ảnh" : "Tải video",
          category: "artwork_index",
          state,
          progress: state === "running" ? 40 : 0,
        },
      ],
      total: 1,
    }));
    mocks.jobsOverview.mockResolvedValue([
      { category: "artwork_index", paused: false },
    ]);
    mocks.jobsSetPaused.mockResolvedValue(null);
    mocks.jobsCancel.mockResolvedValue(null);
  });

  it("shows measured progress for running work and a waiting state without a fake percent", async () => {
    renderPanel();
    const running = await screen.findByRole("region", {
      name: "Đối chiếu ảnh",
    });
    expect(within(running).getByText("40%")).toBeTruthy();
    const waiting = await screen.findByRole("region", { name: "Tải video" });
    expect(within(waiting).getByText(/Chờ đến lượt/)).toBeTruthy();
    expect(within(waiting).queryByText(/%/)).toBeNull();
  });

  it("pauses the selected queue and requires confirmation to cancel work", async () => {
    const user = userEvent.setup();
    renderPanel();
    const running = await screen.findByRole("region", {
      name: "Đối chiếu ảnh",
    });
    await user.click(within(running).getByRole("button", { name: /Tạm dừng/ }));
    await waitFor(() =>
      expect(mocks.jobsSetPaused.mock.calls[0]?.[0]).toEqual({
        category: "artwork_index",
        paused: true,
      }),
    );
    await user.click(within(running).getByRole("button", { name: /Hủy/ }));
    expect(mocks.jobsCancel).not.toHaveBeenCalled();
    await user.click(await screen.findByRole("button", { name: "Hủy tác vụ" }));
    await waitFor(() =>
      expect(mocks.jobsCancel.mock.calls[0]?.[0]).toBe("running"),
    );
  });
});
