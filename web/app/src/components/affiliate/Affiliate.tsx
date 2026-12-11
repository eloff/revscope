/// <reference types="solid-js" />
import { type AuthSession, reloadAuthSession, useAuthState } from "@revscope/web-shared/authState";
import { createResource, createSignal, For, onMount, Show } from "solid-js";
import {
  type AffiliateAccount,
  fetchAffiliateAccount,
  startPayoutSetup,
} from "../../lib/affiliateApi";
import {
  header,
  heading,
  message,
  page,
  statusError,
  statusMessage,
  statusSuccess,
  subtitle,
} from "../Settings.css";
import AffiliateMembershipCard from "./AffiliateMembershipCard";
import JoinProgram from "./JoinProgram";
import TrackYourWebsite from "./TrackYourWebsite";

/** The `/affiliate` page: the programs the account refers customers to, and joining one. */
export default function Affiliate() {
  const { authUser, authResolved } = useAuthState();

  return (
    <div class={page}>
      <header class={header}>
        <h1 class={heading}>Affiliate</h1>
        <p class={subtitle}>Your links, commissions and payouts in the programs you've joined.</p>
      </header>
      <Show when={authResolved()} fallback={<p class={message}>Loading…</p>}>
        <Show
          when={authUser()}
          fallback={<p class={message}>Log in to see your affiliate programs.</p>}
        >
          {(user) => <AffiliatePrograms session={user()} />}
        </Show>
      </Show>
    </div>
  );
}

function AffiliatePrograms(props: { session: AuthSession }) {
  // Stripe's onboarding comes back with `payouts`, and a program's signup link with `join`.
  const params = new URLSearchParams(window.location.search);
  const payouts = params.get("payouts");
  const retryProject = payouts === "retry" ? params.get("project") : null;
  const [join, setJoin] = createSignal(params.get("join") ?? "");
  const [joined, setJoined] = createSignal("");
  const [retryError, setRetryError] = createSignal("");
  // Read once, so adding a website doesn't unmount the dialog that says it was added.
  const hasNoProjects = Object.keys(props.session.projects).length === 0;

  const [account, { mutate }] = createResource(() => fetchAffiliateAccount(props.session));
  // Reading an errored resource rethrows, so check the error first.
  const memberships = () => (account.error ? [] : (account()?.memberships ?? []));
  const alreadyJoined = () =>
    memberships().some((membership) => membership.project_name === join());

  // An expired onboarding link sends the affiliate here to be given a fresh one.
  onMount(() => {
    if (retryProject) {
      startPayoutSetup(props.session, retryProject)
        .then((url) => window.location.assign(url))
        .catch((caught: unknown) =>
          setRetryError(caught instanceof Error ? caught.message : "Unable to set up payouts."),
        );
    }
  });

  const onJoined = (next: AffiliateAccount) => {
    mutate(next);
    setJoined(join());
    setJoin("");
    const url = new URL(window.location.href);
    url.searchParams.delete("join");
    window.history.replaceState(null, "", `${url.pathname}${url.search}`);
    // The account menu links here once `/v2/session/me` says it's an affiliate.
    void reloadAuthSession();
  };

  return (
    <>
      <Show when={payouts === "done"}>
        <p class={`${statusMessage} ${statusSuccess}`}>
          Stripe will confirm your details; payouts start once it does.
        </p>
      </Show>
      <Show when={retryProject}>
        <Show
          when={retryError()}
          fallback={<p class={message}>Opening Stripe to finish setting up payouts…</p>}
        >
          <p class={`${statusMessage} ${statusError}`}>{retryError()}</p>
        </Show>
      </Show>
      <Show when={joined()}>
        <p class={`${statusMessage} ${statusSuccess}`}>
          You've joined {joined()}'s affiliate program.
        </p>
      </Show>

      <Show when={account.loading}>
        <p class={message}>Loading your programs…</p>
      </Show>
      <Show when={account.error}>
        <p class={`${statusMessage} ${statusError}`}>{(account.error as Error).message}</p>
      </Show>

      <Show when={join() && account.state === "ready"}>
        <Show
          when={!alreadyJoined()}
          fallback={<p class={message}>You're already an affiliate of {join()}.</p>}
        >
          <JoinProgram session={props.session} program={join()} onJoined={onJoined} />
        </Show>
      </Show>

      <For each={memberships()}>
        {(membership) => (
          <AffiliateMembershipCard session={props.session} membership={membership} />
        )}
      </For>
      <Show when={account.state === "ready" && memberships().length === 0 && !join()}>
        <p class={message}>
          You haven't joined an affiliate program yet. A program's signup link brings you here to
          join it.
        </p>
      </Show>

      <Show when={hasNoProjects}>
        <TrackYourWebsite session={props.session} />
      </Show>
    </>
  );
}
