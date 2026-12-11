//! Paying an affiliate what's available, as one Stripe transfer.
//!
//! The payout row is committed as pending before Stripe is asked, and counts
//! as paid from then on. If Stripe's answer is lost, paying the affiliate
//! again first asks Stripe for a transfer already made for that payout, by its
//! transfer group, and only then resends it under the same idempotency key.
//! The group outlives the key, which Stripe forgets after a day, so the worst
//! a crash does is leave a payout pending until someone retries.

use std::sync::Arc;

#[cfg(feature = "billing")]
use revscope_api::affiliates::PayoutStatus;
use revscope_api::affiliates::{AffiliatePayout, PayoutRequest};

use crate::auth::AuthError;
use crate::authorize::AdminProject;
use crate::crypto;
use crate::db::main::Connection;
use crate::db::open_main_database_write;
use crate::integration::thousandths_to_minor_units;
use crate::server_context::ServerContext;
use crate::util::block_on;

use super::stripe::{StripeConnect, StripeError};
use super::{
    LOCK_NAMESPACE, PAYOUT_COLUMNS, PAYOUT_FEE_BPS, format_amount, format_bps, load_totals,
    payout_fee, payout_from_row,
};

const NO_SUCH_AFFILIATE: &str = "This program has no such affiliate.";
const NO_PAYOUT_KEY: &str =
    "Add the Stripe account that pays affiliates in the Affiliates tab first.";
const NOT_ONBOARDED: &str = "This affiliate hasn't finished setting up payouts with Stripe yet.";
const NOTHING_AVAILABLE: &str = "Nothing is available to pay this affiliate yet.";
const STRIPE_UNAVAILABLE: &str =
    "Stripe didn't answer. Pay out again to resend the same transfer; it won't be paid twice.";

pub(crate) fn pay_affiliate(
    server_context: Arc<ServerContext>,
    project: &AdminProject,
    request: PayoutRequest,
) -> Result<AffiliatePayout, AuthError> {
    crate::email_verification::require_verified(project.admin().user())?;
    let project_id = project.key();
    let user_id = project.admin().user().user_id.clone();
    block_on(async move {
        let conn = open_main_database_write(server_context.clone()).await?;
        // Asks Stripe outside the lock; what it learns is saved for the read below.
        let unlocked = load_affiliate(&conn, project_id, request.affiliate_id).await?;
        if let (Some(account), false) = (&unlocked.stripe_account_id, unlocked.payouts_enabled) {
            let stripe = StripeConnect::new(&server_context, &unlocked.secret);
            refresh_payouts_enabled(&conn, &stripe, unlocked.id, account).await?;
        }
        let (payout, resend, affiliate) = conn
            .in_transaction(async |conn| {
                // The commission run and a change of payout key hold this lock
                // while they write, so the totals, key and destination read
                // below are never half of one, and a key can't change between
                // this payout going pending and its transfer.
                conn.execute(
                    "SELECT pg_advisory_xact_lock($1, $2)",
                    &[&LOCK_NAMESPACE, &project_id],
                )
                .await?;
                let affiliate = load_affiliate(conn, project_id, request.affiliate_id).await?;
                if let Some(pending) = conn
                    .query_opt(
                        &format!(
                            "SELECT {PAYOUT_COLUMNS} FROM affiliate_payouts
                             WHERE affiliate_id = $1 AND status = 'pending'
                             ORDER BY id LIMIT 1"
                        ),
                        &[&affiliate.id],
                    )
                    .await?
                {
                    return Ok((payout_from_row(&pending), true, affiliate));
                }
                if affiliate.stripe_account_id.is_none() || !affiliate.payouts_enabled {
                    return Err(AuthError::Forbidden(NOT_ONBOARDED));
                }
                let totals = load_totals(conn, &[affiliate.id], Some(&affiliate.currency)).await?;
                let amount = totals.first().map_or(0, |totals| totals.payable);
                if amount <= 0 {
                    return Err(AuthError::InvalidRequest(NOTHING_AVAILABLE));
                }
                let fee = payout_fee(amount, &affiliate.currency);
                let row = conn
                    .query_one(
                        &format!(
                            "INSERT INTO affiliate_payouts (affiliate_id, amount, fee, currency, created_by)
                             VALUES ($1, $2, $3, $4, $5::text::uuid)
                             RETURNING {PAYOUT_COLUMNS}"
                        ),
                        &[&affiliate.id, &amount, &fee, &affiliate.currency, &user_id],
                    )
                    .await?;
                Ok((payout_from_row(&row), false, affiliate))
            })
            .await?;
        let stripe = StripeConnect::new(&server_context, &affiliate.secret);

        let Some(destination) = affiliate.stripe_account_id.as_deref() else {
            return Err(AuthError::Forbidden(NOT_ONBOARDED));
        };
        let already_sent = if resend {
            stripe
                .transfer_for_payout(payout.id)
                .await
                .map_err(|_| AuthError::Temporary(STRIPE_UNAVAILABLE))?
        } else {
            None
        };
        let outcome = match already_sent {
            Some(transfer_id) => Ok(transfer_id),
            None => {
                let minor_units = thousandths_to_minor_units(payout.amount, &payout.currency);
                stripe
                    .transfer(payout.id, minor_units, &payout.currency, destination)
                    .await
            }
        };
        let (status, transfer_id, error) = match outcome {
            Ok(transfer_id) => ("paid", Some(transfer_id), None),
            Err(StripeError::Refused(message)) => ("failed", None, Some(message)),
            Err(StripeError::Unavailable) => {
                return Err(AuthError::Temporary(STRIPE_UNAVAILABLE));
            }
        };
        // Only a payout still pending is settled here: another admin's resend
        // may have settled it while Stripe answered this one. A paid one's fee
        // is owed from the same statement, so neither is ever without the other.
        let description = fee_description(payout.amount, &payout.currency, &affiliate);
        let settled = conn
            .query_opt(
                &format!(
                    "WITH settled AS (
                        UPDATE affiliate_payouts
                        SET status = $2, stripe_transfer_id = $3, error_text = $4
                        WHERE id = $1 AND status = 'pending'
                        RETURNING *
                     ),
                     owed AS (
                        INSERT INTO affiliate_payout_fees
                            (account_id, payout_id, fee, currency, description)
                        SELECT pr.account_id, s.id, s.fee, s.currency, $5
                        FROM settled s
                        JOIN affiliates a ON a.id = s.affiliate_id
                        JOIN projects pr ON pr.id = a.project_id
                        WHERE s.status = 'paid' AND s.fee > 0
                     )
                     SELECT {PAYOUT_COLUMNS} FROM settled"
                ),
                &[&payout.id, &status, &transfer_id, &error, &description],
            )
            .await?;
        let row = match settled {
            Some(row) => row,
            None => {
                conn.query_one(
                    &format!("SELECT {PAYOUT_COLUMNS} FROM affiliate_payouts WHERE id = $1"),
                    &[&payout.id],
                )
                .await?
            }
        };
        let payout = payout_from_row(&row);
        // Best effort: the daily sweep bills any fee this misses.
        #[cfg(feature = "billing")]
        if payout.status == PayoutStatus::Paid
            && let Err(error) =
                crate::billing::affiliate_fees::bill_payout_fee(&server_context, payout.id).await
        {
            log::warn!(
                "could not bill the fee on affiliate payout {}: {error:?}",
                payout.id
            );
        }
        Ok(payout)
    })
}

struct PayableAffiliate {
    id: i32,
    ref_code: String,
    project_name: String,
    stripe_account_id: Option<String>,
    payouts_enabled: bool,
    secret: String,
    currency: String,
}

async fn load_affiliate(
    conn: &Connection,
    project_id: i32,
    affiliate_id: i32,
) -> Result<PayableAffiliate, AuthError> {
    let row = conn
        .query_opt(
            "SELECT a.stripe_account_id, a.payouts_enabled, p.encrypted_stripe_secret, p.currency,
                    a.ref, pr.name
             FROM affiliates a
             JOIN affiliate_programs p ON p.project_id = a.project_id
             JOIN projects pr ON pr.id = a.project_id
             WHERE a.id = $1 AND a.project_id = $2",
            &[&affiliate_id, &project_id],
        )
        .await?
        .ok_or(AuthError::NotFound(NO_SUCH_AFFILIATE))?;
    let secret = row
        .get::<_, Option<Vec<u8>>>(2)
        .as_deref()
        .and_then(crypto::decrypt)
        .and_then(|secret| String::from_utf8(secret).ok())
        .ok_or(AuthError::Forbidden(NO_PAYOUT_KEY))?;
    Ok(PayableAffiliate {
        id: affiliate_id,
        ref_code: row.get(4),
        project_name: row.get(5),
        stripe_account_id: row.get(0),
        payouts_enabled: row.get(1),
        secret,
        currency: row
            .get::<_, Option<String>>(3)
            .ok_or(AuthError::Forbidden(NO_PAYOUT_KEY))?,
    })
}

/// What the owner's RevScope bill says a payout's fee is for.
fn fee_description(amount: i64, currency: &str, affiliate: &PayableAffiliate) -> String {
    format!(
        "Affiliate payout fee: {} of {} paid to {} for {}",
        format_bps(PAYOUT_FEE_BPS),
        format_amount(amount, currency),
        affiliate.ref_code,
        affiliate.project_name
    )
}

/// Asks Stripe whether the affiliate's account takes transfers yet, and
/// remembers a yes.
pub(super) async fn refresh_payouts_enabled(
    conn: &Connection,
    stripe: &StripeConnect<'_>,
    affiliate_id: i32,
    account: &str,
) -> Result<bool, AuthError> {
    let enabled = match stripe.transfers_active(account).await {
        Ok(enabled) => enabled,
        // Unknown for now; the next look asks again.
        Err(StripeError::Refused(_) | StripeError::Unavailable) => return Ok(false),
    };
    if enabled {
        // Only for the account asked about: a new payout key may have cleared
        // it, and the affiliate's next account must be confirmed afresh.
        conn.execute(
            "UPDATE affiliates SET payouts_enabled = TRUE
             WHERE id = $1 AND stripe_account_id = $2",
            &[&affiliate_id, &account],
        )
        .await?;
    }
    Ok(enabled)
}
