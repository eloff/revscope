/// <reference types="solid-js" />
import {
  formatAffiliateAmount,
  formatRateBps,
  shownAvailable,
} from "@revscope/web-shared/affiliateTerms";
import type { AuthSession } from "@revscope/web-shared/authState";
import { formatDate } from "@revscope/web-shared/subscriptionLabels";
import { createResource, createSignal, For, Show } from "solid-js";
import {
  type AffiliatePayout,
  fetchProgramAffiliates,
  type ProgramAffiliate,
  payOutAffiliate,
} from "../lib/programAffiliatesApi";
import AffiliateActivity from "./AffiliateActivity";
import { secondaryButton } from "./buttons.css";
import {
  affiliatesTable,
  listHeading,
  numberCell,
  secondaryText,
  tableScroll,
} from "./ProgramAffiliates.css";
import { message, statusError, statusMessage, statusSuccess } from "./Settings.css";

type ProgramAffiliatesProps = {
  session: AuthSession;
  projectId: string;
  /** Only admins can pay affiliates. */
  canPayOut: boolean;
};

type PayoutResult = { ok: boolean; text: string };

function describePayout(affiliate: ProgramAffiliate, payout: AffiliatePayout): PayoutResult {
  const amount = formatAffiliateAmount(payout.amount, payout.currency);
  if (payout.status === "paid") {
    const fee = payout.fee
      ? ` You owe RevScope its fee of ${formatAffiliateAmount(payout.fee, payout.currency)} on top.`
      : "";
    return { ok: true, text: `Paid ${amount} to ${affiliate.ref}.${fee}` };
  }
  if (payout.status === "failed") {
    return {
      ok: false,
      text: `Stripe refused the ${amount} payout to ${affiliate.ref}: ${payout.error ?? "no reason given"}.`,
    };
  }
  return {
    ok: true,
    text: `Sent ${amount} to ${affiliate.ref}. Stripe hasn't confirmed it yet; Finish payout checks it and resends it if it never went out.`,
  };
}

/** A program's affiliates, their recent commissions and payouts, and paying them out. */
export default function ProgramAffiliates(props: ProgramAffiliatesProps) {
  const [data, { refetch }] = createResource(
    () => props.projectId,
    (projectId) => fetchProgramAffiliates(props.session, projectId),
  );
  const [paying, setPaying] = createSignal<number | null>(null);
  const [result, setResult] = createSignal<PayoutResult | null>(null);

  const payOut = async (affiliate: ProgramAffiliate) => {
    setPaying(affiliate.id);
    setResult(null);
    try {
      const payout = await payOutAffiliate(props.session, props.projectId, affiliate.id);
      setResult(describePayout(affiliate, payout));
      void refetch();
    } catch (caught) {
      setResult({
        ok: false,
        text: caught instanceof Error ? caught.message : "Unable to pay out.",
      });
    } finally {
      setPaying(null);
    }
  };

  return (
    <>
      <h3 class={listHeading}>Affiliates</h3>
      <Show
        when={!data.error}
        fallback={<p class={`${statusMessage} ${statusError}`}>{data.error?.message}</p>}
      >
        <Show when={data.latest} fallback={<p class={message}>Loading affiliates…</p>}>
          {(loaded) => {
            const money = (amount: number) => formatAffiliateAmount(amount, loaded().currency);
            return (
              <>
                <Show when={loaded().payout_fee_bps > 0}>
                  <p class={secondaryText}>
                    Each payout adds RevScope's {formatRateBps(loaded().payout_fee_bps)} fee, which
                    you owe on top of it. Affiliates get the full amount.
                  </p>
                </Show>
                <Show
                  when={loaded().affiliates.length > 0}
                  fallback={
                    <p class={message}>No affiliates yet. Share the signup link to find some.</p>
                  }
                >
                  <div class={tableScroll}>
                    <table class={affiliatesTable}>
                      <thead>
                        <tr>
                          <th scope="col">Ref</th>
                          <th scope="col">Affiliate</th>
                          <th scope="col">Joined</th>
                          <th scope="col" class={numberCell}>
                            Purchases
                          </th>
                          <th scope="col" class={numberCell}>
                            Customers
                          </th>
                          <th scope="col" class={numberCell}>
                            Revenue
                          </th>
                          <th scope="col" class={numberCell}>
                            Earned
                          </th>
                          <th scope="col" class={numberCell}>
                            Held
                          </th>
                          <th scope="col" class={numberCell}>
                            Paid
                          </th>
                          <th scope="col" class={numberCell}>
                            Available
                          </th>
                          <th scope="col" class={numberCell}>
                            Rate
                          </th>
                          <th scope="col">Payouts</th>
                          <Show when={props.canPayOut}>
                            <th scope="col">
                              <span class={secondaryText}>Action</span>
                            </th>
                          </Show>
                        </tr>
                      </thead>
                      <tbody>
                        <For each={loaded().affiliates}>
                          {(affiliate) => (
                            <tr>
                              <td>{affiliate.ref}</td>
                              <td>
                                {affiliate.name}
                                <span class={secondaryText}>{affiliate.email}</span>
                              </td>
                              <td>{formatDate(affiliate.joined_at)}</td>
                              <td class={numberCell}>{affiliate.purchases.toLocaleString()}</td>
                              <td class={numberCell}>{affiliate.customers.toLocaleString()}</td>
                              <td class={numberCell}>{money(affiliate.revenue)}</td>
                              <td class={numberCell}>{money(affiliate.earned)}</td>
                              <td class={numberCell}>{money(affiliate.held)}</td>
                              <td class={numberCell}>{money(affiliate.paid)}</td>
                              <td class={numberCell}>{money(shownAvailable(affiliate))}</td>
                              <td class={numberCell}>{formatRateBps(affiliate.rate_bps)}</td>
                              <td>{affiliate.payouts_enabled ? "Set up" : "Not set up"}</td>
                              <Show when={props.canPayOut}>
                                <td>
                                  <button
                                    type="button"
                                    class={secondaryButton}
                                    aria-label={`Pay out ${affiliate.ref}`}
                                    disabled={
                                      paying() !== null ||
                                      // A pending payout counts as paid, so it leaves nothing
                                      // payable, yet it still needs this button to finish.
                                      (!affiliate.pending_payout &&
                                        (affiliate.payable <= 0 || !affiliate.payouts_enabled))
                                    }
                                    onClick={() => void payOut(affiliate)}
                                  >
                                    {paying() === affiliate.id
                                      ? "Paying…"
                                      : affiliate.pending_payout
                                        ? "Finish payout"
                                        : "Pay out"}
                                  </button>
                                </td>
                              </Show>
                            </tr>
                          )}
                        </For>
                      </tbody>
                    </table>
                  </div>
                </Show>
                <Show when={result()}>
                  {(shown) => (
                    <p
                      class={`${statusMessage} ${shown().ok ? statusSuccess : statusError}`}
                      role="status"
                    >
                      {shown().text}
                    </p>
                  )}
                </Show>
                <AffiliateActivity
                  commissions={loaded().commissions}
                  payouts={loaded().payouts}
                  currency={loaded().currency}
                  refOf={(id) =>
                    loaded().affiliates.find((affiliate) => affiliate.id === id)?.ref ?? "—"
                  }
                />
              </>
            );
          }}
        </Show>
      </Show>
    </>
  );
}
