//! Project integration credentials and project settings (timezone, custom domain).
//!
//! Backed by the main Postgres `integrations` and `project_settings` tables.
//! The whole settings page is loaded with one GET and persisted with one POST.
//! API keys and secrets are stored encrypted (see [`crate::crypto`]) and are
//! never returned to the client: only a masked preview (asterisks + last 6
//! characters) is exposed.

use std::sync::Arc;

use revscope_api::integrations;
pub(crate) use revscope_api::settings::{
    IntegrationInput, IntegrationView, SaveSettingsRequest, SettingsResponse,
};
use tokio_postgres::error::SqlState;
use tokio_postgres::types::ToSql;

use crate::auth::AuthError;
use crate::authorize::{AdminProject, OwnedProject};
use crate::crypto;
use crate::db::main::Connection;
use crate::db::{open_main_database_read, open_main_database_write};
use crate::projects::project_includes_custom_domain;
use crate::server_context::ServerContext;
use crate::timezone::{self, DEFAULT_TIMEZONE};
use crate::util::block_on;

const MAX_PAYMENT_SUCCESS_PATH_LEN: usize = 2048;
const MAX_CUSTOM_DOMAIN_LEN: usize = 253;
const CUSTOM_DOMAIN_PLAN: &str = "Custom domains need an active Starter or higher plan.";

pub(crate) fn get_settings(
    server_context: Arc<ServerContext>,
    project: &OwnedProject,
) -> Result<SettingsResponse, AuthError> {
    let project_key = project.key();

    block_on(async move {
        let conn = open_main_database_read(server_context).await?;
        let (timezone, custom_domain) = load_project_settings(&conn, project_key).await?;
        let custom_domain_included = project_includes_custom_domain(&conn, project_key).await?;
        let payment_success_path = load_payment_success_path(&conn, project_key).await?;
        let integrations = load_integrations(&conn, project_key).await?;
        let affiliate_program = crate::affiliates::program_view(&conn, project_key).await?;
        Ok(SettingsResponse {
            timezone,
            payment_success_path,
            custom_domain,
            custom_domain_included,
            integrations,
            affiliate_program,
        })
    })
}

pub(crate) fn save_settings(
    server_context: Arc<ServerContext>,
    project: &AdminProject,
    request: SaveSettingsRequest,
) -> Result<SettingsResponse, AuthError> {
    for integration in &request.integrations {
        validate_integration(integration)?;
    }
    // Each entry is saved over the last, which the sync check doesn't model.
    let mut types: Vec<&str> = request
        .integrations
        .iter()
        .map(|integration| integration.integration_type.as_str())
        .collect();
    types.sort_unstable();
    if types.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(AuthError::InvalidRequest(
            "each integration may appear only once",
        ));
    }
    let unconfirmed = crate::email_verification::require_verified(project.admin().user()).err();

    let timezone = timezone_to_save(request.timezone.as_deref());
    let payment_success_path = request
        .payment_success_path
        .as_ref()
        .map(|value| validate_payment_success_path(value.as_deref()))
        .transpose()?;
    let custom_domain = request
        .custom_domain
        .as_ref()
        .map(|value| validate_custom_domain(value.as_deref()))
        .transpose()?;

    let project_key = project.key();
    let timezone_saved = timezone.is_some();

    {
        let server_context = server_context.clone();
        block_on(async move {
            let conn = open_main_database_write(server_context.clone()).await?;
            if let Some(unconfirmed) = unconfirmed
                && starts_a_sync(&conn, project_key, &request.integrations).await?
            {
                return Err(unconfirmed);
            }
            // Before any write, so that a domain the plan refuses doesn't save half the form.
            let custom_domain = match custom_domain {
                Some(next) => {
                    let previous = load_custom_domain(&conn, project_key).await?;
                    let plan_allows = project_includes_custom_domain(&conn, project_key).await?;
                    // API clients can resend the domain unchanged, and one kept from
                    // before a downgrade mustn't block changes to other settings.
                    if !plan_allows && next.is_some() && next != previous {
                        return Err(AuthError::Forbidden(CUSTOM_DOMAIN_PLAN));
                    }
                    Some((next, previous, plan_allows))
                }
                None => None,
            };
            let affiliate_program = match request.affiliate_program {
                Some(program) => Some(
                    crate::affiliates::prepare_program(
                        &server_context,
                        &conn,
                        project_key,
                        program,
                    )
                    .await?,
                ),
                None => None,
            };
            if let Some(timezone) = timezone {
                conn.execute(
                    "INSERT INTO project_settings (project_id, timezone) VALUES ($1, $2)
                     ON CONFLICT (project_id) DO UPDATE SET timezone = EXCLUDED.timezone",
                    &[&project_key, &timezone],
                )
                .await
                .map_err(AuthError::from)?;
            }
            if let Some(payment_success_path) = payment_success_path {
                conn.execute(
                    "UPDATE projects SET payment_success_path = $2 WHERE id = $1",
                    &[&project_key, &payment_success_path],
                )
                .await
                .map_err(AuthError::from)?;
            }
            if let Some((custom_domain, previous, plan_allows)) = custom_domain {
                let account_id = load_account_id(&conn, project_key).await?;
                conn.execute(
                    "INSERT INTO project_settings (project_id, custom_domain) VALUES ($1, $2)
                     ON CONFLICT (project_id) DO UPDATE SET custom_domain = EXCLUDED.custom_domain",
                    &[&project_key, &custom_domain],
                )
                .await
                .map_err(map_custom_domain_error)?;
                crate::acme::apply_saved_custom_domain(
                    &server_context,
                    previous.as_deref(),
                    custom_domain.as_deref(),
                    plan_allows,
                    &account_id,
                );
            }
            for integration in &request.integrations {
                upsert_integration(&conn, project_key, integration).await?;
            }
            // Applying checks the key again under the program's lock, so a payout
            // or first commission landing since `prepare_program` can still refuse
            // it after the fields above were saved. That takes two clicks inside
            // one save, and saving again fixes it.
            if let Some(program) = affiliate_program {
                crate::affiliates::apply_program(&conn, project_key, program).await?;
            }
            Ok::<(), AuthError>(())
        })?;
    }

    if timezone_saved {
        // Bucket boundaries and the cached dashboard bodies built from them are
        // both derived from the old zone, so neither may outlive the save.
        timezone::invalidate(server_context.clone(), project_key);
        server_context.demo_overview_cache.clear();
    }

    get_settings(server_context, project)
}

async fn load_project_settings(
    conn: &Connection,
    project_id: i32,
) -> Result<(String, Option<String>), AuthError> {
    let row = conn
        .query_opt(
            "SELECT timezone, custom_domain FROM project_settings WHERE project_id = $1",
            &[&project_id],
        )
        .await
        .map_err(AuthError::from)?;
    Ok(row
        .map(|row| (row.get(0), row.get(1)))
        .unwrap_or_else(|| (DEFAULT_TIMEZONE.to_string(), None)))
}

async fn load_custom_domain(
    conn: &Connection,
    project_id: i32,
) -> Result<Option<String>, AuthError> {
    let row = conn
        .query_opt(
            "SELECT custom_domain FROM project_settings WHERE project_id = $1",
            &[&project_id],
        )
        .await
        .map_err(AuthError::from)?;
    Ok(row.and_then(|row| row.get(0)))
}

async fn load_account_id(conn: &Connection, project_id: i32) -> Result<String, AuthError> {
    let row = conn
        .query_one(
            "SELECT account_id::text FROM projects WHERE id = $1",
            &[&project_id],
        )
        .await
        .map_err(AuthError::from)?;
    Ok(row.get(0))
}

async fn load_payment_success_path(
    conn: &Connection,
    project_id: i32,
) -> Result<Option<String>, AuthError> {
    let row = conn
        .query_opt(
            "SELECT payment_success_path FROM projects WHERE id = $1",
            &[&project_id],
        )
        .await
        .map_err(AuthError::from)?;
    Ok(row.and_then(|row| row.get::<_, Option<String>>(0)))
}

pub(crate) async fn load_integrations(
    conn: &Connection,
    project_id: i32,
) -> Result<Vec<IntegrationView>, AuthError> {
    let params: [&(dyn ToSql + Sync); 1] = [&project_id];
    let rows = conn
        .query(
            "SELECT
                i.integration_type::text,
                i.external_account_id,
                i.encrypted_api_key,
                i.encrypted_secret,
                i.last_sync_success_at::text,
                latest.error_text,
                latest.started_at::text,
                finished.error_text
             FROM integrations i
             LEFT JOIN LATERAL (
                SELECT started_at, error_text
                FROM integration_syncs s
                WHERE s.integration_id = i.id
                  AND s.credentials_version = i.credentials_version
                ORDER BY s.started_at DESC
                LIMIT 1
             ) latest ON true
             -- A running sync has no outcome yet, and neither has one a crash left behind,
             -- so neither may hide the last error.
             LEFT JOIN LATERAL (
                SELECT error_text
                FROM integration_syncs s
                WHERE s.integration_id = i.id
                  AND s.credentials_version = i.credentials_version
                  AND s.completed_at IS NOT NULL
                ORDER BY s.started_at DESC
                LIMIT 1
             ) finished ON true
             WHERE i.project_id = $1
             ORDER BY i.integration_type",
            &params,
        )
        .await
        .map_err(AuthError::from)?;

    Ok(rows
        .iter()
        .map(|row| {
            let encrypted_api_key: Option<Vec<u8>> = row.get(2);
            let encrypted_secret: Option<Vec<u8>> = row.get(3);
            IntegrationView {
                integration_type: row.get(0),
                external_account_id: row.get(1),
                api_key_masked: encrypted_api_key
                    .as_deref()
                    .and_then(crypto::mask_stored_secret),
                secret_masked: encrypted_secret
                    .as_deref()
                    .and_then(crypto::mask_stored_secret),
                last_synced_at: row.get(4),
                last_sync_error: row.get(5),
                last_sync_attempted_at: row.get(6),
                last_finished_sync_error: row.get(7),
            }
        })
        .collect())
}

pub(crate) async fn upsert_integration(
    conn: &Connection,
    project_id: i32,
    input: &IntegrationInput,
) -> Result<(), AuthError> {
    conn.in_transaction(async |conn| {
        upsert_integration_in_transaction(conn, project_id, input).await
    })
    .await
}

async fn upsert_integration_in_transaction(
    conn: &Connection,
    project_id: i32,
    input: &IntegrationInput,
) -> Result<(), AuthError> {
    let integration_type = input.integration_type.as_str();
    let select_params: [&(dyn ToSql + Sync); 2] = [&project_id, &integration_type];
    let existing = conn
        .query_opt(
            "SELECT encrypted_api_key, encrypted_secret
             FROM integrations
             WHERE project_id = $1 AND integration_type = $2::text::integration_type
             FOR UPDATE",
            &select_params,
        )
        .await
        .map_err(AuthError::from)?;

    let (existing_api_key, existing_secret): (Option<Vec<u8>>, Option<Vec<u8>>) = match &existing {
        Some(row) => (row.get(0), row.get(1)),
        None => (None, None),
    };

    let credentials_changed = secret_changes(input.api_key.as_deref(), existing_api_key.as_deref())
        || secret_changes(input.secret.as_deref(), existing_secret.as_deref());
    let final_api_key = resolve_secret(input.api_key.as_deref(), existing_api_key);
    let final_secret = resolve_secret(input.secret.as_deref(), existing_secret);

    // Don't create an empty row for a never-configured integration.
    if existing.is_none() && final_api_key.is_none() && final_secret.is_none() {
        return Ok(());
    }

    let external_account_id = normalize_optional(input.external_account_id.as_deref());

    let insert_params: [&(dyn ToSql + Sync); 6] = [
        &project_id,
        &integration_type,
        &external_account_id,
        &final_api_key,
        &final_secret,
        &credentials_changed,
    ];
    // Pointing the integration at a different account invalidates the day-by-day
    // sync cursor, since the rows already stored describe the previous account.
    conn.execute(
        "INSERT INTO integrations
            (project_id, integration_type, external_account_id, encrypted_api_key, encrypted_secret)
         VALUES ($1, $2::text::integration_type, $3, $4, $5)
         ON CONFLICT (project_id, integration_type) DO UPDATE SET
            external_account_id = EXCLUDED.external_account_id,
            encrypted_api_key = EXCLUDED.encrypted_api_key,
            encrypted_secret = EXCLUDED.encrypted_secret,
            synced_through_date = CASE
                WHEN integrations.external_account_id
                     IS DISTINCT FROM EXCLUDED.external_account_id
                THEN NULL
                ELSE integrations.synced_through_date
            END,
            credentials_version = CASE
                WHEN $6::bool
                     OR integrations.external_account_id
                        IS DISTINCT FROM EXCLUDED.external_account_id
                THEN integrations.credentials_version + 1
                ELSE integrations.credentials_version
            END,
            -- What makes a sync due, cleared so a new credential or account is tried on the
            -- next pass, and a fix can be confirmed. Not for the same credential again, or
            -- a retry loop on a bad key would hammer the provider past the throttle.
            last_sync_completed_at = CASE
                WHEN $6::bool
                     OR integrations.external_account_id
                        IS DISTINCT FROM EXCLUDED.external_account_id
                THEN NULL
                ELSE integrations.last_sync_completed_at
            END,
            -- Reported as the last sync, and only an incremental sync reads it, which can't
            -- run until the new credential's first full sync sets it again.
            last_sync_success_at = CASE
                WHEN $6::bool
                     OR integrations.external_account_id
                        IS DISTINCT FROM EXCLUDED.external_account_id
                THEN NULL
                ELSE integrations.last_sync_success_at
            END,
            last_full_sync_success_at = CASE
                WHEN $6::bool
                     OR integrations.external_account_id
                        IS DISTINCT FROM EXCLUDED.external_account_id
                THEN NULL
                ELSE integrations.last_full_sync_success_at
            END",
        &insert_params,
    )
    .await
    .map_err(AuthError::from)?;
    Ok(())
}

/// Whether saving `input` changes the stored credential. Compared as plaintext, since
/// the same key encrypts differently every time.
fn secret_changes(input: Option<&str>, existing: Option<&[u8]>) -> bool {
    match input {
        None => false,
        Some("") => existing.is_some(),
        Some(value) => existing.and_then(crypto::decrypt).as_deref() != Some(value.as_bytes()),
    }
}

/// Resolves the credential to persist from the request value and the stored
/// value: `None` keeps the existing bytes, an empty string clears it, and any
/// other string is freshly encrypted.
fn resolve_secret(input: Option<&str>, existing: Option<Vec<u8>>) -> Option<Vec<u8>> {
    match input {
        None => existing,
        Some("") => None,
        Some(value) => Some(crypto::encrypt(value.as_bytes())),
    }
}

/// The zone to write, or `None` to leave the stored one alone.
///
/// Validation resolves the name against the IANA database, so what reaches the
/// column is always a zone the bucketing paths can use. An unresolvable name is
/// dropped rather than failing the save: the rest of the form is still valid, and
/// keeping a zone that buckets correctly beats rejecting the whole request over
/// one field. The response echoes the stored zone, so the form snaps back.
fn timezone_to_save(requested: Option<&str>) -> Option<String> {
    requested
        .and_then(timezone::validate)
        .map(|timezone| timezone.name().to_string())
}

fn normalize_optional(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// Whether saving `inputs` would start a sync against another service, decided
/// as [`upsert_integration`] decides it: the integration still has a credential
/// afterwards, and either a credential changed or it points at another
/// account. The form sends every integration on each save, so one that keeps,
/// resends or clears what's stored must not count.
async fn starts_a_sync(
    conn: &Connection,
    project_id: i32,
    inputs: &[IntegrationInput],
) -> Result<bool, AuthError> {
    for input in inputs {
        let stored = conn
            .query_opt(
                "SELECT encrypted_api_key, encrypted_secret, external_account_id
                 FROM integrations
                 WHERE project_id = $1 AND integration_type = $2::text::integration_type",
                &[&project_id, &input.integration_type],
            )
            .await
            .map_err(AuthError::from)?;
        let (api_key, secret, account): (Option<Vec<u8>>, Option<Vec<u8>>, Option<String>) =
            match &stored {
                Some(row) => (row.get(0), row.get(1), row.get(2)),
                None => (None, None, None),
            };
        let moved =
            stored.is_some() && account != normalize_optional(input.external_account_id.as_deref());
        let changed = moved
            || secret_changes(input.api_key.as_deref(), api_key.as_deref())
            || secret_changes(input.secret.as_deref(), secret.as_deref());
        let keeps_a_credential = resolve_secret(input.api_key.as_deref(), api_key).is_some()
            || resolve_secret(input.secret.as_deref(), secret).is_some();
        if changed && keeps_a_credential {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Runs before any write, because the integrations are saved one by one after
/// the other settings and a refusal partway would leave the form half applied.
fn validate_integration(input: &IntegrationInput) -> Result<(), AuthError> {
    if integrations::find(&input.integration_type).is_none() {
        return Err(AuthError::InvalidRequest("unknown integration type"));
    }
    if input.integration_type == integrations::SHOPIFY
        && let Some(domain) = normalize_optional(input.external_account_id.as_deref())
        && crate::integration::myshopify_host(&domain).is_none()
    {
        return Err(AuthError::InvalidRequest(
            crate::integration::INVALID_SHOP_DOMAIN,
        ));
    }
    Ok(())
}

fn validate_payment_success_path(value: Option<&str>) -> Result<Option<String>, AuthError> {
    let Some(path) = normalize_optional(value) else {
        return Ok(None);
    };
    if path.len() > MAX_PAYMENT_SUCCESS_PATH_LEN || !path.starts_with('/') {
        return Err(AuthError::InvalidRequest("invalid payment success path"));
    }
    Ok(Some(path))
}

fn validate_custom_domain(value: Option<&str>) -> Result<Option<String>, AuthError> {
    let Some(raw) = normalize_optional(value) else {
        return Ok(None);
    };
    let host =
        hostname_from_input(&raw).ok_or(AuthError::InvalidRequest("invalid custom domain"))?;
    if host.len() > MAX_CUSTOM_DOMAIN_LEN || !is_dns_hostname(&host) {
        return Err(AuthError::InvalidRequest("invalid custom domain"));
    }
    if crate::acme::is_revscope_hostname(&host) {
        return Err(AuthError::InvalidRequest(
            "custom domain cannot be a revscope.co hostname",
        ));
    }
    Ok(Some(host))
}

/// The lowercased hostname of a bare hostname or URL, or `None` if it has a
/// non-default port or, when bare, anything after the hostname.
pub(crate) fn hostname_from_input(value: &str) -> Option<String> {
    let host = if value.contains("://") || value.starts_with("//") {
        let parsed = if value.starts_with("//") {
            url::Url::parse(&format!("https:{value}"))
        } else {
            url::Url::parse(value)
        }
        .ok()?;
        if parsed.port().is_some() {
            return None;
        }
        parsed.host_str()?.to_string()
    } else if value.contains('/')
        || value.contains('?')
        || value.contains('#')
        || value.contains(':')
    {
        return None;
    } else {
        value.to_string()
    };
    Some(host.trim_end_matches('.').to_ascii_lowercase())
}

pub(crate) fn is_dns_hostname(host: &str) -> bool {
    if host.parse::<std::net::Ipv4Addr>().is_ok() {
        return false;
    }
    let labels: Vec<&str> = host.split('.').collect();
    labels.len() >= 2
        && labels.iter().all(|label| {
            let len = label.len();
            (1..=63).contains(&len)
                && label.as_bytes()[0].is_ascii_alphanumeric()
                && label.as_bytes()[len - 1].is_ascii_alphanumeric()
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

fn map_custom_domain_error(error: tokio_postgres::Error) -> AuthError {
    if error.code() == Some(&SqlState::UNIQUE_VIOLATION)
        && error
            .as_db_error()
            .and_then(tokio_postgres::error::DbError::constraint)
            == Some("project_settings_custom_domain_key")
    {
        return AuthError::Conflict("This domain is already used by another project.");
    }
    AuthError::from(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Returns the account id, for cleanup, and the project id.
    async fn insert_project(conn: &Connection, tag: &str) -> (String, i32) {
        let account_id = crate::test_utils::insert_test_account(conn, tag).await;
        let name = format!("p{}", account_id.replace('-', ""));
        let project_id = conn
            .query_one(
                "INSERT INTO projects (account_id, name) VALUES ($1::text::uuid, $2) RETURNING id",
                &[&account_id, &name],
            )
            .await
            .expect("insert project")
            .get(0);
        (account_id, project_id)
    }

    async fn save_stripe(conn: &Connection, project_id: i32, account: &str, key: Option<&str>) {
        let input = IntegrationInput {
            integration_type: "stripe".to_string(),
            external_account_id: Some(account.to_string()),
            api_key: key.map(str::to_string),
            secret: None,
        };
        upsert_integration(conn, project_id, &input)
            .await
            .expect("save integration");
    }

    async fn stripe_version(conn: &Connection, project_id: i32) -> (i32, i64) {
        let row = conn
            .query_one(
                "SELECT id, credentials_version FROM integrations
                 WHERE project_id = $1 AND integration_type = 'stripe'",
                &[&project_id],
            )
            .await
            .expect("load integration");
        (row.get(0), row.get(1))
    }

    #[tokio::test]
    async fn only_a_new_credential_or_account_bumps_the_credentials_version() {
        let (_server_context, conn) = crate::test_utils::main_test_db("credentials-version").await;
        let (account_id, project_id) = insert_project(&conn, "credentials_version").await;

        save_stripe(&conn, project_id, "acct_1", Some("sk_1")).await;
        let (_, created) = stripe_version(&conn, project_id).await;

        save_stripe(&conn, project_id, "acct_1", Some("sk_1")).await;
        save_stripe(&conn, project_id, "acct_1", None).await;
        assert_eq!(stripe_version(&conn, project_id).await.1, created);

        save_stripe(&conn, project_id, "acct_1", Some("sk_2")).await;
        assert_eq!(stripe_version(&conn, project_id).await.1, created + 1);

        save_stripe(&conn, project_id, "acct_2", None).await;
        assert_eq!(stripe_version(&conn, project_id).await.1, created + 2);

        conn.execute(
            "DELETE FROM accounts WHERE id = $1::text::uuid",
            &[&account_id],
        )
        .await
        .expect("delete account");
    }

    fn integration(integration_type: &str, account: Option<&str>) -> IntegrationInput {
        IntegrationInput {
            integration_type: integration_type.to_string(),
            external_account_id: account.map(str::to_string),
            api_key: None,
            secret: None,
        }
    }

    #[test]
    fn a_shopify_integration_needs_a_myshopify_domain() {
        for domain in [Some("a.myshopify.com"), Some("  "), None] {
            assert!(validate_integration(&integration(integrations::SHOPIFY, domain)).is_ok());
        }
        assert!(matches!(
            validate_integration(&integration(integrations::SHOPIFY, Some("evil.example"))),
            Err(AuthError::InvalidRequest(
                crate::integration::INVALID_SHOP_DOMAIN
            ))
        ));
    }

    #[test]
    fn other_integrations_keep_their_own_account_ids() {
        assert!(validate_integration(&integration("stripe", Some("acct_1"))).is_ok());
        assert!(validate_integration(&integration("nonsense", None)).is_err());
    }

    #[test]
    fn accepts_a_bare_hostname_and_lowercases_it() {
        assert_eq!(
            validate_custom_domain(Some("Assets.Example.COM")).unwrap(),
            Some("assets.example.com".to_string())
        );
    }

    #[test]
    fn accepts_a_url_and_keeps_only_the_hostname() {
        assert_eq!(
            validate_custom_domain(Some("https://assets.example.com/tracker/")).unwrap(),
            Some("assets.example.com".to_string())
        );
    }

    #[test]
    fn clears_an_empty_custom_domain() {
        assert_eq!(validate_custom_domain(Some("")).unwrap(), None);
        assert_eq!(validate_custom_domain(None).unwrap(), None);
    }

    #[test]
    fn rejects_revscope_hostnames() {
        assert!(validate_custom_domain(Some("eu1.revscope.co")).is_err());
        assert!(validate_custom_domain(Some("api.revscope.co")).is_err());
        assert!(validate_custom_domain(Some("assets.revscope.co")).is_err());
    }

    #[test]
    fn rejects_invalid_custom_domains() {
        assert!(validate_custom_domain(Some("localhost")).is_err());
        assert!(validate_custom_domain(Some("assets.example.com:443")).is_err());
        assert!(validate_custom_domain(Some("-bad.example.com")).is_err());
        assert!(validate_custom_domain(Some("127.0.0.1")).is_err());
    }

    #[test]
    fn saves_a_resolvable_timezone_and_keeps_the_stored_one_otherwise() {
        assert_eq!(
            timezone_to_save(Some(" America/Chicago ")).as_deref(),
            Some("America/Chicago")
        );
        // Well-formed but not a real zone: the old length-only check let this
        // through, leaving a name nothing could bucket with.
        assert_eq!(timezone_to_save(Some("America/Chigago")), None);
        assert_eq!(timezone_to_save(Some("")), None);
        assert_eq!(timezone_to_save(Some("UTC+2")), None);
        assert_eq!(timezone_to_save(None), None);
    }
}
