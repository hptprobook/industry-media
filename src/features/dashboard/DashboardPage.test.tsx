import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient } from "@tanstack/react-query";
import { AppProviders } from "../../app/AppProviders";
import {
  auditFixture,
  configFixture,
  healthFixture,
  pathsFixture,
  systemFixture,
} from "../../test/fixtures";

vi.mock("../../services/backend", async (orig) => {
  const actual = await orig<typeof import("../../services/backend")>();
  return {
    ...actual,
    backend: {
      artworkOverview: vi.fn(async () => ({
        syncing: false,
        counts: { orders: 12, mediaTotal: 115, confirmed: 9 },
      })),
      jobsList: vi.fn(async () => ({ items: [], total: 0 })),
      jobsSetPaused: vi.fn(),
      jobsCancel: vi.fn(),
      healthCheck: vi.fn(async () => healthFixture),
      getSystemInfo: vi.fn(async () => systemFixture),
      getAppPaths: vi.fn(async () => pathsFixture),
      getConfig: vi.fn(async () => configFixture),
      listAuditEvents: vi.fn(async () => auditFixture),
      updateConfig: vi.fn(),
      checkSecureStorage: vi.fn(),
      jobsOverview: vi.fn(async () => [
        {
          category: "download",
          active: true,
          concurrency: 2,
          paused: true,
          pending: 4,
          running: 1,
          completed: 9,
          failed: 2,
          cancelled: 0,
        },
      ]),
      industryGetSession: vi.fn(async () => ({ state: "notConfigured" })),
      telegramGetStatus: vi.fn(async () => ({
        state: "notConfigured",
        apiId: null,
        phoneMasked: null,
        passwordHint: null,
        user: null,
        hasStoredSession: false,
        errorCode: null,
      })),
    },
  };
});

import { DashboardPage } from "./DashboardPage";

const renderPage = () =>
  render(
    <AppProviders
      client={
        new QueryClient({ defaultOptions: { queries: { retry: false } } })
      }
    >
      <DashboardPage />
    </AppProviders>,
  );

describe("DashboardPage", () => {
  it("shows health, honest connection status and resources in Vietnamese", async () => {
    renderPage();
    expect(await screen.findByText("Đơn chờ Media")).toBeTruthy();
    expect(await screen.findByText("12")).toBeTruthy();
    expect(screen.getByText("Chưa nhập API ID / API hash")).toBeTruthy();
    expect(screen.getByText("Chưa cấu hình URL")).toBeTruthy();
    expect(await screen.findByText("8.0 GB / 16.0 GB")).toBeTruthy();
    expect(await screen.findByText("Khởi động ứng dụng")).toBeTruthy();
    expect(screen.queryByText("/data/db/app.sqlite")).toBeNull();
    await userEvent.click(screen.getByText("Thông tin hệ thống"));
    expect(await screen.findByText("SQLite WAL")).toBeTruthy();
    expect(await screen.findByText("/data/db/app.sqlite")).toBeTruthy();
  });
});
