-- Accounts that may use their dashboard without ever paying. Every other
-- account's is locked while it has no trial or subscription (see
-- dashboard_lock.rs). The free plan can't say this, since an account whose
-- subscription ended is on it too.
ALTER TABLE accounts ADD COLUMN IF NOT EXISTS free_access BOOLEAN NOT NULL DEFAULT FALSE;

-- The free plan closed to new accounts here, and those on it keep it. An
-- account that started an upgrade and never paid was moved off the free plan
-- without a record of it, so it can't be told from one that skipped its first
-- checkout, and both keep their access. One already on a trial doesn't get it.
--
-- An account with an active subscription gets it too. It has nearly always
-- paid, but the Stripe webhook used to drop an invoice that arrived before its
-- subscription, and without that payment the account would lock on cancelling.
-- One that is past due or cancelled may only ever have had a trial, so it's
-- judged by its recorded payments.
UPDATE accounts a
SET free_access = TRUE
FROM account_subscriptions sub
WHERE sub.account_id = a.id
  AND sub.ended_at IS NULL
  AND (
    sub.plan_type IN ('free', 'founder_friends')
    OR (sub.plan_type <> 'enterprise' AND (
        sub.subscription_status IS NULL
        OR sub.subscription_status IN ('incomplete', 'incomplete_expired', 'active')
    ))
  );
