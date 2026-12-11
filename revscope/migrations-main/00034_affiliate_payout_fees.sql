-- RevScope's fee on a payout, in thousandths of its currency, worked out when
-- the payout is made. Only a paid payout's fee is owed.
ALTER TABLE affiliate_payouts ADD COLUMN IF NOT EXISTS fee BIGINT NOT NULL DEFAULT 0 CHECK (fee >= 0);

-- A fee the program's owner owes RevScope on top of a paid payout. Kept apart
-- from the payout, so deleting the project doesn't erase what its owner owes.
CREATE TABLE IF NOT EXISTS affiliate_payout_fees (
    id BIGSERIAL PRIMARY KEY,
    account_id UUID NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    payout_id BIGINT UNIQUE REFERENCES affiliate_payouts (id) ON DELETE SET NULL,
    -- Thousandths of currency.
    fee BIGINT NOT NULL CHECK (fee > 0),
    currency TEXT NOT NULL,
    -- What the owner's bill says it's for. Fixed, so a retry asks Stripe for
    -- exactly the same invoice item.
    description TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    -- The pending Stripe invoice item on the owner's customer; NULL while owed.
    -- A fee collected some other way is settled by hand by setting this to
    -- a note, such as 'collected by hand', and invoiced_at to when. Only ids
    -- Stripe gave (ii_...) are ever sent back to Stripe.
    invoice_item_id TEXT,
    -- When Stripe put that item on an invoice. Until then an item whose
    -- subscription won't invoice again is taken back, and the fee is owed.
    invoiced_at TIMESTAMPTZ,
    -- Items taken back so far, which keeps each new item's idempotency key
    -- apart from the last one's.
    takebacks INTEGER NOT NULL DEFAULT 0,
    CHECK (invoiced_at IS NULL OR invoice_item_id IS NOT NULL)
);

-- Fees owed, by owner: what billing and the admin page read.
CREATE INDEX IF NOT EXISTS affiliate_payout_fees_owed_idx
ON affiliate_payout_fees (account_id)
WHERE invoice_item_id IS NULL;

-- Fees on an item no invoice has taken yet, which the daily sweep checks.
CREATE INDEX IF NOT EXISTS affiliate_payout_fees_uninvoiced_idx
ON affiliate_payout_fees (id)
WHERE invoice_item_id IS NOT NULL AND invoiced_at IS NULL;
