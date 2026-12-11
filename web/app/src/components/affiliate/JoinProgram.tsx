/// <reference types="solid-js" />
import { describeAffiliateTerms, validateAffiliateRef } from "@revscope/web-shared/affiliateTerms";
import type { AuthSession } from "@revscope/web-shared/authState";
import { createResource, createSignal, Show } from "solid-js";
import {
  type AffiliateAccount,
  fetchPublicAffiliateProgram,
  joinAffiliateProgram,
} from "../../lib/affiliateApi";
import { primaryButton } from "../buttons.css";
import {
  field,
  fieldGrid,
  fieldHelp,
  fieldLabel,
  input,
  message,
  section,
  sectionTitle,
  statusError,
  statusMessage,
} from "../Settings.css";
import { termsText } from "./Affiliate.css";

type JoinProgramProps = {
  session: AuthSession;
  /** The program's project name, from its signup link. */
  program: string;
  onJoined: (account: AffiliateAccount) => void;
};

/** Joins an affiliate program with the signed-in account, choosing the ref its link carries. */
export default function JoinProgram(props: JoinProgramProps) {
  const [program] = createResource(() => props.program, fetchPublicAffiliateProgram);
  const [ref, setRef] = createSignal("");
  const [joining, setJoining] = createSignal(false);
  const [errorMessage, setErrorMessage] = createSignal("");

  const submit = async (event: SubmitEvent) => {
    event.preventDefault();
    const chosen = ref().trim();
    const invalid = validateAffiliateRef(chosen);
    if (invalid) {
      setErrorMessage(invalid);
      return;
    }
    setJoining(true);
    setErrorMessage("");
    try {
      props.onJoined(await joinAffiliateProgram(props.session, props.program, chosen));
    } catch (caught) {
      setErrorMessage(caught instanceof Error ? caught.message : "Unable to join the program.");
    } finally {
      setJoining(false);
    }
  };

  return (
    <section class={section}>
      <Show when={!program.loading} fallback={<p class={message}>Loading the program…</p>}>
        <Show
          when={!program.error && program()}
          fallback={
            <p class={`${statusMessage} ${statusError}`}>
              {(program.error as Error | undefined)?.message ?? "Unable to load the program."}
            </p>
          }
        >
          {(found) => (
            <>
              <h2 class={sectionTitle}>Join {found().project_name}'s affiliate program</h2>
              <p class={termsText}>{describeAffiliateTerms(found().terms, found().currency)}</p>
              <Show
                when={props.session.is_admin}
                fallback={<p class={message}>Only an admin of your account can join programs.</p>}
              >
                <form class={fieldGrid} onSubmit={(event) => void submit(event)}>
                  <div class={field}>
                    <label class={fieldLabel} for="affiliate-ref">
                      Your ref
                    </label>
                    <input
                      id="affiliate-ref"
                      class={input}
                      autocomplete="off"
                      value={ref()}
                      onInput={(event) => setRef(event.currentTarget.value)}
                      disabled={joining()}
                    />
                    <p class={fieldHelp}>
                      3 to 40 letters, digits, - or _. Your link ends with ?ref= and this.
                    </p>
                  </div>
                  <Show when={errorMessage()}>
                    <p class={`${statusMessage} ${statusError}`}>{errorMessage()}</p>
                  </Show>
                  <div>
                    <button type="submit" class={primaryButton} disabled={joining()}>
                      {joining() ? "Joining…" : "Join"}
                    </button>
                  </div>
                </form>
              </Show>
            </>
          )}
        </Show>
      </Show>
    </section>
  );
}
