/// <reference types="solid-js" />
import { Index, Show } from "solid-js";
import type { TierDraft } from "../lib/affiliateProgramForm";
import {
  inlineRow,
  numberInput,
  tierFieldset,
  tierLegend,
  tierList,
} from "./AffiliateProgramSettings.css";
import { secondaryButton } from "./buttons.css";
import { fieldHelp, fieldLabel, input } from "./Settings.css";

type CommissionTiersFieldProps = {
  tiers: TierDraft[];
  currency: string | null;
  onChange: (tiers: TierDraft[]) => void;
};

/** Rows of "from this total earned, this percent"; the first row always starts at 0. */
export default function CommissionTiersField(props: CommissionTiersFieldProps) {
  const setTier = (index: number, patch: Partial<TierDraft>) =>
    props.onChange(props.tiers.map((tier, at) => (at === index ? { ...tier, ...patch } : tier)));

  return (
    <fieldset class={tierFieldset}>
      <legend class={`${fieldLabel} ${tierLegend}`}>Commission rates</legend>
      <div class={tierList}>
        {/* Index keys rows by position, so typing in a row doesn't rebuild it and drop focus. */}
        <Index each={props.tiers}>
          {(tier, index) => (
            <div class={inlineRow}>
              From
              <input
                class={`${input} ${numberInput}`}
                type="text"
                inputMode="decimal"
                aria-label={`Rate ${index + 1} starts at total earned`}
                value={index === 0 ? "0" : tier().from}
                disabled={index === 0}
                onInput={(event) => setTier(index, { from: event.currentTarget.value })}
              />
              {props.currency ?? ""} earned:
              <input
                class={`${input} ${numberInput}`}
                type="text"
                inputMode="decimal"
                aria-label={`Rate ${index + 1} percent`}
                value={tier().percent}
                onInput={(event) => setTier(index, { percent: event.currentTarget.value })}
              />
              %
              <Show when={index > 0}>
                <button
                  type="button"
                  class={secondaryButton}
                  aria-label={`Remove rate ${index + 1}`}
                  onClick={() => props.onChange(props.tiers.filter((_, at) => at !== index))}
                >
                  Remove
                </button>
              </Show>
            </div>
          )}
        </Index>
      </div>
      <div>
        <button
          type="button"
          class={secondaryButton}
          onClick={() =>
            props.onChange([
              ...props.tiers,
              { from: "", percent: props.tiers.at(-1)?.percent ?? "" },
            ])
          }
        >
          Add rate
        </button>
      </div>
      <p class={fieldHelp}>
        An affiliate's rate steps up as the commission they've earned so far reaches each total, so
        affiliates who sell more earn more.
      </p>
    </fieldset>
  );
}
