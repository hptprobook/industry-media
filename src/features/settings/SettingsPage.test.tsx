import { describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient } from "@tanstack/react-query";
import { AppProviders } from "../../app/AppProviders";
import { configFixture } from "../../test/fixtures";

const mocks = vi.hoisted(() => ({
  desktopGetSettings: vi.fn(async () => ({ runInBackground: false, launchAtLogin: false })),
  desktopUpdateSettings: vi.fn(),
  getConfig: vi.fn(),
  updateConfig: vi.fn(),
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
}));

vi.mock("../../services/backend", async (orig) => {
  const actual = await orig<typeof import("../../services/backend")>();
  return {
    ...actual,
    backend: {
      ...mocks,
      listAuditEvents: vi.fn(async () => []),
      healthCheck: vi.fn(),
    },
  };
});

import { SettingsPage, toUpdate } from "./SettingsPage";

describe("SettingsPage", () => {
  it("converts form values to a config update", () => {
    expect(
      toUpdate({
        industryBaseUrl: " https://a.example.com ",
        dryRun: true,
        videoConcurrency: 1,
        diskQuotaGb: 20,
        retentionDays: 30,
        logLevel: "info",
      }),
    ).toEqual({
      industryBaseUrl: "https://a.example.com",
      dryRun: true,
      videoConcurrency: 1,
      diskQuotaMb: 20480,
      retentionDays: 30,
      logLevel: "info",
    });
  });

  it("blocks non-HTTPS URL before calling backend, then saves a valid one", async () => {
    mocks.getConfig.mockResolvedValue(configFixture);
    mocks.updateConfig.mockImplementation(
      async (u: { industryBaseUrl?: string }) => ({
        ...configFixture,
        industryBaseUrl: u.industryBaseUrl ?? null,
      }),
    );
    const user = userEvent.setup({ delay: null });
    render(
      <AppProviders
        client={
          new QueryClient({ defaultOptions: { queries: { retry: false } } })
        }
      >
        <SettingsPage />
      </AppProviders>,
    );
    const input = await screen.findByPlaceholderText(
      "https://industry.example.com/api/v1",
    );
    await user.click(input);
    await user.paste("http://insecure.example.com");
    await user.click(screen.getByRole("button", { name: /Lưu cấu hình/ }));
    expect(
      await screen.findByText("Industry URL phải dùng HTTPS"),
    ).toBeTruthy();
    expect(mocks.updateConfig).not.toHaveBeenCalled();

    await user.clear(input);
    await user.paste("https://industry.example.com/api/v1");
    await user.click(screen.getByRole("button", { name: /Lưu cấu hình/ }));
    await waitFor(() => expect(mocks.updateConfig).toHaveBeenCalledTimes(1));
    expect(mocks.updateConfig.mock.calls[0]?.[0]).toMatchObject({
      industryBaseUrl: "https://industry.example.com/api/v1",
      dryRun: true,
    });
  });
});
