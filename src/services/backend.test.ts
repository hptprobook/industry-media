import { beforeEach, describe, expect, it, vi } from "vitest";

const core = vi.hoisted(() => ({ invoke: vi.fn(), isTauri: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => core);

import { BackendError, backend, toBackendError } from "./backend";

describe("backend service", () => {
  beforeEach(() => {
    core.invoke.mockReset();
    core.isTauri.mockReset();
  });

  it("refuses to call outside the desktop app", async () => {
    core.isTauri.mockReturnValue(false);
    await expect(backend.getConfig()).rejects.toMatchObject({ code: "NOT_IN_DESKTOP" });
    expect(core.invoke).not.toHaveBeenCalled();
  });

  it("passes typed args to invoke", async () => {
    core.isTauri.mockReturnValue(true);
    core.invoke.mockResolvedValue([]);
    await backend.listAuditEvents(10, 20);
    expect(core.invoke).toHaveBeenCalledWith("list_audit_events", { limit: 10, offset: 20 });
    await backend.updateConfig({ dryRun: true });
    expect(core.invoke).toHaveBeenLastCalledWith("update_config", { update: { dryRun: true } });
  });

  it("maps Rust error payload to BackendError", async () => {
    core.isTauri.mockReturnValue(true);
    core.invoke.mockRejectedValue({ code: "VALIDATION", message: "URL sai" });
    const err = await backend.updateConfig({}).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(BackendError);
    expect(err).toMatchObject({ code: "VALIDATION", message: "URL sai" });
  });

  it("maps unknown errors", () => {
    expect(toBackendError("boom")).toMatchObject({ code: "UNKNOWN", message: "boom" });
    expect(toBackendError(42).code).toBe("UNKNOWN");
  });
  it("sends image bytes through binary IPC with the encoded original filename", async () => {
    core.isTauri.mockReturnValue(true);
    core.invoke.mockResolvedValue({ mediaId: "local-one" });
    const bytes = new Uint8Array([1, 2, 3]);
    const file = { name: "Ảnh #1.png", arrayBuffer: async () => bytes.buffer } as File;
    await backend.libraryImport(file);
    expect(core.invoke).toHaveBeenCalledWith("library_import", bytes, {
      headers: { "x-file-name": encodeURIComponent(file.name) },
    });
  });

});
