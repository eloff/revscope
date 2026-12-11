//! Affiliate programs. A project's owner turns one on in its settings, with
//! a Stripe account kept for paying affiliates. Affiliates sign up on
//! revscope.co, getting a free account, and pick a ref. A purchase attributed
//! to a session that landed with that exact ref binds the customer to them,
//! and the customer's purchases within the program's window earn them a
//! share, of which a part is held back until refunds and chargebacks are
//! unlikely. The owner pays out what's due as Stripe transfers.
//!
//! Commissions are recorded from the project's payments by
//! [`commissions::start_affiliate_commission_task`].

mod commissions;
mod membership;
mod owner;
mod payouts;
mod program;
mod stripe;

use revscope_api::affiliates::{
    AffiliateCommission, AffiliatePayout, AffiliateTerms, AffiliateTotals, CommissionTier,
    PayoutStatus, REF_PARAM,
};

use crate::auth::AuthError;
use crate::db::main::Connection;
use crate::integration::{
    minor_unit_decimals, minor_units_to_thousandths, thousandths_to_minor_units,
};

pub use commissions::{record_project_affiliate_commissions, start_affiliate_commission_task};
pub(crate) use membership::{
    affiliate_account, join_program, payout_setup, public_affiliate_program,
};
// Only revscope.co's signup makes affiliates of new accounts.
#[cfg(not(feature = "self-hosted"))]
pub(crate) use membership::{check_signup_ref, join_program_at_signup, validate_signup_ref};
pub(crate) use owner::program_affiliates;
pub(crate) use payouts::pay_affiliate;
pub(crate) use program::{apply_program, prepare_program, program_view};

pub(crate) const STRIPE_API_BASE_URL: &str = "https://api.stripe.com";

/// RevScope's fee on each payout, which the program's owner pays on top of it
/// with their RevScope plan. None without the billing module, which is what
/// collects it.
pub(crate) const PAYOUT_FEE_BPS: i32 = if cfg!(feature = "billing") { 100 } else { 0 };

/// Namespaces the advisory lock a project's commission run and payouts
/// take, so a payout never sees half of a run.
const LOCK_NAMESPACE: i32 = 0x0AFF_1173;

/// How many of the latest commissions and payouts a page lists.
const RECENT_LIMIT: i64 = 200;

/// A new program's terms: 20% of what referred customers pay in their first
/// year, with a tenth of it held for 60 days.
fn default_terms() -> AffiliateTerms {
    AffiliateTerms {
        commission_window_days: Some(365),
        holdback_bps: 1_000,
        holdback_days: 60,
        tiers: vec![CommissionTier {
            earned_from: 0,
            rate_bps: 2_000,
        }],
    }
}

const MAX_TIERS: usize = 20;
const MAX_WINDOW_DAYS: i32 = 36_500;
const MAX_HOLDBACK_DAYS: i32 = 3_650;
const FULL_BPS: i32 = 10_000;
const REF_MIN_LEN: usize = 3;
const REF_MAX_LEN: usize = 40;
pub(crate) const INVALID_REF: &str =
    "Your ref must be 3 to 40 letters, digits, dashes or underscores.";
pub(crate) const REF_IN_USE: &str =
    "That ref is already in this site's traffic, so its sales couldn't be told apart. Try another.";
pub(crate) const REF_TAKEN: &str = "That ref is taken in this program. Try another.";
const PROGRAM_NOT_FOUND: &str = "That affiliate program doesn't exist or isn't open.";

/// Checks a ref's characters, which keep it whole in a URL without escaping.
/// The database checks the same pattern.
fn validate_ref(ref_code: &str) -> Result<&str, AuthError> {
    let ref_code = ref_code.trim();
    let valid = (REF_MIN_LEN..=REF_MAX_LEN).contains(&ref_code.len())
        && ref_code
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'));
    if valid {
        Ok(ref_code)
    } else {
        Err(AuthError::InvalidRequest(INVALID_REF))
    }
}

/// Puts the tiers in order and checks every term is in range.
fn validate_terms(mut terms: AffiliateTerms) -> Result<AffiliateTerms, AuthError> {
    if terms
        .commission_window_days
        .is_some_and(|days| !(1..=MAX_WINDOW_DAYS).contains(&days))
    {
        return Err(AuthError::InvalidRequest(
            "The commission window must be between 1 day and 100 years, or lifetime.",
        ));
    }
    if !(0..=FULL_BPS).contains(&terms.holdback_bps) {
        return Err(AuthError::InvalidRequest(
            "The holdback must be between 0% and 100%.",
        ));
    }
    if !(0..=MAX_HOLDBACK_DAYS).contains(&terms.holdback_days) {
        return Err(AuthError::InvalidRequest(
            "The holdback period must be between 0 and 3650 days.",
        ));
    }
    terms.tiers.sort_by_key(|tier| tier.earned_from);
    if terms.tiers.is_empty() || terms.tiers.len() > MAX_TIERS {
        return Err(AuthError::InvalidRequest(
            "A program needs between 1 and 20 commission rates.",
        ));
    }
    if terms.tiers[0].earned_from != 0 {
        return Err(AuthError::InvalidRequest(
            "The first commission rate must start from 0 earned.",
        ));
    }
    if terms
        .tiers
        .windows(2)
        .any(|pair| pair[0].earned_from == pair[1].earned_from)
    {
        return Err(AuthError::InvalidRequest(
            "Each commission rate must start from a different amount earned.",
        ));
    }
    if terms
        .tiers
        .iter()
        .any(|tier| !(0..=FULL_BPS).contains(&tier.rate_bps))
    {
        return Err(AuthError::InvalidRequest(
            "Commission rates must be between 0% and 100%.",
        ));
    }
    Ok(terms)
}

/// The rate an affiliate who has earned `earned` so far gets next. `tiers`
/// is ascending and starts at 0, as [`validate_terms`] leaves it.
fn rate_for(tiers: &[CommissionTier], earned: i64) -> i32 {
    tiers
        .iter()
        .take_while(|tier| tier.earned_from <= earned)
        .last()
        .map_or(0, |tier| tier.rate_bps)
}

/// What a payout of `available` sends, in thousandths: whole minor units of
/// `currency`, since that's what a transfer can carry. Nothing without one.
fn payable(available: i64, currency: Option<&str>) -> i64 {
    let Some(currency) = currency else {
        return 0;
    };
    let minor_units = thousandths_to_minor_units(available, currency).max(0);
    minor_units_to_thousandths(minor_units, currency)
}

/// RevScope's fee on a payout of `amount`, in thousandths, rounded to the
/// nearest whole minor unit of `currency`, since that's what can be billed.
fn payout_fee(amount: i64, currency: &str) -> i64 {
    let unit = minor_units_to_thousandths(1, currency);
    let fee = i128::from(amount) * i128::from(PAYOUT_FEE_BPS);
    let full = i128::from(FULL_BPS) * i128::from(unit);
    ((fee + full / 2) / full * i128::from(unit)) as i64
}

/// An amount in thousandths as its currency writes it, such as `$19.50` or
/// `19.50 EUR`, for text that leaves the app.
fn format_amount(thousandths: i64, currency: &str) -> String {
    let minor = thousandths_to_minor_units(thousandths, currency);
    let decimals = u32::from(minor_unit_decimals(currency));
    let number = if decimals == 0 {
        minor.to_string()
    } else {
        let scale = 10_i64.pow(decimals);
        format!(
            "{}.{:0width$}",
            minor / scale,
            (minor % scale).abs(),
            width = decimals as usize
        )
    };
    if currency.eq_ignore_ascii_case("USD") {
        format!("${number}")
    } else {
        format!("{number} {}", currency.to_ascii_uppercase())
    }
}

/// Basis points as a percent, such as `1%` or `2.5%`.
fn format_bps(bps: i32) -> String {
    let whole = bps / 100;
    match bps % 100 {
        0 => format!("{whole}%"),
        rest => format!("{whole}.{}%", format!("{rest:02}").trim_end_matches('0')),
    }
}

/// `bps` basis points of `amount`, rounded toward zero, so a reversal never
/// takes back more than its purchase earned.
fn share(amount: i64, bps: i32) -> i64 {
    (i128::from(amount) * i128::from(bps) / i128::from(FULL_BPS)) as i64
}

fn signup_url(project_name: &str) -> String {
    format!(
        "{}/signup?affiliate={project_name}",
        crate::util::web_base_url()
    )
}

/// The landing page with the affiliate's ref, kept beside whatever query the
/// owner's URL already has.
fn affiliate_link(landing_url: &str, ref_code: &str) -> String {
    let (base, fragment) = match landing_url.split_once('#') {
        Some((base, fragment)) => (base, Some(fragment)),
        None => (landing_url, None),
    };
    let separator = if base.contains('?') { '&' } else { '?' };
    let mut link = format!("{base}{separator}{REF_PARAM}={ref_code}");
    if let Some(fragment) = fragment {
        link.push('#');
        link.push_str(fragment);
    }
    link
}

async fn load_terms(conn: &Connection, project_id: i32) -> Result<AffiliateTerms, AuthError> {
    let Some(row) = conn
        .query_opt(
            "SELECT commission_window_days, holdback_bps, holdback_days
             FROM affiliate_programs WHERE project_id = $1",
            &[&project_id],
        )
        .await?
    else {
        return Ok(default_terms());
    };
    Ok(AffiliateTerms {
        commission_window_days: row.get(0),
        holdback_bps: row.get(1),
        holdback_days: row.get(2),
        tiers: load_tiers(conn, project_id).await?,
    })
}

async fn load_tiers(conn: &Connection, project_id: i32) -> Result<Vec<CommissionTier>, AuthError> {
    let rows = conn
        .query(
            "SELECT earned_from, rate_bps FROM affiliate_commission_tiers
             WHERE project_id = $1 ORDER BY earned_from",
            &[&project_id],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|row| CommissionTier {
            earned_from: row.get(0),
            rate_bps: row.get(1),
        })
        .collect())
}

/// The running totals of each affiliate in `affiliate_ids`, in that order.
async fn load_totals(
    conn: &Connection,
    affiliate_ids: &[i32],
    currency: Option<&str>,
) -> Result<Vec<AffiliateTotals>, AuthError> {
    let rows = conn
        .query(
            "SELECT a.id,
                    COALESCE(c.purchases, 0),
                    COALESCE(cu.customers, 0),
                    COALESCE(c.revenue, 0)::bigint,
                    COALESCE(c.earned, 0)::bigint,
                    COALESCE(c.held, 0)::bigint,
                    COALESCE(p.paid, 0)::bigint
             FROM unnest($1::int[]) AS a(id)
             LEFT JOIN (
                -- What a refund took back can no longer be held for it.
                SELECT c.affiliate_id,
                       COUNT(*) FILTER (WHERE c.sale_amount > 0) AS purchases,
                       SUM(c.sale_amount) AS revenue,
                       SUM(c.commission) AS earned,
                       SUM(GREATEST(0, LEAST(c.held, c.commission + COALESCE(r.reversed, 0))))
                           FILTER (WHERE c.releases_at > NOW()) AS held
                FROM affiliate_commissions c
                LEFT JOIN (
                    SELECT project_id, provider, reverses_payment_id, SUM(commission) AS reversed
                    FROM affiliate_commissions
                    WHERE affiliate_id = ANY($1) AND reverses_payment_id IS NOT NULL
                    GROUP BY project_id, provider, reverses_payment_id
                ) r ON r.project_id = c.project_id
                   AND r.provider = c.provider
                   AND r.reverses_payment_id = c.provider_payment_id
                WHERE c.affiliate_id = ANY($1)
                GROUP BY c.affiliate_id
             ) c ON c.affiliate_id = a.id
             LEFT JOIN (
                SELECT affiliate_id, COUNT(*) AS customers
                FROM affiliate_customers
                WHERE affiliate_id = ANY($1)
                GROUP BY affiliate_id
             ) cu ON cu.affiliate_id = a.id
             LEFT JOIN (
                SELECT affiliate_id, SUM(amount) AS paid
                FROM affiliate_payouts
                WHERE affiliate_id = ANY($1) AND status IN ('pending', 'paid')
                GROUP BY affiliate_id
             ) p ON p.affiliate_id = a.id",
            &[&affiliate_ids],
        )
        .await?;
    let mut by_id: fxhash::FxHashMap<i32, AffiliateTotals> = rows
        .iter()
        .map(|row| {
            let earned: i64 = row.get(4);
            let held: i64 = row.get(5);
            let paid: i64 = row.get(6);
            (
                row.get::<_, i32>(0),
                AffiliateTotals {
                    purchases: row.get(1),
                    customers: row.get(2),
                    revenue: row.get(3),
                    earned,
                    held,
                    paid,
                    available: earned - held - paid,
                    payable: payable(earned - held - paid, currency),
                },
            )
        })
        .collect();
    Ok(affiliate_ids
        .iter()
        .map(|id| by_id.remove(id).unwrap_or_default())
        .collect())
}

/// The latest commissions of the affiliates in `affiliate_ids`, newest first.
async fn load_recent_commissions(
    conn: &Connection,
    affiliate_ids: &[i32],
) -> Result<Vec<AffiliateCommission>, AuthError> {
    let rows = conn
        .query(
            "SELECT affiliate_id, payment_type, EXTRACT(EPOCH FROM paid_at)::bigint,
                    sale_amount, rate_bps, commission, held,
                    EXTRACT(EPOCH FROM releases_at)::bigint
             FROM affiliate_commissions
             WHERE affiliate_id = ANY($1)
             ORDER BY paid_at DESC, id DESC
             LIMIT $2",
            &[&affiliate_ids, &RECENT_LIMIT],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|row| AffiliateCommission {
            affiliate_id: row.get(0),
            payment_type: row.get(1),
            paid_at: row.get(2),
            sale_amount: row.get(3),
            rate_bps: row.get(4),
            commission: row.get(5),
            held: row.get(6),
            releases_at: row.get(7),
        })
        .collect())
}

/// The latest payouts to the affiliates in `affiliate_ids`, newest first.
async fn load_recent_payouts(
    conn: &Connection,
    affiliate_ids: &[i32],
) -> Result<Vec<AffiliatePayout>, AuthError> {
    let rows = conn
        .query(
            &format!(
                "SELECT {PAYOUT_COLUMNS} FROM affiliate_payouts
                 WHERE affiliate_id = ANY($1)
                 ORDER BY created_at DESC, id DESC
                 LIMIT $2"
            ),
            &[&affiliate_ids, &RECENT_LIMIT],
        )
        .await?;
    Ok(rows.iter().map(payout_from_row).collect())
}

const PAYOUT_COLUMNS: &str = "id, affiliate_id, amount, currency, status, stripe_transfer_id,
    error_text, EXTRACT(EPOCH FROM created_at)::bigint, fee";

fn payout_from_row(row: &tokio_postgres::Row) -> AffiliatePayout {
    AffiliatePayout {
        id: row.get(0),
        affiliate_id: row.get(1),
        amount: row.get(2),
        currency: row.get(3),
        status: match row.get::<_, &str>(4) {
            "pending" => PayoutStatus::Pending,
            "paid" => PayoutStatus::Paid,
            "failed" => PayoutStatus::Failed,
            _ => PayoutStatus::Unknown,
        },
        stripe_transfer_id: row.get(5),
        error: row.get(6),
        created_at: row.get(7),
        // Only a paid payout's fee is owed, and payouts from before the fee
        // have none.
        fee: (row.get::<_, &str>(4) == "paid")
            .then(|| row.get::<_, i64>(8))
            .filter(|fee| *fee > 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tier(earned_from: i64, rate_bps: i32) -> CommissionTier {
        CommissionTier {
            earned_from,
            rate_bps,
        }
    }

    #[test]
    fn a_rate_steps_up_once_earnings_reach_its_tier() {
        let tiers = [tier(0, 2_000), tier(100_000, 2_500), tier(500_000, 3_000)];
        assert_eq!(rate_for(&tiers, 0), 2_000);
        assert_eq!(rate_for(&tiers, 99_999), 2_000);
        assert_eq!(rate_for(&tiers, 100_000), 2_500);
        assert_eq!(rate_for(&tiers, 10_000_000), 3_000);
    }

    #[cfg(feature = "billing")]
    #[test]
    fn the_fee_is_a_percent_of_the_payout_to_the_nearest_cent() {
        assert_eq!(payout_fee(19_500, "USD"), 200);
        assert_eq!(payout_fee(14_000, "USD"), 140);
        assert_eq!(payout_fee(1_490, "USD"), 10);
        assert_eq!(payout_fee(400, "USD"), 0);
        assert_eq!(payout_fee(1_250_000, "JPY"), 13_000);
    }

    #[test]
    fn amounts_and_rates_read_as_their_currency_writes_them() {
        assert_eq!(format_amount(19_500, "USD"), "$19.50");
        assert_eq!(format_amount(1_250_000, "JPY"), "1250 JPY");
        assert_eq!(format_amount(1_250, "KWD"), "1.250 KWD");
        assert_eq!(format_bps(100), "1%");
        assert_eq!(format_bps(250), "2.5%");
    }

    #[test]
    fn only_whole_minor_units_are_payable() {
        assert_eq!(payable(2_997, Some("USD")), 2_990);
        assert_eq!(payable(1_250_999, Some("JPY")), 1_250_000);
        assert_eq!(payable(-5_000, Some("USD")), 0);
        assert_eq!(payable(9_000, None), 0);
    }

    #[test]
    fn a_share_rounds_toward_zero_both_ways() {
        assert_eq!(share(10_005, 2_000), 2_001);
        assert_eq!(share(10_009, 1_000), 1_000);
        assert_eq!(share(-10_009, 1_000), -1_000);
    }

    #[test]
    fn terms_are_sorted_and_must_start_at_zero() {
        let mut terms = default_terms();
        terms.tiers = vec![tier(50_000, 3_000), tier(0, 2_000)];
        let terms = validate_terms(terms).expect("valid");
        assert_eq!(terms.tiers, vec![tier(0, 2_000), tier(50_000, 3_000)]);

        let mut terms = default_terms();
        terms.tiers = vec![tier(1, 2_000)];
        assert!(validate_terms(terms).is_err());
        let mut terms = default_terms();
        terms.tiers = vec![tier(0, 2_000), tier(0, 3_000)];
        assert!(validate_terms(terms).is_err());
        let mut terms = default_terms();
        terms.tiers = vec![tier(0, 10_001)];
        assert!(validate_terms(terms).is_err());
        let mut terms = default_terms();
        terms.commission_window_days = Some(0);
        assert!(validate_terms(terms).is_err());
    }

    #[test]
    fn a_ref_is_letters_digits_dashes_and_underscores() {
        assert_eq!(validate_ref(" alice_99-x ").ok(), Some("alice_99-x"));
        for bad in ["ab", "has space", "a/b", "émile", &"x".repeat(41)] {
            assert!(validate_ref(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_link_adds_the_ref_beside_any_query_and_before_any_fragment() {
        assert_eq!(
            affiliate_link("https://a.example/", "alice"),
            "https://a.example/?ref=alice"
        );
        assert_eq!(
            affiliate_link("https://a.example/p?x=1#top", "alice"),
            "https://a.example/p?x=1&ref=alice#top"
        );
    }
}
