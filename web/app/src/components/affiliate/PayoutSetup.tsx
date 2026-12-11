/// <reference types="solid-js" />
import type { AuthSession } from "@revscope/web-shared/authState";
import { createSignal, For, Show } from "solid-js";
import { type AffiliateMembership, startPayoutSetup } from "../../lib/affiliateApi";
import { primaryButton } from "../buttons.css";
import { field, fieldLabel, input, message, statusError, statusMessage } from "../Settings.css";
import { payoutSetup } from "./Affiliate.css";
import { browserCountry, payoutCountryOptions } from "./payoutCountries";

type PayoutSetupProps = {
  session: AuthSession;
  membership: AffiliateMembership;
};

/** Sends the affiliate to Stripe to enter the details the program needs to pay them. */
export default function PayoutSetup(props: PayoutSetupProps) {
  const [country, setCountry] = createSignal(browserCountry());
  const [sending, setSending] = createSignal(false);
  const [errorMessage, setErrorMessage] = createSignal("");
  const needsCountry = () => !props.membership.payout_account_created;

  const setUp = async () => {
    setSending(true);
    setErrorMessage("");
    try {
      const url = await startPayoutSetup(
        props.session,
        props.membership.project_id,
        needsCountry() ? country() : undefined,
      );
      window.location.assign(url);
    } catch (caught) {
      setErrorMessage(caught instanceof Error ? caught.message : "Unable to set up payouts.");
      setSending(false);
    }
  };

  return (
    <Show
      when={!props.membership.payouts_enabled}
      fallback={<p class={message}>Payouts are set up.</p>}
    >
      <Show
        when={props.session.is_admin}
        fallback={<p class={message}>An admin of your account can set up payouts.</p>}
      >
        <p class={message}>
          {needsCountry()
            ? "To be paid, enter your details with Stripe, which sends the payouts."
            : "Stripe still needs details from you before it can pay you."}
        </p>
        <div class={payoutSetup}>
          <Show when={needsCountry()}>
            <label class={field}>
              <span class={fieldLabel}>Country you're paid in</span>
              <select
                class={input}
                value={country()}
                onChange={(event) => setCountry(event.currentTarget.value)}
                disabled={sending()}
              >
                <option value="">Choose a country</option>
                <For each={payoutCountryOptions()}>
                  {(option) => <option value={option.code}>{option.name}</option>}
                </For>
              </select>
            </label>
          </Show>
          <button
            type="button"
            class={primaryButton}
            disabled={sending() || (needsCountry() && !country())}
            onClick={() => void setUp()}
          >
            {sending() ? "Opening Stripe…" : "Set up payouts"}
          </button>
        </div>
        <Show when={errorMessage()}>
          <p class={`${statusMessage} ${statusError}`}>{errorMessage()}</p>
        </Show>
      </Show>
    </Show>
  );
}
