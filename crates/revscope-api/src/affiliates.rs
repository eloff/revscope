//! Affiliate programs: a project's owner pays affiliates a share of the
//! purchases that visitors arriving with the affiliate's `ref` go on to make,
//! through a Stripe account set up only for those payouts.
//!
//! Amounts are integer thousandths of the program's currency, like every
//! other amount the API returns, and rates are basis points (1% is 100).

use serde::{Deserialize, Serialize};

/// The landing page query parameter an affiliate's link carries.
pub const REF_PARAM: &str = "ref";

/// The rate an affiliate earns once their commissions so far reach
/// `earned_from`. A program's first tier starts at 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommissionTier {
    pub earned_from: i64,
    pub rate_bps: i32,
}

/// What a program pays, as shown to its owner and to affiliates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AffiliateTerms {
    /// Days a referred customer's purchases earn commission, counted from
    /// their first referred purchase. `None` means for as long as they buy.
    pub commission_window_days: Option<i32>,
    /// Share of each commission held back for refunds and chargebacks.
    pub holdback_bps: i32,
    /// Days after a purchase until its held-back share can be paid out.
    pub holdback_days: i32,
    /// Ascending by `earned_from`.
    pub tiers: Vec<CommissionTier>,
}

/// A project's program, in its settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AffiliateProgramView {
    pub enabled: bool,
    /// The page an affiliate's link points at, before its `ref`.
    pub landing_url: Option<String>,
    #[serde(flatten)]
    pub terms: AffiliateTerms,
    /// Masked secret key of the Stripe account that pays affiliates.
    pub stripe_secret_masked: Option<String>,
    /// That account's id, read from Stripe when the key was saved.
    pub stripe_account_id: Option<String>,
    /// That account's default currency, uppercase, which commissions are in.
    pub currency: Option<String>,
    /// Where affiliates sign up for this program.
    pub signup_url: String,
}

/// A program as saved from the settings page. Every field but the secret is
/// written as sent.
#[derive(Clone, Serialize, Deserialize)]
pub struct AffiliateProgramInput {
    pub enabled: bool,
    #[serde(default)]
    pub landing_url: Option<String>,
    #[serde(flatten)]
    pub terms: AffiliateTerms,
    /// `null`/absent keeps the stored key, `""` clears it, otherwise replaces it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stripe_secret: Option<String>,
}

impl std::fmt::Debug for AffiliateProgramInput {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AffiliateProgramInput")
            .field("enabled", &self.enabled)
            .field("landing_url", &self.landing_url)
            .field("terms", &self.terms)
            .field(
                "stripe_secret",
                &self.stripe_secret.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

/// An affiliate's running totals in one program.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AffiliateTotals {
    /// Referred purchases, not counting refunds and chargebacks.
    pub purchases: i64,
    /// Customers bound to the affiliate by a referred purchase.
    pub customers: i64,
    /// What referred customers paid, less refunds and chargebacks.
    pub revenue: i64,
    /// Commission earned, less reversals for refunds and chargebacks.
    pub earned: i64,
    /// The part of `earned` still held back.
    pub held: i64,
    /// Paid out, or being paid out.
    pub paid: i64,
    /// `earned - held - paid`. Negative when refunds reversed commission
    /// already paid, which later commissions make up first.
    pub available: i64,
    /// What a payout would send now: `available` rounded down to whole
    /// cents (or the currency's smallest unit), and never below 0.
    #[serde(default)]
    pub payable: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PayoutStatus {
    /// Sent to Stripe without an answer yet. Paying the affiliate again
    /// resends it rather than paying twice.
    Pending,
    Paid,
    Failed,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AffiliatePayout {
    pub id: i64,
    pub affiliate_id: i32,
    pub amount: i64,
    pub currency: String,
    pub status: PayoutStatus,
    pub stripe_transfer_id: Option<String>,
    /// Stripe's reason, when it refused the transfer.
    pub error: Option<String>,
    /// Unix seconds.
    pub created_at: i64,
    /// RevScope's fee on a paid payout, which the program's owner owes on top
    /// of `amount`. Only the owner is sent it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fee: Option<i64>,
}

/// A purchase that earned commission, or a refund or chargeback that
/// reversed some.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AffiliateCommission {
    pub affiliate_id: i32,
    /// `single`, `subscription`, `refund` or `chargeback`.
    pub payment_type: String,
    /// Unix seconds.
    pub paid_at: i64,
    /// Negative for refunds and chargebacks.
    pub sale_amount: i64,
    pub rate_bps: i32,
    pub commission: i64,
    pub held: i64,
    /// When `held` can be paid out, in unix seconds.
    pub releases_at: i64,
}

/// One affiliate of a program, as its owner sees them.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgramAffiliate {
    pub id: i32,
    #[serde(rename = "ref")]
    pub ref_code: String,
    pub name: String,
    pub email: String,
    /// Unix seconds.
    pub joined_at: i64,
    /// Whether Stripe has confirmed it takes transfers to the affiliate. Not
    /// asked again after that, so a transfer Stripe later refuses shows as a
    /// failed payout with Stripe's reason.
    pub payouts_enabled: bool,
    /// The rate their next purchase earns.
    pub rate_bps: i32,
    /// A payout to them is still waiting on Stripe; paying them again
    /// finishes it.
    #[serde(default)]
    pub pending_payout: bool,
    #[serde(flatten)]
    pub totals: AffiliateTotals,
}

/// `GET /v2/session/projects/{id}/affiliates`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgramAffiliatesResponse {
    pub currency: Option<String>,
    pub affiliates: Vec<ProgramAffiliate>,
    /// The most recent, newest first.
    pub commissions: Vec<AffiliateCommission>,
    /// The most recent, newest first.
    pub payouts: Vec<AffiliatePayout>,
    /// RevScope's fee on each payout, in basis points.
    #[serde(default)]
    pub payout_fee_bps: i32,
}

/// `POST /v2/session/projects/{id}/affiliates/payouts`: pays the affiliate
/// what's available, or resends a payout still pending.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PayoutRequest {
    pub affiliate_id: i32,
}

/// One program the signed-in account is an affiliate of.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AffiliateMembership {
    pub project_id: String,
    pub project_name: String,
    #[serde(rename = "ref")]
    pub ref_code: String,
    /// The program's landing page with the affiliate's `ref`, once the owner
    /// has set one.
    pub link: Option<String>,
    /// Unix seconds.
    pub joined_at: i64,
    /// Whether the program still pays for new purchases.
    pub program_enabled: bool,
    pub currency: Option<String>,
    pub terms: AffiliateTerms,
    pub rate_bps: i32,
    #[serde(flatten)]
    pub totals: AffiliateTotals,
    /// Whether onboarding with the program's Stripe account has started.
    pub payout_account_created: bool,
    pub payouts_enabled: bool,
    /// The most recent, newest first.
    pub commissions: Vec<AffiliateCommission>,
    /// The most recent, newest first.
    pub payouts: Vec<AffiliatePayout>,
}

/// `GET /v2/session/affiliate`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AffiliateAccountResponse {
    pub memberships: Vec<AffiliateMembership>,
}

/// `POST /v2/session/affiliate/join`: joins a program with an account that
/// already exists.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JoinProgramRequest {
    /// The program's project name, from its signup link.
    pub program: String,
    #[serde(rename = "ref")]
    pub ref_code: String,
}

/// `POST /v2/session/affiliate/payout-setup`: answers with the Stripe page
/// where the affiliate enters the details payouts need.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PayoutSetupRequest {
    pub project_id: String,
    /// ISO 3166-1 alpha-2 country the affiliate is paid in. Only read the
    /// first time, when Stripe creates their account.
    #[serde(default)]
    pub country: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PayoutSetupResponse {
    pub url: String,
}

/// `GET /v2/public/affiliate-program?project={name}`: what a signup page
/// shows about the program it signs an affiliate up for. Only enabled
/// programs are found.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicAffiliateProgram {
    pub project_name: String,
    pub currency: Option<String>,
    pub terms: AffiliateTerms,
}

/// The query of [`PublicAffiliateProgram`]'s route.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicAffiliateProgramQuery {
    pub project: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_never_reaches_debug_output() {
        let input = AffiliateProgramInput {
            enabled: true,
            landing_url: None,
            terms: AffiliateTerms {
                commission_window_days: None,
                holdback_bps: 0,
                holdback_days: 0,
                tiers: Vec::new(),
            },
            stripe_secret: Some("sk_live_hunter2".to_string()),
        };
        assert!(!format!("{input:?}").contains("hunter2"));
    }

    #[test]
    fn terms_sit_beside_the_program_fields_on_the_wire() {
        let body = r#"{"enabled":true,"landing_url":"https://a.example","commission_window_days":null,
            "holdback_bps":1000,"holdback_days":60,"tiers":[{"earned_from":0,"rate_bps":2000}]}"#;
        let input: AffiliateProgramInput = serde_json::from_str(body).expect("parses");
        assert_eq!(input.terms.commission_window_days, None);
        assert_eq!(input.terms.tiers[0].rate_bps, 2000);
        assert_eq!(input.stripe_secret, None);
    }

    #[test]
    fn a_payout_status_this_client_does_not_know_still_parses() {
        let status: PayoutStatus = serde_json::from_str(r#""reversed""#).unwrap();
        assert_eq!(status, PayoutStatus::Unknown);
    }
}
