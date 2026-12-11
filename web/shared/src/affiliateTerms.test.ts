import { describe, expect, it } from "vitest";
import {
  type AffiliateTerms,
  describeAffiliateTerms,
  describeCommission,
  describeHoldback,
  formatAffiliateAmount,
  formatRateBps,
  shownAvailable,
  validateAffiliateRef,
} from "./affiliateTerms";

const TERMS: AffiliateTerms = {
  commission_window_days: 30,
  holdback_bps: 1000,
  holdback_days: 60,
  tiers: [{ earned_from: 0, rate_bps: 1250 }],
};

describe("describeCommission", () => {
  it("states one rate and its window", () => {
    expect(describeCommission(TERMS, "USD")).toBe(
      "Earn 12.5% of what the customers you refer pay, for 30 days after their first purchase.",
    );
  });

  it("pays for as long as a customer buys without a window", () => {
    expect(describeCommission({ ...TERMS, commission_window_days: null }, "USD")).toContain(
      "for as long as they keep buying.",
    );
  });

  it("lists each step up in order of what it takes to reach", () => {
    const tiers = [
      { earned_from: 5_000_000, rate_bps: 3000 },
      { earned_from: 0, rate_bps: 2000 },
      { earned_from: 1_000_000, rate_bps: 2500 },
    ];
    expect(describeCommission({ ...TERMS, tiers }, "EUR")).toMatch(
      /^Earn 20% .* Your rate rises to 25% once you've earned €1,000\.00, then to 30% once you've earned €5,000\.00\.$/,
    );
  });
});

describe("describeHoldback", () => {
  it("states the share held back and for how long", () => {
    expect(describeHoldback(TERMS)).toBe(
      "10% of each commission is held back for 60 days to cover refunds and chargebacks.",
    );
  });

  it("says nothing waits when nothing is held back", () => {
    expect(describeHoldback({ ...TERMS, holdback_bps: 0 })).toBe(
      "Commissions can be paid out as soon as they're earned.",
    );
  });
});

describe("describeAffiliateTerms", () => {
  it("joins the commission and the holdback", () => {
    expect(describeAffiliateTerms(TERMS, "USD")).toBe(
      "Earn 12.5% of what the customers you refer pay, for 30 days after their first purchase. 10% of each commission is held back for 60 days to cover refunds and chargebacks.",
    );
  });
});

describe("formatRateBps", () => {
  it.each([
    [2000, "20%"],
    [2050, "20.5%"],
    [1234, "12.34%"],
  ])("formats %i as %s", (bps, expected) => {
    expect(formatRateBps(bps)).toBe(expected);
  });
});

describe("formatAffiliateAmount", () => {
  it("formats thousandths in the program's currency", () => {
    expect(formatAffiliateAmount(1_234_560, "EUR")).toBe("€1,234.56");
  });

  it("falls back to dollars before the program has a currency", () => {
    expect(formatAffiliateAmount(1_000_000, null)).toBe("$1,000.00");
  });
});

describe("validateAffiliateRef", () => {
  it.each(["ada", "Ada-Writes_2", "a".repeat(40)])("accepts %s", (ref) => {
    expect(validateAffiliateRef(ref)).toBeNull();
  });

  it.each(["ad", "a".repeat(41), "ada writes", "adà"])("refuses %s", (ref) => {
    expect(validateAffiliateRef(ref)).not.toBeNull();
  });
});

describe("shownAvailable", () => {
  it("shows what a payout would send, or the shortfall", () => {
    expect(shownAvailable({ available: 2_997, payable: 2_990 })).toBe(2_990);
    expect(shownAvailable({ available: -4_000, payable: 0 })).toBe(-4_000);
  });
});
