import { getApiBaseUrl } from "@revscope/web-shared/apiBaseUrl";
import { projectApiPath } from "@revscope/web-shared/apiPaths";
import { authRequestInit, fetchJson } from "@revscope/web-shared/apiRequest";
import type { AuthSession } from "@revscope/web-shared/authState";

/** Amounts are thousandths of the program's currency and rates are basis points. */
export type AffiliateTotals = {
  purchases: number;
  customers: number;
  revenue: number;
  earned: number;
  held: number;
  paid: number;
  /** Negative when refunds reversed commission already paid. */
  available: number;
  /** What a payout would send now: `available` in whole cents, never below 0. */
  payable: number;
};

export type ProgramAffiliate = AffiliateTotals & {
  id: number;
  ref: string;
  name: string;
  email: string;
  joined_at: number;
  /** Whether Stripe has confirmed it takes transfers to the affiliate. */
  payouts_enabled: boolean;
  /** The rate their next purchase earns. */
  rate_bps: number;
  /** A payout still waiting on Stripe, which paying them again finishes. */
  pending_payout: boolean;
};

export type AffiliateCommission = {
  affiliate_id: number;
  /** `single`, `subscription`, `refund` or `chargeback`. */
  payment_type: string;
  paid_at: number;
  /** Negative for refunds and chargebacks. */
  sale_amount: number;
  rate_bps: number;
  commission: number;
  held: number;
  releases_at: number;
};

export type PayoutStatus = "pending" | "paid" | "failed";

export type AffiliatePayout = {
  id: number;
  affiliate_id: number;
  amount: number;
  currency: string;
  /** A newer server may send a status this client doesn't know. */
  status: PayoutStatus | (string & {});
  stripe_transfer_id: string | null;
  /** Stripe's reason, when it refused the transfer. */
  error: string | null;
  created_at: number;
  /** RevScope's fee, paid by the program's owner on top; sent only to them. */
  fee?: number;
};

export type ProgramAffiliatesResponse = {
  currency: string | null;
  affiliates: ProgramAffiliate[];
  /** The most recent, newest first. */
  commissions: AffiliateCommission[];
  /** The most recent, newest first. */
  payouts: AffiliatePayout[];
  /** RevScope's fee on each payout, in basis points. */
  payout_fee_bps: number;
};

export async function fetchProgramAffiliates(
  session: AuthSession,
  projectId: string,
): Promise<ProgramAffiliatesResponse> {
  const url = new URL(projectApiPath("session", projectId, "affiliates"), getApiBaseUrl());
  return fetchJson<ProgramAffiliatesResponse>(
    url,
    authRequestInit(session),
    "Unable to load affiliates.",
  );
}

/** Pays the affiliate what's available, or resends a payout still pending. */
export async function payOutAffiliate(
  session: AuthSession,
  projectId: string,
  affiliateId: number,
): Promise<AffiliatePayout> {
  const url = new URL(projectApiPath("session", projectId, "affiliates/payouts"), getApiBaseUrl());
  return fetchJson<AffiliatePayout>(
    url,
    authRequestInit(session, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ affiliate_id: affiliateId }),
    }),
    "Unable to pay out.",
  );
}
