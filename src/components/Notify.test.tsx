import { describe, expect, it } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import { AppProviders } from "../app/AppProviders";
import { Notify } from "./Notify";
import { QueryError } from "./QueryError";

describe("notifications", () => {
  it("shows a query error as a notification and deduplicates identical polling failures", async () => {
    const content = () => (
      <AppProviders>
        <QueryError
          error={{ code: "INDUSTRY_NETWORK", message: "Mất kết nối" }}
          title="Không lấy được đơn"
        />
      </AppProviders>
    );
    const view = render(content());
    expect(await screen.findByText("Không lấy được đơn")).toBeTruthy();
    expect(view.container.querySelector(".ant-alert")).toBeNull();
    view.rerender(content());
    await waitFor(() =>
      expect(screen.getAllByText("Không lấy được đơn")).toHaveLength(1),
    );
  });

  it("keeps feedback for separate user actions even when their result text is identical", async () => {
    const content = (eventKey: number) => (
      <AppProviders>
        <Notify type="success" title="Đã upload media" eventKey={eventKey} />
      </AppProviders>
    );
    const view = render(content(1));
    await screen.findByText("Đã upload media");
    view.rerender(content(2));
    await waitFor(() =>
      expect(screen.getAllByText("Đã upload media")).toHaveLength(2),
    );
  });
});
