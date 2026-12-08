import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient } from "@tanstack/react-query";
import { AppProviders } from "../../app/AppProviders";

const mocks = vi.hoisted(() => ({
  jobsOverview: vi.fn(),
  jobsList: vi.fn(),
  jobsCancel: vi.fn(),
  jobsRetry: vi.fn(),
  jobsRetryFailed: vi.fn(),
  jobsSetPaused: vi.fn(),
}));

vi.mock("../../services/backend", async (orig) => {
  const actual = await orig<typeof import("../../services/backend")>();
  return { ...actual, backend: mocks };
});

import { JobsPage } from "./JobsPage";

const queue = (over: object) => ({
  category: "download",
  active: true,
  concurrency: 2,
  paused: false,
  pending: 0,
  running: 1,
  completed: 0,
  failed: 1,
  cancelled: 0,
  ...over,
});

const job = (over: object) => ({
  id: "job-1",
  category: "download",
  jobType: "telegram.media_download",
  label: "Xưởng ảnh · tin 7",
  priority: 10,
  state: "running",
  attempts: 1,
  maxAttempts: 5,
  timeoutSeconds: 600,
  progress: 40,
  scheduledAt: 0,
  lastError: null,
  createdAt: 0,
  updatedAt: 0,
  ...over,
});

const renderPage = () =>
  render(
    <AppProviders
      client={
        new QueryClient({ defaultOptions: { queries: { retry: false } } })
      }
    >
      <JobsPage />
    </AppProviders>,
  );

describe("JobsPage", () => {
  beforeEach(() => {
    Object.values(mocks).forEach((m) => m.mockReset().mockResolvedValue(null));
    mocks.jobsOverview.mockResolvedValue([
      queue({}),
      queue({ category: "upload", active: false }),
    ]);
    mocks.jobsList.mockResolvedValue({
      items: [
        job({}),
        job({
          id: "job-2",
          label: "Xưởng ảnh · tin 8",
          state: "failed",
          lastError: "JOB_TIMEOUT",
        }),
      ],
      total: 2,
    });
  });

  it("shows only queues with a worker, progress and Vietnamese errors", async () => {
    renderPage();
    expect(await screen.findByText("Xưởng ảnh · tin 7")).toBeTruthy();
    expect(screen.getByText("40%")).toBeTruthy();
    expect(screen.getByText("Quá thời gian cho phép")).toBeTruthy();
    expect(screen.queryByText("Upload")).toBeNull();
  });

  it("retries a failed job, retries all failed and pauses a queue", async () => {
    const user = userEvent.setup();
    renderPage();
    await screen.findByText("Xưởng ảnh · tin 8");

    await user.click(screen.getByRole("button", { name: /Thử lại$/ }));
    await waitFor(() => expect(mocks.jobsRetry).toHaveBeenCalledWith("job-2"));

    await user.click(screen.getByRole("button", { name: /Thử lại job lỗi/ }));
    await waitFor(() =>
      expect(mocks.jobsRetryFailed).toHaveBeenCalledWith(null),
    );

    await user.click(screen.getByRole("button", { name: /Tạm dừng$/ }));
    await waitFor(() =>
      expect(mocks.jobsSetPaused.mock.calls[0]?.[0]).toEqual({
        category: "download",
        paused: true,
      }),
    );
  });

  it("cancels only after confirmation", async () => {
    const user = userEvent.setup();
    renderPage();
    await screen.findByText("Xưởng ảnh · tin 7");

    const [first] = screen.getAllByRole("button", { name: /Hủy$/ });
    await user.click(first as HTMLElement);
    expect(mocks.jobsCancel).not.toHaveBeenCalled();
    await user.click(await screen.findByRole("button", { name: "Hủy job" }));
    await waitFor(() => expect(mocks.jobsCancel).toHaveBeenCalledWith("job-1"));
  });
});
