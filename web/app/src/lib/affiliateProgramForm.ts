import type { CommissionTier } from "@revscope/web-shared/affiliateTerms";
import type { AffiliateProgramInput, AffiliateProgramView } from "./settingsApi";

/** A commission tier as typed: the total earned in currency units and the percent. */
export type TierDraft = { from: string; percent: string };

/** The program's fields as the settings form edits them, beside the saved program. */
export type AffiliateProgramForm = {
  enabled: boolean;
  landing_url: string;
  tiers: TierDraft[];
  lifetime: boolean;
  window_days: string;
  holdback_percent: string;
  holdback_days: string;
  /** A typed key replaces the stored one, `remove` clears it, and otherwise it's kept. */
  stripe_secret: { value: string; editing: boolean; remove: boolean };
  saved: AffiliateProgramView;
};

/** 365 days, which the server also defaults to, fills the window when Lifetime is unticked. */
const DEFAULT_WINDOW_DAYS = "365";

function trimNumber(value: number): string {
  return String(Number(value.toFixed(3)));
}

export function buildProgramForm(view: AffiliateProgramView): AffiliateProgramForm {
  const tiers = view.tiers.length > 0 ? view.tiers : [{ earned_from: 0, rate_bps: 0 }];
  return {
    enabled: view.enabled,
    landing_url: view.landing_url ?? "",
    tiers: tiers.map((tier) => ({
      from: trimNumber(tier.earned_from / 1000),
      percent: trimNumber(tier.rate_bps / 100),
    })),
    lifetime: view.commission_window_days === null,
    window_days: String(view.commission_window_days ?? DEFAULT_WINDOW_DAYS),
    holdback_percent: trimNumber(view.holdback_bps / 100),
    holdback_days: String(view.holdback_days),
    stripe_secret: { value: "", editing: false, remove: false },
    saved: view,
  };
}

function parseNumber(text: string): number | null {
  const trimmed = text.trim();
  if (trimmed === "") {
    return null;
  }
  const value = Number(trimmed);
  return Number.isFinite(value) && value >= 0 ? value : null;
}

function parseWholeNumber(text: string): number | null {
  const value = parseNumber(text);
  return value !== null && Number.isInteger(value) ? value : null;
}

function parsePercent(text: string): number | null {
  const value = parseNumber(text);
  return value !== null && value <= 100 ? Math.round(value * 100) : null;
}

/**
 * The program to send, or a message saying which field to fix. Tiers are sorted
 * by where they start, and the first always starts at 0.
 */
export function programInput(form: AffiliateProgramForm): AffiliateProgramInput | string {
  const tiers: CommissionTier[] = [];
  for (const [index, draft] of form.tiers.entries()) {
    const from = index === 0 ? 0 : parseNumber(draft.from);
    if (from === null || (index > 0 && from === 0)) {
      return "Each commission rate after the first needs a total earned above 0.";
    }
    const rate = parsePercent(draft.percent);
    if (rate === null) {
      return "Commission rates must be percents from 0 to 100.";
    }
    tiers.push({ earned_from: Math.round(from * 1000), rate_bps: rate });
  }
  tiers.sort((left, right) => left.earned_from - right.earned_from);
  if (
    tiers.some((tier, index) => index > 0 && tier.earned_from === tiers[index - 1]?.earned_from)
  ) {
    return "Two commission rates start at the same total earned.";
  }
  const windowDays = form.lifetime ? null : parseWholeNumber(form.window_days);
  if (!form.lifetime && (windowDays === null || windowDays === 0)) {
    return "The commission window must be a whole number of days, or Lifetime.";
  }
  const holdback = parsePercent(form.holdback_percent);
  if (holdback === null) {
    return "The holdback must be a percent from 0 to 100.";
  }
  const holdbackDays = parseWholeNumber(form.holdback_days);
  if (holdbackDays === null) {
    return "The holdback days must be a whole number.";
  }
  const landing = form.landing_url.trim();
  const secret = form.stripe_secret.remove ? "" : form.stripe_secret.value.trim();
  return {
    enabled: form.enabled,
    landing_url: landing === "" ? null : landing,
    commission_window_days: windowDays,
    holdback_bps: holdback,
    holdback_days: holdbackDays,
    tiers,
    ...((form.stripe_secret.remove || secret !== "") && { stripe_secret: secret }),
  };
}

/** Whether saving would change the program, counting an invalid form as a change to report. */
export function programChanged(form: AffiliateProgramForm, loaded: AffiliateProgramForm): boolean {
  const next = programInput(form);
  return typeof next === "string" || JSON.stringify(next) !== JSON.stringify(programInput(loaded));
}
