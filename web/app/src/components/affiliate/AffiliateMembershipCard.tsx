/// <reference types="solid-js" />
import {
  describeAffiliateTerms,
  formatAffiliateAmount,
  formatRateBps,
  shownAvailable,
} from "@revscope/web-shared/affiliateTerms";
import type { AuthSession } from "@revscope/web-shared/authState";
import { formatDate } from "@revscope/web-shared/subscriptionLabels";
import { For, Show } from "solid-js";
import type { AffiliateMembership } from "../../lib/affiliateApi";
import AffiliateActivity from "../AffiliateActivity";
import CopyField from "../CopyField";
import {
  message,
  section,
  sectionDescription,
  sectionTitle,
  subsectionTitle,
} from "../Settings.css";
import {
  closedTag,
  fact,
  factLabel,
  facts,
  factValue,
  membershipHeader,
  openTag,
  termsText,
} from "./Affiliate.css";
import PayoutSetup from "./PayoutSetup";

type AffiliateMembershipCardProps = {
  session: AuthSession;
  membership: AffiliateMembership;
};

/** One program the account is an affiliate of: its link, terms, totals and payouts. */
export default function AffiliateMembershipCard(props: AffiliateMembershipCardProps) {
  const money = (amount: number) => formatAffiliateAmount(amount, props.membership.currency);
  const totals = () => {
    const membership = props.membership;
    return [
      ["Purchases", membership.purchases.toLocaleString()],
      ["Customers", membership.customers.toLocaleString()],
      ["Revenue", money(membership.revenue)],
      ["Earned", money(membership.earned)],
      ["Held back", money(membership.held)],
      ["Paid", money(membership.paid)],
      ["Available", money(shownAvailable(membership))],
    ];
  };

  return (
    <section class={section} aria-label={props.membership.project_name}>
      <div class={membershipHeader}>
        <h2 class={sectionTitle}>{props.membership.project_name}</h2>
        <span class={props.membership.program_enabled ? openTag : closedTag}>
          {props.membership.program_enabled ? "Open" : "Closed"}
        </span>
      </div>
      <p class={sectionDescription}>
        Your ref is <code>{props.membership.ref}</code>, since{" "}
        {formatDate(props.membership.joined_at)}.
        <Show when={!props.membership.program_enabled}>
          {" "}
          The program has closed, so new purchases no longer earn commission.
        </Show>
      </p>

      <Show
        when={props.membership.link}
        fallback={
          <p class={message}>
            The program hasn't set a landing page yet, so there's no link to share.
          </p>
        }
      >
        {(link) => <CopyField label="Your link" value={link()} />}
      </Show>

      <p class={termsText}>
        {describeAffiliateTerms(props.membership.terms, props.membership.currency)}
      </p>
      <p class={message}>
        Your next referred purchase earns {formatRateBps(props.membership.rate_bps)}.
      </p>

      <dl class={facts}>
        <For each={totals()}>
          {([label, value]) => (
            <div class={fact}>
              <dt class={factLabel}>{label}</dt>
              <dd class={factValue}>{value}</dd>
            </div>
          )}
        </For>
      </dl>

      <h3 class={subsectionTitle}>Getting paid</h3>
      <PayoutSetup session={props.session} membership={props.membership} />
      <AffiliateActivity
        commissions={props.membership.commissions}
        payouts={props.membership.payouts}
        currency={props.membership.currency}
      />
    </section>
  );
}
