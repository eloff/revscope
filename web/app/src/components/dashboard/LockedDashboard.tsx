/// <reference types="solid-js" />
import { type AuthSession, revalidateAuthSession } from "@revscope/web-shared/authState";
import LoggedInUser from "@revscope/web-shared/LoggedInUser";
import type { ProjectOption } from "@revscope/web-shared/projectSelection";
import { onCleanup, onMount, Show } from "solid-js";
import { primaryButton } from "../buttons.css";
import DashboardBrand from "./DashboardBrand";
import { filtersBar, filtersBarAccount } from "./DashboardFilters.css";
import { container, description, heading, links } from "./NoDataView.css";

/** How often the page checks for a new subscription, and how many times each time it's viewed. */
const RECHECK_INTERVAL_MS = 5_000;
const MAX_RECHECKS = 24;

type LockedDashboardProps = {
  session: AuthSession;
  projects?: ProjectOption[];
  projectId: string;
  onProjectChange?: (projectId: string) => void;
};

/** In place of the dashboard for an account that has never paid and has no trial or subscription. */
export default function LockedDashboard(props: LockedDashboardProps) {
  // The cached account can predate a subscription started minutes ago, and
  // the server hears of one only when Stripe reports it, which can be after the
  // customer gets here from checkout.
  onMount(() => {
    let rechecks = 0;
    const recheck = () => {
      if (document.visibilityState === "visible" && rechecks < MAX_RECHECKS) {
        rechecks += 1;
        void revalidateAuthSession();
      }
    };
    const startRechecking = () => {
      rechecks = 0;
      recheck();
    };
    const interval = setInterval(recheck, RECHECK_INTERVAL_MS);
    startRechecking();
    document.addEventListener("visibilitychange", startRechecking);
    onCleanup(() => {
      clearInterval(interval);
      document.removeEventListener("visibilitychange", startRechecking);
    });
  });

  return (
    <>
      <div class={filtersBar}>
        <DashboardBrand />
        <div class={filtersBarAccount}>
          <LoggedInUser
            projects={props.projects}
            projectId={props.projectId}
            onProjectChange={(projectId) => props.onProjectChange?.(projectId)}
          />
        </div>
      </div>
      <div class={container}>
        <h1 class={heading}>Your dashboard is locked</h1>
        <p class={description}>
          This account has no trial or subscription. We're still recording visits to your website,
          and you'll see them here as soon as{" "}
          {props.session.is_admin ? "you choose a plan" : "an admin of your account chooses a plan"}
          .
        </p>
        <Show when={props.session.is_admin}>
          <div class={links}>
            <a class={primaryButton} href="/billing">
              Choose a plan
            </a>
          </div>
        </Show>
      </div>
    </>
  );
}
