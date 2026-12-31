import { render, screen } from "@solidjs/testing-library";
import { HttpResponse } from "msw";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mockApi } from "../../../../shared/test/api";
import { signIn, signOut } from "../../../../shared/test/auth";
import { testSession } from "../../../../shared/test/fixtures";
import { testOverview } from "../../../test/dashboardFixtures";
import DashboardShell from "./DashboardShell";

vi.mock("./apexcharts", () => import("../../../test/apexchartsMock"));

const LOCKED = "Your dashboard is locked";

beforeEach(() => {
  mockApi("get", "/v2/public/chat/status", { available: false });
});

afterEach(async () => {
  await signOut();
});

function mockOwnProject() {
  mockApi("get", "/v2/read/projects/:id/imported-coverage", {
    include_in_reports: true,
    has_data: false,
    has_events: false,
    ranges: [],
  });
}

describe("a locked dashboard", () => {
  // A request for the project's data has no handler here, so it would fail the test.
  it("asks an admin to choose a plan and loads none of the data", async () => {
    const session = signIn(testSession({ dashboard_locked: true }));
    mockApi("get", "/v2/session/me", session);
    render(() => <DashboardShell projectId="42" />);
    expect(await screen.findByRole("heading", { name: LOCKED })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Choose a plan" })).toHaveAttribute("href", "/billing");
    expect(screen.queryByRole("tab")).toBeNull();
  });

  it("sends a member, who can't see billing, to an admin", async () => {
    const session = signIn(testSession({ dashboard_locked: true, is_admin: false }));
    mockApi("get", "/v2/session/me", session);
    render(() => <DashboardShell projectId="42" />);
    expect(await screen.findByText(/an admin of your account chooses a plan/)).toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Choose a plan" })).toBeNull();
  });

  it("opens by itself once the account has subscribed", async () => {
    signIn(testSession({ dashboard_locked: true }));
    mockOwnProject();
    mockApi("get", "/v2/read/projects/42/overview", testOverview());
    mockApi("get", "/v2/session/me", testSession());
    render(() => <DashboardShell projectId="42" />);
    expect(await screen.findByRole("tab", { name: "Overview" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: LOCKED })).toBeNull();
  });

  it("opens once Stripe reports a subscription the page arrived before", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const locked = signIn(testSession({ dashboard_locked: true }));
      mockOwnProject();
      mockApi("get", "/v2/read/projects/42/overview", testOverview());
      const first = mockApi("get", "/v2/session/me", locked);
      render(() => <DashboardShell projectId="42" />);
      expect(await screen.findByRole("heading", { name: LOCKED })).toBeInTheDocument();
      await vi.waitFor(() => expect(first).toHaveLength(1));
      await vi.advanceTimersByTimeAsync(3 * 60_000);
      const checksPerView = first.length;
      await vi.advanceTimersByTimeAsync(30_000);
      expect(first).toHaveLength(checksPerView);

      const visibility = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
      document.dispatchEvent(new Event("visibilitychange"));
      await vi.advanceTimersByTimeAsync(30_000);
      expect(first).toHaveLength(checksPerView);
      visibility.mockReturnValue("visible");
      document.dispatchEvent(new Event("visibilitychange"));
      await vi.waitFor(() => expect(first).toHaveLength(checksPerView + 1));

      mockApi("get", "/v2/session/me", testSession());
      await vi.advanceTimersByTimeAsync(5_000);
      expect(await screen.findByRole("tab", { name: "Overview" })).toBeInTheDocument();
    } finally {
      vi.restoreAllMocks();
      vi.useRealTimers();
    }
  });

  it("locks an open dashboard when the server refuses its data", async () => {
    const session = signIn();
    mockOwnProject();
    mockApi("get", "/v2/read/projects/42/overview", () =>
      HttpResponse.json({ error: "locked", code: "subscription_required" }, { status: 403 }),
    );
    mockApi("get", "/v2/session/me", { ...session, dashboard_locked: true });
    render(() => <DashboardShell projectId="42" />);
    expect(await screen.findByRole("heading", { name: LOCKED })).toBeInTheDocument();
  });

  it("leaves the public demo open", async () => {
    signIn(testSession({ dashboard_locked: true }));
    mockOwnProject();
    mockApi("get", "/v2/read/projects/1/overview", testOverview());
    render(() => <DashboardShell projectId="1" publicAccess />);
    expect(await screen.findByRole("tab", { name: "Overview" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: LOCKED })).toBeNull();
  });
});
