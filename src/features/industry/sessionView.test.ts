import { describe, expect, it } from "vitest";
import { describeSession } from "./sessionView";

describe("describeSession", () => {
  it("maps every session state to an honest Vietnamese label", () => {
    expect(describeSession(undefined).label).toBe("Đang kiểm tra…");
    expect(describeSession({ state: "notConfigured" }).label).toBe("Chưa cấu hình URL");
    expect(describeSession({ state: "loggedOut" })).toMatchObject({ status: "pending", label: "Chưa đăng nhập" });
    expect(describeSession({ state: "expired" }).status).toBe("error");
    expect(
      describeSession({
        state: "active",
        user: { id: "u1", email: "a@b.io", fullName: null, role: null, factory: null, permission: [] },
        expiresAt: null,
        canReadOrders: true,
        canUploadMedia: false,
      }),
    ).toMatchObject({ status: "ok", label: "Đã đăng nhập: a@b.io", detail: null });
    expect(
      describeSession({ state: "unverified", userId: "u1", expiresAt: null, errorCode: "INDUSTRY_NETWORK" }),
    ).toMatchObject({ status: "pending", detail: "INDUSTRY_NETWORK" });
  });
});
