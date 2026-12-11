/// <reference types="solid-js" />
import { createSignal, Show } from "solid-js";
import { secondaryButton } from "./buttons.css";
import { copyField, copyFieldInput, copyFieldRow } from "./CopyField.css";
import { input, statusError, statusMessage } from "./Settings.css";

type CopyFieldProps = {
  value: string;
  /** Names the read-only input for screen readers. */
  label: string;
};

/** A read-only value with a button that copies it. */
export default function CopyField(props: CopyFieldProps) {
  const [copied, setCopied] = createSignal(false);
  const [failed, setFailed] = createSignal(false);

  const copy = async () => {
    try {
      await navigator.clipboard.writeText(props.value);
      setFailed(false);
      setCopied(true);
    } catch {
      setFailed(true);
    }
  };

  return (
    <div class={copyField}>
      <div class={copyFieldRow}>
        <input
          class={`${input} ${copyFieldInput}`}
          readOnly
          aria-label={props.label}
          value={props.value}
          onFocus={(event) => event.currentTarget.select()}
        />
        <button type="button" class={secondaryButton} onClick={() => void copy()}>
          {copied() ? "Copied" : "Copy"}
        </button>
      </div>
      <Show when={failed()}>
        <p class={`${statusMessage} ${statusError}`}>
          Unable to copy. Select the text and copy it instead.
        </p>
      </Show>
    </div>
  );
}
