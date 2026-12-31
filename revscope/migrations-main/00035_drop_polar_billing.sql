-- Stripe is the only provider that bills RevScope's own subscriptions, so the
-- Polar ids go. Projects' Polar integrations are unrelated and stay.
--
-- Nothing would follow a Polar subscription after this, so its account would
-- keep a paid plan while Polar kept charging. This refuses to run, leaving the
-- server already running in place, while an account's current period has one
-- that isn't over, or Polar may still be collecting for one that ended unpaid.
-- A period with a Stripe id too is refused whatever its status, which either
-- provider may have written last.

-- So no webhook can store a live status between the check and the drop.
LOCK TABLE account_orders, account_subscriptions IN ACCESS EXCLUSIVE MODE;

DO $$
DECLARE
    live TEXT;
BEGIN
    SELECT string_agg(account_id::text || ' (' || polar_subscription_id || ')', ', ')
    INTO live
    FROM account_subscriptions
    WHERE polar_subscription_id IS NOT NULL
      AND (
        stripe_subscription_id IS NOT NULL
        OR (ended_at IS NULL
            AND COALESCE(subscription_status, '') NOT IN ('canceled', 'incomplete_expired'))
        OR (ended_unpaid AND subscription_status = 'unpaid')
      );
    IF live IS NOT NULL THEN
        RAISE EXCEPTION 'accounts may still be billed through Polar: %. Revoke each subscription in Polar with immediate effect and wait for its webhook. For a period still listed after that: if it has a stripe_subscription_id, clear polar_subscription_id and set subscription_status to what Stripe reports; otherwise set subscription_status to canceled, and current_period_end to now if the period was not paid for.', live;
    END IF;
END $$;

DROP INDEX account_subscriptions_polar_subscription_id_idx;
DROP INDEX account_subscriptions_polar_customer_id_idx;

ALTER TABLE account_subscriptions
    DROP COLUMN polar_customer_id,
    DROP COLUMN polar_subscription_id;

-- Holds Stripe invoices too, and the Polar orders of past subscriptions.
ALTER TABLE account_orders RENAME COLUMN polar_order_id TO provider_order_id;
ALTER TABLE account_orders RENAME COLUMN polar_subscription_id TO provider_subscription_id;
