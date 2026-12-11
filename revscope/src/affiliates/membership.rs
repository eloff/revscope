//! An account's side of the programs it's an affiliate of: joining one,
//! seeing what it earned, and setting up payouts with the program's Stripe.

use std::sync::Arc;

use revscope_api::affiliates::{
    AffiliateAccountResponse, AffiliateMembership, AffiliatePayout, JoinProgramRequest,
    PayoutSetupRequest, PayoutSetupResponse, PublicAffiliateProgram, REF_PARAM,
};
#[cfg(not(feature = "self-hosted"))]
use revscope_api::auth::NewAccountRequest;
use tokio_postgres::error::SqlState;

use crate::auth::{AuthError, db_constraint};
use crate::authorize::{Account, AdminAccount};
use crate::crypto;
use crate::db::main::Connection;
use crate::db::{
    open_main_database_read, open_main_database_write, open_project_database_read_for,
};
use crate::server_context::ServerContext;
use crate::util::{block_on, web_base_url};

use super::payouts::refresh_payouts_enabled;
use super::stripe::{NewExpressAccount, StripeConnect, StripeError};
use super::{
    PROGRAM_NOT_FOUND, REF_IN_USE, REF_TAKEN, affiliate_link, load_recent_commissions,
    load_recent_payouts, load_terms, load_totals, rate_for, validate_ref,
};

const OWN_PROGRAM: &str = "You can't be an affiliate of your own program.";
const ALREADY_JOINED: &str = "This account is already an affiliate of that program.";
const NOT_A_MEMBER: &str = "You aren't an affiliate of that program.";
const NO_PAYOUT_ACCOUNT: &str =
    "This program can't pay affiliates yet. Ask its owner to set up payouts.";
const NEEDS_COUNTRY: &str = "Choose the country you'll be paid in.";
const STRIPE_REFUSED: &str =
    "Stripe couldn't set up payouts for this program. Ask its owner to check their Stripe account.";
const PAYOUT_KEY_CHANGED: &str = "The program just changed its payout account. Try again.";
const STRIPE_UNAVAILABLE: &str = "Stripe didn't answer. Try again in a moment.";

/// What a signup page shows about the program in its link.
pub(crate) fn public_affiliate_program(
    server_context: Arc<ServerContext>,
    project_name: &str,
) -> Result<PublicAffiliateProgram, AuthError> {
    block_on(async move {
        let conn = open_main_database_read(server_context).await?;
        let program = find_open_program(&conn, project_name).await?;
        Ok(PublicAffiliateProgram {
            project_name: project_name.to_string(),
            currency: program.currency,
            terms: load_terms(&conn, program.project_id).await?,
        })
    })
}

/// Checks the affiliate fields of a signup before anything is written. The
/// program and ref are checked against the database when the account joins.
#[cfg(not(feature = "self-hosted"))]
pub(crate) fn validate_signup_ref(account: &NewAccountRequest) -> Result<(), AuthError> {
    match (&account.affiliate_program, &account.affiliate_ref) {
        (None, None) => Ok(()),
        (Some(_), Some(ref_code)) => validate_ref(ref_code).map(|_| ()),
        _ => Err(AuthError::InvalidRequest(
            "An affiliate signup needs both the program and a ref.",
        )),
    }
}

/// Turns away a signup for a program that isn't open or a ref that's taken,
/// before the signup writes anything. [`join_program_at_signup`] still
/// catches a ref taken in between.
#[cfg(not(feature = "self-hosted"))]
pub(crate) async fn check_signup_ref(
    server_context: &Arc<ServerContext>,
    conn: &Connection,
    program: &str,
    ref_code: &str,
) -> Result<(), AuthError> {
    let program = find_open_program(conn, program).await?;
    if ref_seen_on_site(server_context, program.project_id, ref_code).await? {
        return Err(AuthError::Conflict(REF_IN_USE));
    }
    let taken = conn
        .query_opt(
            "SELECT 1 FROM affiliates WHERE project_id = $1 AND lower(ref) = lower($2)",
            &[&program.project_id, &ref_code],
        )
        .await?
        .is_some();
    if taken {
        Err(AuthError::Conflict(REF_TAKEN))
    } else {
        Ok(())
    }
}

/// Makes a just-created account an affiliate, as part of its signup.
#[cfg(not(feature = "self-hosted"))]
pub(crate) async fn join_program_at_signup(
    server_context: &Arc<ServerContext>,
    conn: &Connection,
    account_id: &str,
    program: &str,
    ref_code: &str,
) -> Result<(), AuthError> {
    insert_affiliate(
        server_context,
        conn,
        account_id,
        program,
        validate_ref(ref_code)?,
    )
    .await
}

/// Joins a program with an account that already exists.
pub(crate) fn join_program(
    server_context: Arc<ServerContext>,
    admin: &AdminAccount,
    request: JoinProgramRequest,
) -> Result<AffiliateAccountResponse, AuthError> {
    let ref_code = validate_ref(&request.ref_code)?.to_string();
    let account_id = admin.user().account_id.clone();
    {
        let server_context = server_context.clone();
        block_on(async move {
            let conn = open_main_database_write(server_context.clone()).await?;
            insert_affiliate(
                &server_context,
                &conn,
                &account_id,
                request.program.trim(),
                &ref_code,
            )
            .await
        })?;
    }
    affiliate_account(server_context, admin)
}

/// Every program the account is an affiliate of, with what it earned. Asks
/// Stripe about any payout account that couldn't take transfers yet, so
/// finishing onboarding shows on the next look.
pub(crate) fn affiliate_account(
    server_context: Arc<ServerContext>,
    account: &Account,
) -> Result<AffiliateAccountResponse, AuthError> {
    let account_id = account.user().account_id.clone();
    block_on(async move {
        let conn = open_main_database_write(server_context.clone()).await?;
        let rows = conn
            .query(
                "SELECT a.id, a.project_id, pr.name, a.ref, EXTRACT(EPOCH FROM a.joined_at)::bigint,
                        p.enabled, p.currency, p.landing_url, a.stripe_account_id,
                        a.payouts_enabled, p.encrypted_stripe_secret
                 FROM affiliates a
                 JOIN affiliate_programs p ON p.project_id = a.project_id
                 JOIN projects pr ON pr.id = a.project_id
                 WHERE a.account_id = $1::text::uuid
                 ORDER BY a.joined_at, a.id",
                &[&account_id],
            )
            .await?;
        let mut memberships = Vec::with_capacity(rows.len());
        for row in &rows {
            let affiliate_id: i32 = row.get(0);
            let project_id: i32 = row.get(1);
            let ref_code: String = row.get(3);
            let stripe_account_id: Option<String> = row.get(8);
            let mut payouts_enabled: bool = row.get(9);
            if let (Some(account), false, Some(secret)) = (
                &stripe_account_id,
                payouts_enabled,
                decrypt_secret(row.get(10)),
            ) {
                let stripe = StripeConnect::new(&server_context, &secret);
                payouts_enabled =
                    refresh_payouts_enabled(&conn, &stripe, affiliate_id, account).await?;
            }
            let terms = load_terms(&conn, project_id).await?;
            let currency: Option<String> = row.get(6);
            let totals = load_totals(&conn, &[affiliate_id], currency.as_deref())
                .await?
                .pop()
                .unwrap_or_default();
            memberships.push(AffiliateMembership {
                project_id: project_id.to_string(),
                project_name: row.get(2),
                link: row
                    .get::<_, Option<&str>>(7)
                    .map(|landing_url| affiliate_link(landing_url, &ref_code)),
                ref_code,
                joined_at: row.get(4),
                program_enabled: row.get(5),
                currency,
                rate_bps: rate_for(&terms.tiers, totals.earned),
                terms,
                totals,
                payout_account_created: stripe_account_id.is_some(),
                payouts_enabled,
                commissions: load_recent_commissions(&conn, &[affiliate_id]).await?,
                // RevScope's fee is the owner's to pay, not the affiliate's to see.
                payouts: load_recent_payouts(&conn, &[affiliate_id])
                    .await?
                    .into_iter()
                    .map(|payout| AffiliatePayout {
                        fee: None,
                        ..payout
                    })
                    .collect(),
            });
        }
        Ok(AffiliateAccountResponse { memberships })
    })
}

/// The Stripe page where the affiliate enters what payouts need, creating
/// their Express account on the program's Stripe the first time.
pub(crate) fn payout_setup(
    server_context: Arc<ServerContext>,
    admin: &AdminAccount,
    request: PayoutSetupRequest,
) -> Result<PayoutSetupResponse, AuthError> {
    crate::email_verification::require_verified(admin.user())?;
    let project_id: i32 = request
        .project_id
        .parse()
        .map_err(|_| AuthError::NotFound(NOT_A_MEMBER))?;
    let account_id = admin.user().account_id.clone();
    let email = admin.user().email.clone();
    block_on(async move {
        let conn = open_main_database_write(server_context.clone()).await?;
        let row = conn
            .query_opt(
                "SELECT a.id, a.stripe_account_id, p.encrypted_stripe_secret, p.stripe_country,
                        p.stripe_account_id
                 FROM affiliates a
                 JOIN affiliate_programs p ON p.project_id = a.project_id
                 WHERE a.account_id = $1::text::uuid AND a.project_id = $2",
                &[&account_id, &project_id],
            )
            .await?
            .ok_or(AuthError::NotFound(NOT_A_MEMBER))?;
        let affiliate_id: i32 = row.get(0);
        let secret = decrypt_secret(row.get(2)).ok_or(AuthError::Forbidden(NO_PAYOUT_ACCOUNT))?;
        let stripe = StripeConnect::new(&server_context, &secret);
        let stripe_account = match row.get::<_, Option<String>>(1) {
            Some(account) => account,
            None => {
                let country = request
                    .country
                    .as_deref()
                    .map(str::trim)
                    .filter(|country| {
                        country.len() == 2 && country.bytes().all(|byte| byte.is_ascii_alphabetic())
                    })
                    .ok_or(AuthError::InvalidRequest(NEEDS_COUNTRY))?
                    .to_ascii_uppercase();
                let platform_country: Option<String> = row.get(3);
                let created = stripe
                    .create_express_account(&NewExpressAccount {
                        email: &email,
                        country: &country,
                        cross_border: platform_country.is_some_and(|platform| platform != country),
                        affiliate_id,
                    })
                    .await
                    .map_err(stripe_error)?;
                // Two tabs may both have created one; the first saved is kept.
                // Saved only while the key it was created with is the
                // program's, since a new key's account can't reach it.
                let platform: Option<String> = row.get(4);
                conn.query_opt(
                    "UPDATE affiliates a SET stripe_account_id = COALESCE(a.stripe_account_id, $2)
                     FROM affiliate_programs p
                     WHERE a.id = $1 AND p.project_id = a.project_id
                       AND p.stripe_account_id IS NOT DISTINCT FROM $3
                     RETURNING a.stripe_account_id",
                    &[&affiliate_id, &created, &platform],
                )
                .await?
                .ok_or(AuthError::Temporary(PAYOUT_KEY_CHANGED))?
                .get(0)
            }
        };
        let page = format!("{}/affiliate", web_base_url());
        let url = stripe
            .onboarding_link(
                &stripe_account,
                &format!("{page}?payouts=retry&project={project_id}"),
                &format!("{page}?payouts=done"),
            )
            .await
            .map_err(stripe_error)?;
        Ok(PayoutSetupResponse { url })
    })
}

fn stripe_error(error: StripeError) -> AuthError {
    match error {
        StripeError::Refused(message) => {
            log::warn!("stripe refused an affiliate payout setup: {message}");
            AuthError::Forbidden(STRIPE_REFUSED)
        }
        StripeError::Unavailable => AuthError::Temporary(STRIPE_UNAVAILABLE),
    }
}

fn decrypt_secret(stored: Option<Vec<u8>>) -> Option<String> {
    crypto::decrypt(&stored?).and_then(|secret| String::from_utf8(secret).ok())
}

/// Whether the project's sessions already carry `ref_code` in any case, as
/// a campaign's `?ref=producthunt` would. Its sales couldn't be told apart
/// from the affiliate's.
async fn ref_seen_on_site(
    server_context: &Arc<ServerContext>,
    project_id: i32,
    ref_code: &str,
) -> Result<bool, AuthError> {
    let Some(project) = crate::projects::fetch_project(server_context.clone(), project_id).await?
    else {
        return Ok(false);
    };
    let conn = open_project_database_read_for(server_context, &project)?;
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM metadata WHERE key = ?1 AND value = ?2 COLLATE NOCASE)",
        rusqlite::params![REF_PARAM, ref_code],
        |row| row.get::<_, bool>(0),
    )
    .map_err(|error| AuthError::Db(error.to_string()))
}

struct OpenProgram {
    project_id: i32,
    account_id: String,
    currency: Option<String>,
}

async fn find_open_program(
    conn: &Connection,
    project_name: &str,
) -> Result<OpenProgram, AuthError> {
    let row = conn
        .query_opt(
            "SELECT p.project_id, pr.account_id::text, p.currency
             FROM affiliate_programs p
             JOIN projects pr ON pr.id = p.project_id
             WHERE pr.name = $1 AND p.enabled",
            &[&project_name],
        )
        .await?
        .ok_or(AuthError::NotFound(PROGRAM_NOT_FOUND))?;
    Ok(OpenProgram {
        project_id: row.get(0),
        account_id: row.get(1),
        currency: row.get(2),
    })
}

async fn insert_affiliate(
    server_context: &Arc<ServerContext>,
    conn: &Connection,
    account_id: &str,
    program: &str,
    ref_code: &str,
) -> Result<(), AuthError> {
    let program = find_open_program(conn, program).await?;
    if program.account_id == account_id {
        return Err(AuthError::Forbidden(OWN_PROGRAM));
    }
    if ref_seen_on_site(server_context, program.project_id, ref_code).await? {
        return Err(AuthError::Conflict(REF_IN_USE));
    }
    conn.execute(
        "INSERT INTO affiliates (project_id, account_id, ref) VALUES ($1, $2::text::uuid, $3)",
        &[&program.project_id, &account_id, &ref_code],
    )
    .await
    .map_err(|error| {
        if error.code() == Some(&SqlState::UNIQUE_VIOLATION) {
            match db_constraint(&error) {
                Some("affiliates_project_ref_idx") => return AuthError::Conflict(REF_TAKEN),
                Some("affiliates_project_id_account_id_key") => {
                    return AuthError::Conflict(ALREADY_JOINED);
                }
                _ => {}
            }
        }
        error.into()
    })?;
    Ok(())
}
