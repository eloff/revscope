//! A program's settings, loaded and saved with the rest of the project's.

use revscope_api::affiliates::{AffiliateProgramInput, AffiliateProgramView, AffiliateTerms};

use crate::auth::AuthError;
use crate::crypto;
use crate::db::main::Connection;
use crate::server_context::ServerContext;

use super::stripe::{StripeConnect, StripeError};
use super::{LOCK_NAMESPACE, load_terms, signup_url, validate_terms};

const MAX_LANDING_URL_LEN: usize = 2048;
const INVALID_LANDING_URL: &str = "The landing page must be a full http or https URL.";
const NEEDS_LANDING_URL: &str =
    "Add the page affiliate links point to before turning the program on.";
const NEEDS_STRIPE: &str =
    "Add the secret key of the Stripe account that pays affiliates before turning the program on.";
const KEY_REFUSED: &str = "Stripe didn't accept that secret key.";
const STRIPE_UNAVAILABLE: &str = "Stripe didn't answer. Try saving again.";
const KEY_HAS_NO_CURRENCY: &str = "That Stripe account has no default currency to pay in.";
const CURRENCY_CHANGED: &str =
    "Commissions so far are in another currency, so the payout account must keep using it.";
const PAYOUT_PENDING: &str = "A payout is still being sent. Pay that affiliate out again to finish it before changing the payout account.";
const SELF_HOSTED: &str = "Affiliate programs need revscope.co, where affiliates sign up.";

/// The project's program, or its defaults if none was saved. `None` on a
/// self-hosted build.
pub(crate) async fn program_view(
    conn: &Connection,
    project_id: i32,
) -> Result<Option<AffiliateProgramView>, AuthError> {
    if cfg!(feature = "self-hosted") {
        return Ok(None);
    }
    let project_name: String = conn
        .query_one("SELECT name FROM projects WHERE id = $1", &[&project_id])
        .await?
        .get(0);
    let row = conn
        .query_opt(
            "SELECT enabled, landing_url, encrypted_stripe_secret, stripe_account_id, currency
             FROM affiliate_programs WHERE project_id = $1",
            &[&project_id],
        )
        .await?;
    let terms = load_terms(conn, project_id).await?;
    let signup_url = signup_url(&project_name);
    let Some(row) = row else {
        return Ok(Some(AffiliateProgramView {
            enabled: false,
            landing_url: None,
            terms,
            stripe_secret_masked: None,
            stripe_account_id: None,
            currency: None,
            signup_url,
        }));
    };
    Ok(Some(AffiliateProgramView {
        enabled: row.get(0),
        landing_url: row.get(1),
        terms,
        stripe_secret_masked: row
            .get::<_, Option<Vec<u8>>>(2)
            .as_deref()
            .and_then(crypto::mask_stored_secret),
        stripe_account_id: row.get(3),
        currency: row.get(4),
        signup_url,
    }))
}

/// A program that passed every check, for [`apply_program`].
pub(crate) struct PreparedProgram {
    enabled: bool,
    landing_url: Option<String>,
    terms: AffiliateTerms,
    key: KeyChange,
}

/// Checks the program, including asking Stripe whose account a new secret
/// key opens, so the settings save can refuse it before writing anything.
pub(crate) async fn prepare_program(
    server_context: &ServerContext,
    conn: &Connection,
    project_id: i32,
    input: AffiliateProgramInput,
) -> Result<PreparedProgram, AuthError> {
    if cfg!(feature = "self-hosted") {
        return Err(AuthError::Forbidden(SELF_HOSTED));
    }
    let terms = validate_terms(input.terms)?;
    let landing_url = input
        .landing_url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .map(validate_landing_url)
        .transpose()?;
    let key = match input.stripe_secret.as_deref().map(str::trim) {
        None => KeyChange::Keep,
        Some("") => KeyChange::Clear,
        Some(secret) => KeyChange::Replace(read_platform(server_context, secret).await?),
    };
    let has_key = match &key {
        KeyChange::Keep => conn
            .query_opt(
                "SELECT 1 FROM affiliate_programs
                 WHERE project_id = $1 AND encrypted_stripe_secret IS NOT NULL",
                &[&project_id],
            )
            .await?
            .is_some(),
        KeyChange::Clear => false,
        KeyChange::Replace(platform) => {
            check_key_change(conn, project_id, platform).await?;
            true
        }
    };
    if input.enabled && landing_url.is_none() {
        return Err(AuthError::InvalidRequest(NEEDS_LANDING_URL));
    }
    if input.enabled && !has_key {
        return Err(AuthError::InvalidRequest(NEEDS_STRIPE));
    }
    Ok(PreparedProgram {
        enabled: input.enabled,
        landing_url,
        terms,
        key,
    })
}

/// Saves a prepared program under the lock the commission run and payouts
/// take, so a new key's currency can't slip in between a run's reads and
/// writes.
pub(crate) async fn apply_program(
    conn: &Connection,
    project_id: i32,
    program: PreparedProgram,
) -> Result<(), AuthError> {
    let PreparedProgram {
        enabled,
        landing_url,
        terms,
        key,
    } = program;
    conn.in_transaction(async |conn| {
        conn.execute(
            "SELECT pg_advisory_xact_lock($1, $2)",
            &[&LOCK_NAMESPACE, &project_id],
        )
        .await?;
        conn.execute(
            "INSERT INTO affiliate_programs
                (project_id, enabled, enabled_at, landing_url, commission_window_days,
                 holdback_bps, holdback_days)
             VALUES ($1, $2, CASE WHEN $2 THEN NOW() END, $3, $4, $5, $6)
             ON CONFLICT (project_id) DO UPDATE SET
                enabled = EXCLUDED.enabled,
                enabled_at = CASE
                    WHEN EXCLUDED.enabled AND NOT affiliate_programs.enabled THEN NOW()
                    ELSE affiliate_programs.enabled_at
                END,
                landing_url = EXCLUDED.landing_url,
                commission_window_days = EXCLUDED.commission_window_days,
                holdback_bps = EXCLUDED.holdback_bps,
                holdback_days = EXCLUDED.holdback_days",
            &[
                &project_id,
                &enabled,
                &landing_url,
                &terms.commission_window_days,
                &terms.holdback_bps,
                &terms.holdback_days,
            ],
        )
        .await?;
        conn.execute(
            "DELETE FROM affiliate_commission_tiers WHERE project_id = $1",
            &[&project_id],
        )
        .await?;
        for tier in &terms.tiers {
            conn.execute(
                "INSERT INTO affiliate_commission_tiers (project_id, earned_from, rate_bps)
                 VALUES ($1, $2, $3)",
                &[&project_id, &tier.earned_from, &tier.rate_bps],
            )
            .await?;
        }
        match &key {
            KeyChange::Keep => {}
            KeyChange::Clear => {
                conn.execute(
                    "UPDATE affiliate_programs SET encrypted_stripe_secret = NULL
                     WHERE project_id = $1",
                    &[&project_id],
                )
                .await?;
            }
            KeyChange::Replace(platform) => replace_key(conn, project_id, platform).await?,
        }
        Ok(())
    })
    .await
}

enum KeyChange {
    Keep,
    Clear,
    Replace(Platform),
}

/// A new key and what Stripe said about its account.
struct Platform {
    secret: String,
    account_id: String,
    country: Option<String>,
    currency: String,
}

async fn read_platform(
    server_context: &ServerContext,
    secret: &str,
) -> Result<Platform, AuthError> {
    let account = StripeConnect::new(server_context, secret)
        .platform_account()
        .await
        .map_err(|error| match error {
            StripeError::Refused(_) => AuthError::InvalidRequest(KEY_REFUSED),
            StripeError::Unavailable => AuthError::Temporary(STRIPE_UNAVAILABLE),
        })?;
    let currency = account
        .default_currency
        .filter(|currency| currency.len() == 3)
        .ok_or(AuthError::InvalidRequest(KEY_HAS_NO_CURRENCY))?
        .to_ascii_uppercase();
    Ok(Platform {
        secret: secret.to_string(),
        account_id: account.id,
        country: account.country.map(|country| country.to_ascii_uppercase()),
        currency,
    })
}

/// Refuses a key whose account pays in another currency than commissions
/// already earned, or that moves to another account while a payout is
/// pending: its transfer, if it went out, is on the old account, where the
/// new key can't look for it, so resending could pay it twice. Answers
/// whether the key is to another account.
async fn check_key_change(
    conn: &Connection,
    project_id: i32,
    platform: &Platform,
) -> Result<bool, AuthError> {
    let earned_in_other_currency = conn
        .query_opt(
            "SELECT 1 FROM affiliate_commissions WHERE project_id = $1 AND currency <> $2 LIMIT 1",
            &[&project_id, &platform.currency],
        )
        .await?
        .is_some();
    if earned_in_other_currency {
        return Err(AuthError::Conflict(CURRENCY_CHANGED));
    }
    let previous_account: Option<String> = conn
        .query_opt(
            "SELECT stripe_account_id FROM affiliate_programs WHERE project_id = $1",
            &[&project_id],
        )
        .await?
        .and_then(|row| row.get(0));
    let other_account = previous_account.is_some_and(|previous| previous != platform.account_id);
    if other_account {
        let pending = conn
            .query_opt(
                "SELECT 1 FROM affiliate_payouts pa
                 JOIN affiliates a ON a.id = pa.affiliate_id
                 WHERE a.project_id = $1 AND pa.status = 'pending'
                 LIMIT 1",
                &[&project_id],
            )
            .await?
            .is_some();
        if pending {
            return Err(AuthError::Conflict(PAYOUT_PENDING));
        }
    }
    Ok(other_account)
}

/// Stores a new key, checked again under the lock. A key to another Stripe
/// account strands the affiliates' Express accounts on the old one, so they
/// set up payouts again.
async fn replace_key(
    conn: &Connection,
    project_id: i32,
    platform: &Platform,
) -> Result<(), AuthError> {
    let other_account = check_key_change(conn, project_id, platform).await?;
    conn.execute(
        "UPDATE affiliate_programs
         SET encrypted_stripe_secret = $2, stripe_account_id = $3, stripe_country = $4,
             currency = $5
         WHERE project_id = $1",
        &[
            &project_id,
            &crypto::encrypt(platform.secret.as_bytes()),
            &platform.account_id,
            &platform.country,
            &platform.currency,
        ],
    )
    .await?;
    if other_account {
        conn.execute(
            "UPDATE affiliates SET stripe_account_id = NULL, payouts_enabled = FALSE
             WHERE project_id = $1",
            &[&project_id],
        )
        .await?;
    }
    Ok(())
}

/// An absolute http(s) URL, since affiliates paste it as is.
fn validate_landing_url(value: &str) -> Result<String, AuthError> {
    let is_web_url = value.len() <= MAX_LANDING_URL_LEN
        && url::Url::parse(value)
            .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.host_str().is_some());
    if is_web_url {
        Ok(value.to_string())
    } else {
        Err(AuthError::InvalidRequest(INVALID_LANDING_URL))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_landing_page_is_a_full_web_url() {
        assert!(validate_landing_url("https://shop.example.com/?a=1").is_ok());
        assert!(validate_landing_url("shop.example.com").is_err());
        assert!(validate_landing_url("javascript:alert(1)").is_err());
        assert!(validate_landing_url("ftp://shop.example.com").is_err());
    }
}
