-- A project's affiliate program, set up in its settings' Affiliates tab.
CREATE TABLE IF NOT EXISTS affiliate_programs (
    project_id INTEGER PRIMARY KEY REFERENCES projects (id) ON DELETE CASCADE,
    enabled BOOLEAN NOT NULL DEFAULT FALSE,
    -- When it was last turned on. Only visits since then bind customers, so
    -- reopening a program never pays for ones who arrived while it was closed.
    enabled_at TIMESTAMPTZ,
    -- The page affiliate links point at; each affiliate's adds ?ref=.
    landing_url TEXT,
    -- Days a referred customer's purchases earn commission, from their first
    -- referred purchase. NULL: for as long as they buy.
    commission_window_days INTEGER CHECK (commission_window_days > 0),
    -- Share of each commission held back for refunds and chargebacks.
    holdback_bps INTEGER NOT NULL CHECK (holdback_bps BETWEEN 0 AND 10000),
    holdback_days INTEGER NOT NULL CHECK (holdback_days >= 0),
    -- Secret key of the Stripe account that pays affiliates, which is a Connect
    -- platform and not one of the project's integrations. Encrypted like those.
    encrypted_stripe_secret BYTEA,
    -- Read from Stripe when the key is saved.
    stripe_account_id TEXT,
    stripe_country TEXT,
    -- Uppercase ISO 4217. Commissions are earned and paid in it.
    currency TEXT
);

-- The rate an affiliate earns once their commissions so far reach earned_from.
CREATE TABLE IF NOT EXISTS affiliate_commission_tiers (
    project_id INTEGER NOT NULL REFERENCES affiliate_programs (project_id) ON DELETE CASCADE,
    -- Thousandths of the program's currency.
    earned_from BIGINT NOT NULL CHECK (earned_from >= 0),
    rate_bps INTEGER NOT NULL CHECK (rate_bps BETWEEN 0 AND 10000),
    PRIMARY KEY (project_id, earned_from)
);

-- An account's membership of a program.
CREATE TABLE IF NOT EXISTS affiliates (
    id SERIAL PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES affiliate_programs (project_id) ON DELETE CASCADE,
    -- NULL once the affiliate's account is deleted, which keeps what they
    -- earned and were paid in the owner's records, and their ref taken.
    account_id UUID REFERENCES accounts (id) ON DELETE SET NULL,
    -- Matched exactly against a landing's ref.
    ref TEXT NOT NULL CHECK (ref ~ '^[A-Za-z0-9_-]{3,40}$'),
    joined_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    -- The affiliate's Express account on the program's Stripe account.
    stripe_account_id TEXT,
    payouts_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    UNIQUE (project_id, account_id)
);

-- Refs differing only in case would be told apart by the exact match but not
-- by the people sharing them.
CREATE UNIQUE INDEX IF NOT EXISTS affiliates_project_ref_idx ON affiliates (project_id, lower(ref));

CREATE INDEX IF NOT EXISTS affiliates_account_idx ON affiliates (account_id);

-- The affiliate each customer is bound to by their first referred purchase.
CREATE TABLE IF NOT EXISTS affiliate_customers (
    project_id INTEGER NOT NULL REFERENCES affiliate_programs (project_id) ON DELETE CASCADE,
    -- provider:customer id, or email:address when the provider gave no id.
    customer_key TEXT NOT NULL,
    affiliate_id INTEGER NOT NULL REFERENCES affiliates (id) ON DELETE CASCADE,
    referred_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (project_id, customer_key)
);

CREATE INDEX IF NOT EXISTS affiliate_customers_affiliate_idx ON affiliate_customers (affiliate_id);

-- A purchase that earned commission, or a refund or chargeback that reversed
-- some. Written once: later changes to a program's terms don't rewrite them.
CREATE TABLE IF NOT EXISTS affiliate_commissions (
    id BIGSERIAL PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES affiliate_programs (project_id) ON DELETE CASCADE,
    affiliate_id INTEGER NOT NULL REFERENCES affiliates (id) ON DELETE CASCADE,
    provider TEXT NOT NULL,
    provider_payment_id TEXT NOT NULL,
    payment_type TEXT NOT NULL,
    -- The purchase a refund or chargeback reverses; NULL for purchases.
    reverses_payment_id TEXT,
    paid_at TIMESTAMPTZ NOT NULL,
    -- Thousandths of currency, negative for refunds and chargebacks.
    sale_amount BIGINT NOT NULL,
    rate_bps INTEGER NOT NULL,
    commission BIGINT NOT NULL,
    -- The part of commission that can't be paid out before releases_at.
    held BIGINT NOT NULL CHECK (held >= 0),
    releases_at TIMESTAMPTZ NOT NULL,
    currency TEXT NOT NULL,
    UNIQUE (project_id, provider, provider_payment_id)
);

CREATE INDEX IF NOT EXISTS affiliate_commissions_affiliate_idx
ON affiliate_commissions (affiliate_id, paid_at);

CREATE INDEX IF NOT EXISTS affiliate_commissions_reverses_idx
ON affiliate_commissions (project_id, provider, reverses_payment_id)
WHERE reverses_payment_id IS NOT NULL;

-- A referred customer's purchase that earned nothing because the program was
-- off or the purchase fell outside the customer's window. Recorded so that
-- turning the program back on or lengthening the window never pays for it.
CREATE TABLE IF NOT EXISTS affiliate_skipped_purchases (
    project_id INTEGER NOT NULL REFERENCES affiliate_programs (project_id) ON DELETE CASCADE,
    provider TEXT NOT NULL,
    provider_payment_id TEXT NOT NULL,
    PRIMARY KEY (project_id, provider, provider_payment_id)
);

-- A Stripe transfer to an affiliate. A pending one counts as paid, so a payout
-- whose answer was lost is resent with the same idempotency key, never doubled.
CREATE TABLE IF NOT EXISTS affiliate_payouts (
    id BIGSERIAL PRIMARY KEY,
    affiliate_id INTEGER NOT NULL REFERENCES affiliates (id) ON DELETE CASCADE,
    -- Thousandths of currency.
    amount BIGINT NOT NULL CHECK (amount > 0),
    currency TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'paid', 'failed')),
    stripe_transfer_id TEXT,
    error_text TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by UUID REFERENCES users (id) ON DELETE SET NULL
);

CREATE INDEX IF NOT EXISTS affiliate_payouts_affiliate_idx ON affiliate_payouts (affiliate_id, created_at);
