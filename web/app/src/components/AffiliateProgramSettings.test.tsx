import { setSelectedProjectId } from "@revscope/web-shared/projectSelection";
import { render, screen, within } from "@solidjs/testing-library";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { mockApi } from "../../../shared/test/api";
import { signIn, signOut } from "../../../shared/test/auth";
import { testProject, testSession } from "../../../shared/test/fixtures";
import { stubLocation } from "../../../shared/test/location";
import type { AffiliateProgramView, SettingsResponse } from "../lib/settingsApi";
import Settings from "./Settings";

const program: AffiliateProgramView = {
  enabled: false,
  landing_url: null,
  commission_window_days: 365,
  holdback_bps: 1000,
  holdback_days: 60,
  tiers: [{ earned_from: 0, rate_bps: 2000 }],
  stripe_secret_masked: null,
  stripe_account_id: null,
  currency: null,
  signup_url: "https://revscope.co/signup?affiliate=alpha_com",
};

function settings(affiliateProgram?: AffiliateProgramView): SettingsResponse {
  return {
    timezone: "UTC",
    payment_success_path: null,
    custom_domain: null,
    custom_domain_included: true,
    integrations: [],
    ...(affiliateProgram && { affiliate_program: affiliateProgram }),
  };
}

const affiliatesList = { currency: "USD", affiliates: [], commissions: [], payouts: [] };

beforeEach(() => {
  stubLocation("/settings");
  setSelectedProjectId("1");
  mockApi("get", "/v2/session/projects/:id/ga-imports", {
    oauth_available: false,
    oldest_allowed_date: null,
    latest_allowed_date: "2026-11-03",
    default_start_date: "2020-10-14",
    default_end_date: "2026-11-03",
    first_tracked_date: null,
    include_in_reports: true,
    imports: [],
  });
});

afterEach(async () => {
  setSelectedProjectId("");
  await signOut();
});

async function renderSettings(response: SettingsResponse) {
  signIn(testSession({ projects: { alpha_com: testProject("1", "UTC") } }));
  mockApi("get", "/v2/session/projects/1/settings", response);
  render(() => <Settings />);
  await screen.findByLabelText(/Payment success path/);
  return userEvent.setup();
}

async function openAffiliatesTab(user: ReturnType<typeof userEvent.setup>) {
  const tab = screen.getByRole("tab", { name: /Affiliates/ });
  await user.click(tab);
  const panel = document.getElementById(tab.getAttribute("aria-controls") ?? "");
  if (!panel) {
    throw new Error("the Affiliates tab has no panel");
  }
  return within(panel);
}

describe("Affiliate program settings", () => {
  it("hides the tab on servers without affiliate programs", async () => {
    await renderSettings(settings());
    expect(screen.getByRole("tab", { name: "Stripe" })).toBeInTheDocument();
    expect(screen.queryByRole("tab", { name: /Affiliates/ })).not.toBeInTheDocument();
  });

  it("marks the tab when the program is enabled", async () => {
    await renderSettings(settings({ ...program, enabled: true }));
    expect(screen.getByRole("tab", { name: /Affiliates/ })).toHaveTextContent("Enabled");
  });

  it("leaves the program out of a save that didn't change it", async () => {
    const user = await renderSettings(settings(program));
    const saves = mockApi("post", "/v2/session/projects/1/settings", settings(program));
    await user.type(screen.getByLabelText(/Payment success path/), "/thanks");
    await user.click(screen.getByRole("button", { name: "Save" }));
    await screen.findByText("Settings saved.");
    expect(saves[0]?.body).not.toHaveProperty("affiliate_program");
  });

  it("saves the program in thousandths and basis points, with a typed key", async () => {
    const user = await renderSettings(settings(program));
    mockApi("get", "/v2/session/projects/1/affiliates", affiliatesList);
    const panel = await openAffiliatesTab(user);
    expect(panel.getByLabelText("Affiliate signup link")).toHaveValue(program.signup_url);

    await user.click(panel.getByLabelText("Enabled"));
    await user.type(panel.getByLabelText("Landing page URL"), "https://alpha.example/");
    expect(panel.getByText("https://alpha.example/?ref=their-ref")).toBeInTheDocument();
    await user.clear(panel.getByLabelText("Rate 1 percent"));
    await user.type(panel.getByLabelText("Rate 1 percent"), "25");
    await user.click(panel.getByRole("button", { name: "Add rate" }));
    await user.type(panel.getByLabelText("Rate 2 starts at total earned"), "1000.5");
    await user.clear(panel.getByLabelText("Rate 2 percent"));
    await user.type(panel.getByLabelText("Rate 2 percent"), "30.25");
    await user.click(panel.getByLabelText("Lifetime"));
    await user.clear(panel.getByLabelText("Holdback"));
    await user.type(panel.getByLabelText("Holdback"), "5");
    await user.clear(panel.getByLabelText("Holdback days"));
    await user.type(panel.getByLabelText("Holdback days"), "30");
    await user.type(panel.getByLabelText("Stripe secret key for payouts"), " sk_live_pay ");

    const saves = mockApi("post", "/v2/session/projects/1/settings", settings(program));
    await user.click(screen.getByRole("button", { name: "Save" }));
    await screen.findByText("Settings saved.");
    expect(saves[0]?.body).toMatchObject({
      affiliate_program: {
        enabled: true,
        landing_url: "https://alpha.example/",
        commission_window_days: null,
        holdback_bps: 500,
        holdback_days: 30,
        tiers: [
          { earned_from: 0, rate_bps: 2500 },
          { earned_from: 1_000_500, rate_bps: 3025 },
        ],
        stripe_secret: "sk_live_pay",
      },
    });
  });

  it("keeps a stored key unless it's replaced or removed", async () => {
    const stored = {
      ...program,
      stripe_secret_masked: "sk_live_…9876",
      stripe_account_id: "acct_123",
      currency: "EUR",
    };
    const user = await renderSettings(settings(stored));
    mockApi("get", "/v2/session/projects/1/affiliates", affiliatesList);
    const panel = await openAffiliatesTab(user);
    expect(panel.getByText("sk_live_…9876")).toBeInTheDocument();
    expect(panel.getByText("acct_123")).toBeInTheDocument();

    await user.clear(panel.getByLabelText("Holdback days"));
    await user.type(panel.getByLabelText("Holdback days"), "45");
    const saves = mockApi("post", "/v2/session/projects/1/settings", settings(stored));
    await user.click(screen.getByRole("button", { name: "Save" }));
    await screen.findByText("Settings saved.");
    expect(saves[0]?.body).toMatchObject({ affiliate_program: { holdback_days: 45 } });
    expect(saves[0]?.body).not.toHaveProperty("affiliate_program.stripe_secret");

    await user.click(panel.getByRole("button", { name: "Remove" }));
    expect(panel.getByText("The key will be removed when you save.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Save" }));
    await screen.findByText("Settings saved.");
    expect(saves[1]?.body).toMatchObject({ affiliate_program: { stripe_secret: "" } });
  });

  it("says which field to fix instead of saving an invalid program", async () => {
    const user = await renderSettings(settings(program));
    mockApi("get", "/v2/session/projects/1/affiliates", affiliatesList);
    const panel = await openAffiliatesTab(user);
    await user.click(panel.getByRole("button", { name: "Add rate" }));
    const saves = mockApi("post", "/v2/session/projects/1/settings", settings(program));
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(
      screen.getByText("Each commission rate after the first needs a total earned above 0."),
    ).toBeInTheDocument();
    expect(saves).toHaveLength(0);
  });
});
