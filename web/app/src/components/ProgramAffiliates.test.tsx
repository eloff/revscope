import { render, screen, within } from "@solidjs/testing-library";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { mockApi } from "../../../shared/test/api";
import { testSession } from "../../../shared/test/fixtures";
import type {
  AffiliatePayout,
  ProgramAffiliate,
  ProgramAffiliatesResponse,
} from "../lib/programAffiliatesApi";
import ProgramAffiliates from "./ProgramAffiliates";

const ada: ProgramAffiliate = {
  id: 7,
  ref: "ada",
  name: "Ada Lovelace",
  email: "ada@example.com",
  joined_at: 1_760_000_000,
  payouts_enabled: true,
  rate_bps: 2000,
  purchases: 3,
  customers: 2,
  revenue: 150_000,
  earned: 30_000,
  held: 3_000,
  paid: 10_000,
  available: 17_000,
  payable: 17_000,
  pending_payout: false,
};

const grace: ProgramAffiliate = {
  ...ada,
  id: 8,
  ref: "grace",
  name: "Grace Hopper",
  email: "grace@example.com",
  payouts_enabled: false,
};

function list(overrides: Partial<ProgramAffiliatesResponse> = {}): ProgramAffiliatesResponse {
  return {
    currency: "USD",
    affiliates: [ada, grace],
    commissions: [
      {
        affiliate_id: 7,
        payment_type: "subscription",
        paid_at: 1_760_100_000,
        sale_amount: 50_000,
        rate_bps: 2000,
        commission: 10_000,
        held: 1_000,
        releases_at: 1_765_000_000,
      },
    ],
    payouts: [],
    payout_fee_bps: 100,
    ...overrides,
  };
}

const paid: AffiliatePayout = {
  id: 1,
  affiliate_id: 7,
  amount: 17_000,
  currency: "USD",
  status: "paid",
  stripe_transfer_id: "tr_1",
  error: null,
  created_at: 1_760_200_000,
  fee: 170,
};

function renderList(canPayOut = true) {
  render(() => <ProgramAffiliates session={testSession()} projectId="1" canPayOut={canPayOut} />);
  return userEvent.setup();
}

describe("ProgramAffiliates", () => {
  it("lists affiliates and their referred purchases in the program's currency", async () => {
    mockApi("get", "/v2/session/projects/1/affiliates", list());
    renderList();
    const row = (await screen.findByText("Ada Lovelace")).closest("tr");
    if (!row) {
      throw new Error("no row for Ada");
    }
    expect(within(row).getByText("$150.00")).toBeInTheDocument();
    expect(within(row).getByText("$17.00")).toBeInTheDocument();
    expect(within(row).getByText("20%")).toBeInTheDocument();
    const purchases = screen.getByRole("table", { name: "Recent purchases" });
    expect(within(purchases).getByText("Subscription")).toBeInTheDocument();
    expect(within(purchases).getByText("$50.00")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Pay out grace" })).toBeDisabled();
  });

  it("pays out an affiliate and refreshes the list", async () => {
    let loads = 0;
    mockApi("get", "/v2/session/projects/1/affiliates", () => {
      loads += 1;
      return Response.json(
        loads === 1
          ? list()
          : list({ affiliates: [{ ...ada, available: 0, payable: 0 }], payouts: [paid] }),
      );
    });
    const payouts = mockApi("post", "/v2/session/projects/1/affiliates/payouts", paid);
    const user = renderList();
    await user.click(await screen.findByRole("button", { name: "Pay out ada" }));

    expect(
      await screen.findByText("Paid $17.00 to ada. You owe RevScope its fee of $0.17 on top."),
    ).toBeInTheDocument();
    expect(payouts[0]?.body).toEqual({ affiliate_id: 7 });
    const payoutsTable = await screen.findByRole("table", { name: "Recent payouts" });
    expect(payoutsTable).toHaveTextContent("tr_1");
    expect(within(payoutsTable).getByText("$0.17")).toBeInTheDocument();
    expect(screen.getByText(/Each payout adds RevScope's 1% fee/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Pay out ada" })).toBeDisabled();
  });

  it("shows why a payout failed", async () => {
    mockApi("get", "/v2/session/projects/1/affiliates", list());
    mockApi(
      "post",
      "/v2/session/projects/1/affiliates/payouts",
      { error: "This affiliate hasn't set up payouts yet." },
      409,
    );
    const user = renderList();
    await user.click(await screen.findByRole("button", { name: "Pay out ada" }));
    expect(
      await screen.findByText("This affiliate hasn't set up payouts yet."),
    ).toBeInTheDocument();
  });

  it("reports a transfer Stripe refused", async () => {
    mockApi("get", "/v2/session/projects/1/affiliates", list());
    mockApi("post", "/v2/session/projects/1/affiliates/payouts", {
      ...paid,
      status: "failed",
      stripe_transfer_id: null,
      error: "Insufficient funds",
    });
    const user = renderList();
    await user.click(await screen.findByRole("button", { name: "Pay out ada" }));
    expect(
      await screen.findByText("Stripe refused the $17.00 payout to ada: Insufficient funds."),
    ).toBeInTheDocument();
  });

  it("lets a pending payout be finished though nothing is left available", async () => {
    const pending: AffiliatePayout = { ...paid, status: "pending", stripe_transfer_id: null };
    mockApi(
      "get",
      "/v2/session/projects/1/affiliates",
      list({
        affiliates: [{ ...ada, available: 0, payable: 0, pending_payout: true }],
        payouts: [pending],
      }),
    );
    const payouts = mockApi("post", "/v2/session/projects/1/affiliates/payouts", paid);
    const user = renderList();
    const finish = await screen.findByRole("button", { name: "Pay out ada" });
    expect(finish).toHaveTextContent("Finish payout");
    await user.click(finish);
    expect(await screen.findByText(/^Paid \$17.00 to ada\./)).toBeInTheDocument();
    expect(payouts[0]?.body).toEqual({ affiliate_id: 7 });
  });

  it("offers no payout for less than a cent, which no transfer can carry", async () => {
    mockApi(
      "get",
      "/v2/session/projects/1/affiliates",
      list({ affiliates: [{ ...ada, available: 7, payable: 0 }] }),
    );
    renderList();
    expect(await screen.findByRole("button", { name: "Pay out ada" })).toBeDisabled();
  });

  it("offers no payouts to members", async () => {
    mockApi("get", "/v2/session/projects/1/affiliates", list());
    renderList(false);
    await screen.findByText("Ada Lovelace");
    expect(screen.queryByRole("button", { name: /Pay out/ })).not.toBeInTheDocument();
  });
});
