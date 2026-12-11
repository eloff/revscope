/// <reference types="solid-js" />
import { formatAffiliateAmount, formatRateBps } from "@revscope/web-shared/affiliateTerms";
import { formatDate } from "@revscope/web-shared/subscriptionLabels";
import { For, Show } from "solid-js";
import type { AffiliateCommission, AffiliatePayout } from "../lib/programAffiliatesApi";
import {
  affiliatesTable,
  failedText,
  listHeading,
  numberCell,
  secondaryText,
  tableScroll,
} from "./ProgramAffiliates.css";

const PAYMENT_TYPES: Record<string, string> = {
  single: "One-time",
  subscription: "Subscription",
  refund: "Refund",
  chargeback: "Chargeback",
};

const PAYOUT_STATUSES: Record<string, string> = {
  pending: "Sending",
  paid: "Paid",
  failed: "Failed",
};

type AffiliateActivityProps = {
  commissions: AffiliateCommission[];
  payouts: AffiliatePayout[];
  currency: string | null;
  /** The owner's view, which lists every affiliate's, adds a Ref column. */
  refOf?: (affiliateId: number) => string;
};

/** Recent commissions and payouts, newest first as the API sends them. */
export default function AffiliateActivity(props: AffiliateActivityProps) {
  const money = (amount: number) => formatAffiliateAmount(amount, props.currency);
  // Only the program's owner is sent RevScope's fee, and only on paid payouts.
  const showFees = () => props.payouts.some((payout) => payout.fee !== undefined);
  const now = Date.now() / 1000;
  const heldText = (commission: AffiliateCommission) =>
    commission.held === 0
      ? "—"
      : `${money(commission.held)} ${commission.releases_at > now ? "until" : "released"} ${formatDate(commission.releases_at)}`;

  return (
    <>
      <h3 class={listHeading}>Recent purchases</h3>
      <Show
        when={props.commissions.length > 0}
        fallback={<p class={secondaryText}>No referred purchases yet.</p>}
      >
        <div class={tableScroll}>
          <table class={affiliatesTable} aria-label="Recent purchases">
            <thead>
              <tr>
                <th scope="col">Date</th>
                <Show when={props.refOf}>
                  <th scope="col">Ref</th>
                </Show>
                <th scope="col">Type</th>
                <th scope="col" class={numberCell}>
                  Sale
                </th>
                <th scope="col" class={numberCell}>
                  Rate
                </th>
                <th scope="col" class={numberCell}>
                  Commission
                </th>
                <th scope="col">Held back</th>
              </tr>
            </thead>
            <tbody>
              <For each={props.commissions}>
                {(commission) => (
                  <tr>
                    <td>{formatDate(commission.paid_at)}</td>
                    <Show when={props.refOf}>
                      {(refOf) => <td>{refOf()(commission.affiliate_id)}</td>}
                    </Show>
                    <td>{PAYMENT_TYPES[commission.payment_type] ?? commission.payment_type}</td>
                    <td class={numberCell}>{money(commission.sale_amount)}</td>
                    <td class={numberCell}>{formatRateBps(commission.rate_bps)}</td>
                    <td class={numberCell}>{money(commission.commission)}</td>
                    <td>{heldText(commission)}</td>
                  </tr>
                )}
              </For>
            </tbody>
          </table>
        </div>
      </Show>

      <h3 class={listHeading}>Recent payouts</h3>
      <Show when={props.payouts.length > 0} fallback={<p class={secondaryText}>No payouts yet.</p>}>
        <div class={tableScroll}>
          <table class={affiliatesTable} aria-label="Recent payouts">
            <thead>
              <tr>
                <th scope="col">Date</th>
                <Show when={props.refOf}>
                  <th scope="col">Ref</th>
                </Show>
                <th scope="col" class={numberCell}>
                  Amount
                </th>
                <Show when={showFees()}>
                  <th scope="col" class={numberCell}>
                    RevScope fee
                  </th>
                </Show>
                <th scope="col">Status</th>
                <th scope="col">Stripe transfer</th>
              </tr>
            </thead>
            <tbody>
              <For each={props.payouts}>
                {(payout) => (
                  <tr>
                    <td>{formatDate(payout.created_at)}</td>
                    <Show when={props.refOf}>
                      {(refOf) => <td>{refOf()(payout.affiliate_id)}</td>}
                    </Show>
                    <td class={numberCell}>
                      {formatAffiliateAmount(payout.amount, payout.currency)}
                    </td>
                    <Show when={showFees()}>
                      <td class={numberCell}>
                        {payout.fee === undefined
                          ? "—"
                          : formatAffiliateAmount(payout.fee, payout.currency)}
                      </td>
                    </Show>
                    <td>
                      {PAYOUT_STATUSES[payout.status] ?? payout.status}
                      <Show when={payout.error}>
                        <span class={`${secondaryText} ${failedText}`}>{payout.error}</span>
                      </Show>
                    </td>
                    <td>{payout.stripe_transfer_id ?? "—"}</td>
                  </tr>
                )}
              </For>
            </tbody>
          </table>
        </div>
      </Show>
    </>
  );
}
