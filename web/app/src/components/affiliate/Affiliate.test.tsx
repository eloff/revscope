import { render, screen, within } from "@solidjs/testing-library";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mockApi } from "../../../../shared/test/api";
import { signIn, signOut } from "../../../../shared/test/auth";
import { testSession } from "../../../../shared/test/fixtures";
import { stubLocation } from "../../../../shared/test/location";
import type { AffiliateMembership } from "../../lib/affiliateApi";
import Affiliate from "./Affiliate";

const ACCOUNT = "/v2/session/affiliate";
const JOIN = "/v2/session/affiliate/join";
const PAYOUT_SETUP = "/v2/session/affiliate/payout-setup";
const PUBLIC_PROGRAM = "/v2/public/affiliate-program";
const STRIPE = "https://connect.stripe.test/setup/1";

const terms = {
  commission_window_days: 365,
  holdback_bps: 1000,
  holdback_days: 60,
  tiers: [
    { earned_from: 0, rate_bps: 2000 },
    { earned_from: 1_000_000, rate_bps: 2500 },
  ],
};

function membership(overrides: Partial<AffiliateMembership> = {}): AffiliateMembership {
  return {
    project_id: "7",
    project_name: "acme",
    ref: "ada",
    link: "https://acme.test/?ref=ada",
    joined_at: 1_700_000_000,
    program_enabled: true,
    currency: "USD",
    terms,
    rate_bps: 2000,
    purchases: 3,
    customers: 2,
    revenue: 150_000_000,
    earned: 30_000_000,
    held: 3_000_000,
    paid: 20_000_000,
    available: 7_000_000,
    payable: 7_000_000,
    payout_account_created: false,
    payouts_enabled: false,
    commissions: [
      {
        affiliate_id: 1,
        payment_type: "subscription",
        paid_at: 1_700_100_000,
        sale_amount: 50_000_000,
        rate_bps: 2000,
        commission: 10_000_000,
        held: 1_000_000,
        releases_at: 4_000_000_000,
      },
    ],
    payouts: [
      {
        id: 1,
        affiliate_id: 1,
        amount: 20_000_000,
        currency: "USD",
        status: "paid",
        stripe_transfer_id: "tr_1",
        error: null,
        created_at: 1_700_200_000,
      },
    ],
    ...overrides,
  };
}

afterEach(async () => {
  vi.unstubAllGlobals();
  await signOut();
});

function card(name: string) {
  return within(screen.getByRole("region", { name }));
}

describe("Affiliate", () => {
  it("shows each program's link, terms, totals, commissions and payouts", async () => {
    stubLocation("/affiliate");
    signIn();
    mockApi("get", ACCOUNT, { memberships: [membership()] });
    render(() => <Affiliate />);

    expect(await screen.findByRole("heading", { name: "acme" })).toBeInTheDocument();
    const acme = card("acme");
    expect(acme.getByText("Open")).toBeInTheDocument();
    expect(acme.getByLabelText("Your link")).toHaveValue("https://acme.test/?ref=ada");
    expect(
      acme.getByText(
        "Earn 20% of what the customers you refer pay, for 365 days after their first purchase. Your rate rises to 25% once you've earned $1,000.00. 10% of each commission is held back for 60 days to cover refunds and chargebacks.",
      ),
    ).toBeInTheDocument();
    expect(acme.getByText("Revenue").nextElementSibling).toHaveTextContent("$150,000.00");
    expect(acme.getByText("Earned").nextElementSibling).toHaveTextContent("$30,000.00");
    expect(acme.getByText("Available").nextElementSibling).toHaveTextContent("$7,000.00");
    expect(acme.getByText("Purchases").nextElementSibling).toHaveTextContent("3");
    expect(acme.getByRole("cell", { name: "Subscription" })).toBeInTheDocument();
    expect(acme.getByRole("cell", { name: "Paid" })).toBeInTheDocument();
    // Signed in with a project, so there's no offer to add one.
    expect(screen.queryByRole("button", { name: "Add a website" })).not.toBeInTheDocument();
  });

  it("explains a program without a landing page has no link yet", async () => {
    stubLocation("/affiliate");
    signIn();
    mockApi("get", ACCOUNT, {
      memberships: [membership({ link: null, program_enabled: false })],
    });
    render(() => <Affiliate />);
    expect(
      await screen.findByText(
        "The program hasn't set a landing page yet, so there's no link to share.",
      ),
    ).toBeInTheDocument();
    expect(screen.getByText("Closed")).toBeInTheDocument();
    expect(screen.queryByLabelText("Your link")).not.toBeInTheDocument();
  });

  it("asks for the country the first time, then sends the affiliate to Stripe", async () => {
    const assign = stubLocation("/affiliate");
    signIn();
    mockApi("get", ACCOUNT, { memberships: [membership()] });
    const setups = mockApi("post", PAYOUT_SETUP, { url: STRIPE });
    render(() => <Affiliate />);

    const user = userEvent.setup();
    await user.selectOptions(await screen.findByLabelText("Country you're paid in"), "DE");
    await user.click(screen.getByRole("button", { name: "Set up payouts" }));

    await vi.waitFor(() => expect(assign).toHaveBeenCalledWith(STRIPE));
    expect(setups[0]?.body).toEqual({ project_id: "7", country: "DE" });
  });

  it("resumes payout setup without a country once Stripe has the account", async () => {
    const assign = stubLocation("/affiliate");
    signIn();
    mockApi("get", ACCOUNT, { memberships: [membership({ payout_account_created: true })] });
    const setups = mockApi("post", PAYOUT_SETUP, { url: STRIPE });
    render(() => <Affiliate />);

    await userEvent.click(await screen.findByRole("button", { name: "Set up payouts" }));
    await vi.waitFor(() => expect(assign).toHaveBeenCalledWith(STRIPE));
    expect(setups[0]?.body).toEqual({ project_id: "7" });
    expect(screen.queryByLabelText("Country you're paid in")).not.toBeInTheDocument();
  });

  it("leaves payout setup to admins", async () => {
    stubLocation("/affiliate");
    signIn(testSession({ is_admin: false }));
    mockApi("get", ACCOUNT, { memberships: [membership()] });
    render(() => <Affiliate />);
    expect(
      await screen.findByText("An admin of your account can set up payouts."),
    ).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Set up payouts" })).not.toBeInTheDocument();
  });

  it("says Stripe is confirming once onboarding is done", async () => {
    stubLocation("/affiliate", "?payouts=done");
    signIn();
    mockApi("get", ACCOUNT, { memberships: [membership({ payout_account_created: true })] });
    render(() => <Affiliate />);
    expect(
      await screen.findByText("Stripe will confirm your details; payouts start once it does."),
    ).toBeInTheDocument();
  });

  it("asks for a fresh Stripe link when the last one expired", async () => {
    const assign = stubLocation("/affiliate", "?payouts=retry&project=7");
    signIn();
    mockApi("get", ACCOUNT, { memberships: [membership({ payout_account_created: true })] });
    const setups = mockApi("post", PAYOUT_SETUP, { url: STRIPE });
    render(() => <Affiliate />);
    await vi.waitFor(() => expect(assign).toHaveBeenCalledWith(STRIPE));
    expect(setups[0]?.body).toEqual({ project_id: "7" });
  });

  it("joins a program from its signup link with the chosen ref", async () => {
    stubLocation("/affiliate", "?join=acme");
    signIn();
    mockApi("get", ACCOUNT, { memberships: [] });
    const programs = mockApi("get", PUBLIC_PROGRAM, {
      project_name: "acme",
      currency: "USD",
      terms,
    });
    const joins = mockApi("post", JOIN, { memberships: [membership()] });
    mockApi("get", "/v2/session/me", testSession({ is_affiliate: true }));
    render(() => <Affiliate />);

    expect(
      await screen.findByRole("heading", { name: "Join acme's affiliate program" }),
    ).toBeInTheDocument();
    expect(programs[0]?.url.searchParams.get("project")).toBe("acme");
    const user = userEvent.setup();
    await user.type(screen.getByLabelText("Your ref"), "ada");
    await user.click(screen.getByRole("button", { name: "Join" }));

    expect(await screen.findByText("You've joined acme's affiliate program.")).toBeInTheDocument();
    expect(joins[0]?.body).toEqual({ program: "acme", ref: "ada" });
    expect(screen.getByLabelText("Your link")).toHaveValue("https://acme.test/?ref=ada");
    expect(screen.queryByRole("button", { name: "Join" })).not.toBeInTheDocument();
  });

  it("shows the server's reason a join failed", async () => {
    stubLocation("/affiliate", "?join=acme");
    signIn();
    mockApi("get", ACCOUNT, { memberships: [] });
    mockApi("get", PUBLIC_PROGRAM, { project_name: "acme", currency: "USD", terms });
    mockApi("post", JOIN, { error: "That ref is taken in this program. Try another." }, 409);
    render(() => <Affiliate />);

    const user = userEvent.setup();
    await user.type(await screen.findByLabelText("Your ref"), "ada");
    await user.click(screen.getByRole("button", { name: "Join" }));
    expect(
      await screen.findByText("That ref is taken in this program. Try another."),
    ).toBeInTheDocument();
  });

  it("checks a ref before sending it", async () => {
    stubLocation("/affiliate", "?join=acme");
    signIn();
    mockApi("get", ACCOUNT, { memberships: [] });
    mockApi("get", PUBLIC_PROGRAM, { project_name: "acme", currency: "USD", terms });
    const joins = mockApi("post", JOIN, { memberships: [] });
    render(() => <Affiliate />);

    const user = userEvent.setup();
    await user.type(await screen.findByLabelText("Your ref"), "a b");
    await user.click(screen.getByRole("button", { name: "Join" }));
    expect(
      await screen.findByText("Your ref must be 3 to 40 letters, digits, - or _."),
    ).toBeInTheDocument();
    expect(joins).toHaveLength(0);
  });

  it("shows a program that isn't taking affiliates", async () => {
    stubLocation("/affiliate", "?join=gone");
    signIn();
    mockApi("get", ACCOUNT, { memberships: [] });
    mockApi("get", PUBLIC_PROGRAM, { error: "affiliate program not found" }, 404);
    render(() => <Affiliate />);
    expect(await screen.findByText("affiliate program not found")).toBeInTheDocument();
  });

  it("doesn't offer to join a program the account is already in", async () => {
    stubLocation("/affiliate", "?join=acme");
    signIn();
    mockApi("get", ACCOUNT, { memberships: [membership()] });
    render(() => <Affiliate />);
    expect(await screen.findByText("You're already an affiliate of acme.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Join" })).not.toBeInTheDocument();
  });

  it("offers an affiliate without projects a website of their own", async () => {
    stubLocation("/affiliate");
    signIn(testSession({ projects: {}, is_affiliate: true }));
    mockApi("get", ACCOUNT, { memberships: [membership()] });
    render(() => <Affiliate />);
    await userEvent.click(await screen.findByRole("button", { name: "Add a website" }));
    expect(await screen.findByRole("dialog", { name: "Add a project" })).toBeInTheDocument();
  });
});
