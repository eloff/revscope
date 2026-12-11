import { describe, expect, it } from "vitest";
import { buildProgramForm, programChanged, programInput } from "./affiliateProgramForm";
import type { AffiliateProgramView } from "./settingsApi";

const view: AffiliateProgramView = {
  enabled: true,
  landing_url: "https://alpha.example/",
  commission_window_days: null,
  holdback_bps: 1050,
  holdback_days: 60,
  tiers: [
    { earned_from: 0, rate_bps: 2000 },
    { earned_from: 1_000_500, rate_bps: 3025 },
  ],
  stripe_secret_masked: "sk_live_…1234",
  stripe_account_id: "acct_1",
  currency: "USD",
  signup_url: "https://revscope.co/signup?affiliate=alpha_com",
};

describe("affiliate program form", () => {
  it("shows amounts in currency units and rates in percent", () => {
    const form = buildProgramForm(view);
    expect(form.tiers).toEqual([
      { from: "0", percent: "20" },
      { from: "1000.5", percent: "30.25" },
    ]);
    expect(form.lifetime).toBe(true);
    expect(form.window_days).toBe("365");
    expect(form.holdback_percent).toBe("10.5");
  });

  it("sends back what it was built from, keeping the stored key", () => {
    const form = buildProgramForm(view);
    expect(programInput(form)).toEqual({
      enabled: true,
      landing_url: "https://alpha.example/",
      commission_window_days: null,
      holdback_bps: 1050,
      holdback_days: 60,
      tiers: view.tiers,
    });
    expect(programChanged(form, buildProgramForm(view))).toBe(false);
  });

  it("sorts rates by where they start", () => {
    const form = buildProgramForm(view);
    form.tiers.push({ from: "500", percent: "25" });
    expect(programInput(form)).toMatchObject({
      tiers: [
        { earned_from: 0, rate_bps: 2000 },
        { earned_from: 500_000, rate_bps: 2500 },
        { earned_from: 1_000_500, rate_bps: 3025 },
      ],
    });
  });

  it("names the field to fix", () => {
    const form = buildProgramForm(view);
    form.lifetime = false;
    form.window_days = "1.5";
    expect(programInput(form)).toMatch(/commission window/);
    form.window_days = "30";
    form.holdback_percent = "101";
    expect(programInput(form)).toMatch(/holdback must be a percent/);
    form.holdback_percent = "10";
    form.tiers[1] = { from: "0", percent: "30" };
    expect(programInput(form)).toMatch(/total earned above 0/);
  });
});
