import type { AffiliateTerms } from "@revscope/web-shared/affiliateTerms";
import { getApiBaseUrl } from "@revscope/web-shared/apiBaseUrl";
import { publicApiPath, sessionApiPath } from "@revscope/web-shared/apiPaths";
import { authRequestInit, fetchJson } from "@revscope/web-shared/apiRequest";
import type { AuthSession } from "@revscope/web-shared/authState";
import type { AffiliateCommission, AffiliatePayout, AffiliateTotals } from "./programAffiliatesApi";

/** One program the signed-in account is an affiliate of. */
export type AffiliateMembership = AffiliateTotals & {
  project_id: string;
  project_name: string;
  ref: string;
  /** The program's landing page with the affiliate's ref, once the owner has set one. */
  link: string | null;
  joined_at: number;
  /** Whether the program still pays for new purchases. */
  program_enabled: boolean;
  currency: string | null;
  terms: AffiliateTerms;
  /** The rate their next purchase earns. */
  rate_bps: number;
  /** Whether onboarding with the program's Stripe account has started. */
  payout_account_created: boolean;
  payouts_enabled: boolean;
  /** The most recent, newest first. */
  commissions: AffiliateCommission[];
  /** The most recent, newest first. */
  payouts: AffiliatePayout[];
};

export type AffiliateAccount = {
  memberships: AffiliateMembership[];
};

/** What a program's signup shows about it. Only enabled programs are found. */
export type PublicAffiliateProgram = {
  project_name: string;
  currency: string | null;
  terms: AffiliateTerms;
};

export async function fetchAffiliateAccount(session: AuthSession): Promise<AffiliateAccount> {
  const url = new URL(sessionApiPath("affiliate"), getApiBaseUrl());
  return fetchJson<AffiliateAccount>(
    url,
    authRequestInit(session),
    "Unable to load your affiliate programs.",
  );
}

/** Joins the program named `program` (its project's name) as `ref`; admins only. */
export async function joinAffiliateProgram(
  session: AuthSession,
  program: string,
  ref: string,
): Promise<AffiliateAccount> {
  const url = new URL(sessionApiPath("affiliate/join"), getApiBaseUrl());
  return fetchJson<AffiliateAccount>(
    url,
    authRequestInit(session, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ program, ref }),
    }),
    "Unable to join the program.",
  );
}

/**
 * Answers the Stripe page where the affiliate enters what payouts need. The
 * country (ISO alpha-2) is only read the first time, when Stripe creates the account.
 */
export async function startPayoutSetup(
  session: AuthSession,
  projectId: string,
  country?: string,
): Promise<string> {
  const url = new URL(sessionApiPath("affiliate/payout-setup"), getApiBaseUrl());
  const { url: stripeUrl } = await fetchJson<{ url: string }>(
    url,
    authRequestInit(session, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(
        country ? { project_id: projectId, country } : { project_id: projectId },
      ),
    }),
    "Unable to set up payouts.",
  );
  return stripeUrl;
}

export async function fetchPublicAffiliateProgram(
  program: string,
): Promise<PublicAffiliateProgram> {
  const url = new URL(publicApiPath("affiliate-program"), getApiBaseUrl());
  url.searchParams.set("project", program);
  return fetchJson<PublicAffiliateProgram>(
    url,
    authRequestInit(),
    "Unable to load the affiliate program.",
  );
}
