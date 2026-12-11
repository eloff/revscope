/// <reference types="solid-js" />
import type { AffiliateProgramForm } from "../lib/affiliateProgramForm";
import { checkboxRow, enabledRow, inlineRow, numberInput } from "./AffiliateProgramSettings.css";
import CommissionTiersField from "./CommissionTiersField";
import CopyField from "./CopyField";
import PayoutKeyField from "./PayoutKeyField";
import { field, fieldGrid, fieldHelp, fieldLabel, input, sectionDescription } from "./Settings.css";

type AffiliateProgramSettingsProps = {
  program: AffiliateProgramForm;
  onChange: (patch: Partial<AffiliateProgramForm>) => void;
};

/** The landing page with a placeholder ref, as affiliates will share it. */
function exampleLink(landingUrl: string): string {
  try {
    const url = new URL(landingUrl.trim());
    url.searchParams.set("ref", "their-ref");
    return url.toString();
  } catch {
    return "your landing page?ref=their-ref";
  }
}

/** The affiliate program's fields in the Settings form, saved with the rest of the page. */
export default function AffiliateProgramSettings(props: AffiliateProgramSettingsProps) {
  const currency = () => props.program.saved.currency;

  return (
    <>
      <p class={sectionDescription}>
        Pay people a share of the sales they refer. Visitors who arrive through an affiliate's link
        and buy become that affiliate's customers, and their purchases earn the affiliate
        commission.
      </p>
      <div class={fieldGrid}>
        <label class={enabledRow}>
          <input
            type="checkbox"
            checked={props.program.enabled}
            onChange={(event) => props.onChange({ enabled: event.currentTarget.checked })}
          />
          Enabled
        </label>

        <div class={field}>
          <label class={fieldLabel} for="settings-affiliates-landing-url">
            Landing page URL
          </label>
          <input
            id="settings-affiliates-landing-url"
            class={input}
            type="url"
            inputMode="url"
            spellcheck={false}
            placeholder="https://example.com/"
            value={props.program.landing_url}
            onInput={(event) => props.onChange({ landing_url: event.currentTarget.value })}
          />
          <p class={fieldHelp}>Where affiliates' links send visitors.</p>
        </div>

        <div class={field}>
          <span class={fieldLabel}>Signup link</span>
          <CopyField value={props.program.saved.signup_url} label="Affiliate signup link" />
          <p class={fieldHelp}>
            Share this with people who want to promote your product. They sign up, choose a ref, and
            share <code>{exampleLink(props.program.landing_url)}</code>.
          </p>
        </div>

        <CommissionTiersField
          tiers={props.program.tiers}
          currency={currency()}
          onChange={(tiers) => props.onChange({ tiers })}
        />

        <div class={field}>
          <label class={fieldLabel} for="settings-affiliates-window">
            Commission window
          </label>
          <div class={inlineRow}>
            <input
              id="settings-affiliates-window"
              class={`${input} ${numberInput}`}
              type="text"
              inputMode="numeric"
              value={props.program.window_days}
              disabled={props.program.lifetime}
              onInput={(event) => props.onChange({ window_days: event.currentTarget.value })}
            />
            days
            <label class={checkboxRow}>
              <input
                type="checkbox"
                checked={props.program.lifetime}
                onChange={(event) => props.onChange({ lifetime: event.currentTarget.checked })}
              />
              Lifetime
            </label>
          </div>
          <p class={fieldHelp}>
            How long a referred customer's purchases earn commission, from their first purchase.
          </p>
        </div>

        <div class={field}>
          <label class={fieldLabel} for="settings-affiliates-holdback">
            Holdback
          </label>
          <div class={inlineRow}>
            <input
              id="settings-affiliates-holdback"
              class={`${input} ${numberInput}`}
              type="text"
              inputMode="decimal"
              value={props.program.holdback_percent}
              onInput={(event) => props.onChange({ holdback_percent: event.currentTarget.value })}
            />
            % for
            <input
              class={`${input} ${numberInput}`}
              type="text"
              inputMode="numeric"
              aria-label="Holdback days"
              value={props.program.holdback_days}
              onInput={(event) => props.onChange({ holdback_days: event.currentTarget.value })}
            />
            days
          </div>
          <p class={fieldHelp}>
            The share of each commission kept back for refunds and chargebacks, and how long after
            the purchase it can be paid out.
          </p>
        </div>

        <PayoutKeyField
          state={props.program.stripe_secret}
          saved={props.program.saved}
          onChange={(stripe_secret) => props.onChange({ stripe_secret })}
        />
      </div>
    </>
  );
}
