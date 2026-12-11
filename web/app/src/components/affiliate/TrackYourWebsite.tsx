/// <reference types="solid-js" />
import type { AuthSession } from "@revscope/web-shared/authState";
import { appPath } from "@revscope/web-shared/links";
import { setSelectedProjectId } from "@revscope/web-shared/projectSelection";
import { createSignal, Show } from "solid-js";
import { primaryButton } from "../buttons.css";
import AddProjectDialog from "../dashboard/AddProjectDialog";
import { message, section, sectionDescription, sectionTitle } from "../Settings.css";

/** Offers an affiliate without projects RevScope's analytics for a site of their own. */
export default function TrackYourWebsite(props: { session: AuthSession }) {
  const [adding, setAdding] = createSignal(false);

  return (
    <section class={section}>
      <h2 class={sectionTitle}>Track your own website</h2>
      <p class={sectionDescription}>
        RevScope shows where your visitors come from and which of them go on to pay. Add a website
        to see it on the dashboard.
      </p>
      <Show
        when={props.session.is_admin}
        fallback={<p class={message}>An admin of your account can add a website.</p>}
      >
        <button type="button" class={primaryButton} onClick={() => setAdding(true)}>
          Add a website
        </button>
        <AddProjectDialog
          session={props.session}
          open={adding()}
          onClose={() => setAdding(false)}
          onOpenProject={(projectId) => {
            setSelectedProjectId(projectId);
            window.location.assign(appPath("/dashboard"));
          }}
        />
      </Show>
    </section>
  );
}
