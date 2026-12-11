/// <reference types="solid-js" />
import { Show } from "solid-js";
import type { AffiliateProgramForm } from "../lib/affiliateProgramForm";
import type { AffiliateProgramView } from "../lib/settingsApi";
import { accountDetail, pendingRemoval } from "./AffiliateProgramSettings.css";
import { secondaryButton } from "./buttons.css";
import { field, fieldHelp, fieldLabel, input, maskedValue, secretRow } from "./Settings.css";

type KeyState = AffiliateProgramForm["stripe_secret"];

type PayoutKeyFieldProps = {
  state: KeyState;
  saved: AffiliateProgramView;
  onChange: (state: KeyState) => void;
};

const FIELD_ID = "settings-affiliates-stripe-secret";

/** The affiliate program's Stripe key, shown masked once stored like an integration's. */
export default function PayoutKeyField(props: PayoutKeyFieldProps) {
  const update = (patch: Partial<KeyState>) => props.onChange({ ...props.state, ...patch });

  const storedKey = () => (
    <div class={secretRow}>
      <Show
        when={!props.state.remove}
        fallback={
          <>
            <span class={pendingRemoval}>The key will be removed when you save.</span>
            <button type="button" class={secondaryButton} onClick={() => update({ remove: false })}>
              Undo
            </button>
          </>
        }
      >
        <span class={maskedValue}>{props.saved.stripe_secret_masked}</span>
        <button
          id={FIELD_ID}
          type="button"
          class={secondaryButton}
          onClick={() => update({ editing: true, value: "" })}
        >
          Replace
        </button>
        <button type="button" class={secondaryButton} onClick={() => update({ remove: true })}>
          Remove
        </button>
      </Show>
    </div>
  );

  return (
    <div class={field}>
      <label class={fieldLabel} for={FIELD_ID}>
        Stripe secret key for payouts
      </label>
      <Show when={!props.saved.stripe_secret_masked || props.state.editing} fallback={storedKey()}>
        <div class={secretRow}>
          <input
            id={FIELD_ID}
            class={input}
            style={{ flex: "1 1 auto" }}
            type="text"
            autocomplete="off"
            spellcheck={false}
            placeholder="sk_live_…"
            value={props.state.value}
            onInput={(event) => update({ value: event.currentTarget.value })}
          />
          <Show when={props.saved.stripe_secret_masked}>
            <button
              type="button"
              class={secondaryButton}
              onClick={() => update({ editing: false, value: "" })}
            >
              Cancel
            </button>
          </Show>
        </div>
      </Show>
      <p class={fieldHelp}>
        The Stripe account that pays your affiliates, as a Connect platform. It's kept apart from
        your Stripe revenue integration and can be a different account. A restricted key needs write
        access to Connect accounts, account links, and transfers.
      </p>
      <Show when={props.saved.stripe_account_id}>
        <p class={accountDetail}>
          Pays from <code>{props.saved.stripe_account_id}</code>
          <Show when={props.saved.currency}> in {props.saved.currency}</Show>
        </p>
      </Show>
    </div>
  );
}
