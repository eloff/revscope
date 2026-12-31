//! Which accounts can't see their data until they subscribe: those with no
//! trial or subscription that have never paid. They skipped checkout, or their
//! trial ended without a payment. Their visits are still recorded, and
//! settings, installation and billing stay open so they can subscribe.
//!
//! An account that has paid before keeps a limited dashboard after its
//! subscription ends, as do those with `accounts.free_access`: those made
//! by joining an affiliate program, and those from before the lock that were
//! free, paying, or had never finished checkout (see migration 00036).

use crate::auth::AuthError;
use crate::db::main::Connection;
use crate::plan_retention::RETENTION_STATUS_SQL;
use crate::projects::plan_includes_paid_features;

/// Whether the account aliased `a` has ever paid us, as SQL. A trial's first
/// invoice can be a paid $0. Stripe refunds leave the invoice `paid`, so someone
/// who subscribes and ends it the same day for a full refund still counts;
/// `refunded` is only on orders from before Stripe.
pub(crate) const HAS_PAID_SQL: &str = "EXISTS (
    SELECT 1 FROM account_orders o
    WHERE o.account_id = a.id
      AND o.paid
      AND o.total_amount_cents > 0
      AND o.status <> 'refunded'
)";

/// Whether an account with this plan and [`RETENTION_STATUS_SQL`] status is
/// locked. `open_unsubscribed` is whether it has free access or has paid.
pub(crate) fn is_locked(
    plan: &str,
    subscription_status: Option<&str>,
    open_unsubscribed: bool,
) -> bool {
    !open_unsubscribed && !plan_includes_paid_features(plan, subscription_status)
}

/// Refuses a locked account, for credentials that don't carry a session user,
/// whose `dashboard_locked` says the same.
pub(crate) async fn require_unlocked(conn: &Connection, account_id: &str) -> Result<(), AuthError> {
    let row = conn
        .query_opt(
            &format!(
                "SELECT sub.plan_type::text, {RETENTION_STATUS_SQL}, a.free_access OR {HAS_PAID_SQL}
                 FROM accounts a
                 INNER JOIN account_subscriptions sub
                    ON sub.account_id = a.id AND sub.ended_at IS NULL
                 WHERE a.id = $1::text::uuid"
            ),
            &[&account_id],
        )
        .await
        .map_err(AuthError::from)?
        .ok_or(AuthError::InvalidSession)?;
    if is_locked(row.get(0), row.get(1), row.get(2)) {
        return Err(AuthError::DashboardLocked);
    }
    Ok(())
}

#[cfg(all(test, not(feature = "self-hosted")))]
mod tests {
    use super::*;

    #[test]
    fn an_account_that_never_paid_is_locked_without_a_trial_or_subscription() {
        for status in [
            None,
            Some("incomplete"),
            Some("incomplete_expired"),
            Some("canceled"),
        ] {
            assert!(is_locked("starter", status, false), "{status:?}");
        }
        // Where an ended trial leaves an account.
        assert!(is_locked("free", None, false));
    }

    #[test]
    fn a_trial_a_subscription_and_an_unbilled_plan_are_open() {
        for status in ["trialing", "active", "past_due"] {
            assert!(!is_locked("growth", Some(status), false), "{status}");
        }
        assert!(!is_locked("enterprise", None, false));
        assert!(!is_locked("founder_friends", None, false));
    }

    #[test]
    fn free_access_or_a_past_payment_keeps_the_dashboard_open() {
        assert!(!is_locked("free", None, true));
        assert!(!is_locked("starter", None, true));
        assert!(!is_locked("starter", Some("canceled"), true));
    }
}
