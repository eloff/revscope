import { formatMoney } from "./subscriptionLabels";

/** The rate an affiliate earns once their commissions reach `earned_from` (thousandths). */
export type CommissionTier = { earned_from: number; rate_bps: number };

/** `AffiliateTerms` in `crates/revscope-api/src/affiliates.rs`. */
export type AffiliateTerms = {
  /** `null` means for as long as the referred customer buys. */
  commission_window_days: number | null;
  holdback_bps: number;
  holdback_days: number;
  /** Ascending by `earned_from`, starting at 0. */
  tiers: CommissionTier[];
};

/** The server's ref rule; refs match visitors' `?ref=` exactly, so they aren't normalized. */
// biome-ignore lint/complexity/noUselessEscapeInRegex: browsers compile `<input pattern>` with the `v` flag, which requires `-` in a class to be escaped.
export const AFFILIATE_REF_PATTERN = /^[A-Za-z0-9_\-]{3,40}$/;

export function validateAffiliateRef(ref: string): string | null {
  return AFFILIATE_REF_PATTERN.test(ref)
    ? null
    : "Your ref must be 3 to 40 letters, digits, - or _.";
}

/** A rate in basis points as a percent, e.g. 2050 → "20.5%". */
export function formatRateBps(bps: number): string {
  return `${(bps / 100).toLocaleString(undefined, { maximumFractionDigits: 2 })}%`;
}

/** Formats a program amount, in thousandths of the program's currency. */
export function formatAffiliateAmount(thousandths: number, currency: string | null): string {
  // Enabling a program needs its Stripe account, which sets the currency, so
  // the fallback only covers a program saved before that was required.
  return formatMoney(thousandths / 10, currency ?? "USD");
}

function days(count: number): string {
  return `${count} ${count === 1 ? "day" : "days"}`;
}

/** The program's commission rates and window, in a sentence or two. */
export function describeCommission(terms: AffiliateTerms, currency: string | null): string {
  const [first, ...steps] = [...terms.tiers].sort((a, b) => a.earned_from - b.earned_from);
  if (!first) {
    return "";
  }
  const window =
    terms.commission_window_days === null
      ? "for as long as they keep buying"
      : `for ${days(terms.commission_window_days)} after their first purchase`;
  const base = `Earn ${formatRateBps(first.rate_bps)} of what the customers you refer pay, ${window}.`;
  if (steps.length === 0) {
    return base;
  }
  const rises = steps.map(
    (tier) =>
      `${formatRateBps(tier.rate_bps)} once you've earned ${formatAffiliateAmount(tier.earned_from, currency)}`,
  );
  return `${base} Your rate rises to ${rises.join(", then to ")}.`;
}

/** How much of each commission waits before it can be paid out, and for how long. */
export function describeHoldback(terms: AffiliateTerms): string {
  if (terms.holdback_bps === 0 || terms.holdback_days === 0) {
    return "Commissions can be paid out as soon as they're earned.";
  }
  return `${formatRateBps(terms.holdback_bps)} of each commission is held back for ${days(terms.holdback_days)} to cover refunds and chargebacks.`;
}

/** The commission and holdback descriptions as one paragraph. */
export function describeAffiliateTerms(terms: AffiliateTerms, currency: string | null): string {
  return `${describeCommission(terms, currency)} ${describeHoldback(terms)}`;
}

/**
 * The available amount to show: what a payout would send, or the shortfall
 * when refunds took back more than is left, since a fraction of a cent can't
 * be paid out.
 */
export function shownAvailable(totals: { available: number; payable: number }): number {
  return totals.available < 0 ? totals.available : totals.payable;
}
