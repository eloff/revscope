//! Records commissions from a project's payments.
//!
//! Each run walks the project's successful payments since its first affiliate
//! joined and records the ones not recorded yet that earn or reverse a
//! commission. A referred customer's purchase made while the program was off,
//! or outside their window, is recorded as skipped. Any other payment that
//! earns nothing is left unrecorded and looked at again next run, since its
//! attribution or its customer's binding may still arrive. Nothing recorded
//! is rewritten, so changing a program's terms, or turning it back on, only
//! changes what later payments earn. That includes a refund Stripe later
//! marks failed, which is rare enough that its reversal is left to stand.

use std::sync::Arc;
use std::time::Duration;

use fxhash::FxHashMap;
use log::info;
use revscope_api::affiliates::{CommissionTier, REF_PARAM};
use rusqlite::params;

use crate::auth::AuthError;
use crate::db::main::Connection;
use crate::db::{open_main_database_write, open_project_database_read_for};
use crate::sentry_report::report_error;
use crate::server_context::ServerContext;
use crate::util::NANOS_PER_SECOND;

use super::{LOCK_NAMESPACE, load_tiers, rate_for, share};

const RUN_INTERVAL: Duration = Duration::from_secs(5 * 60);
const SECONDS_PER_DAY: i64 = 24 * 60 * 60;

pub fn start_affiliate_commission_task(server_context: Arc<ServerContext>) {
    crate::task::spawn(server_context.clone(), async move {
        loop {
            if let Err(error) = record_affiliate_commissions(server_context.clone()).await {
                report_error!(
                    "affiliates.commissions",
                    "recording affiliate commissions failed: {error:?}"
                );
            }
            if crate::integration::sleep_or_shutdown(&server_context, RUN_INTERVAL).await {
                break;
            }
        }
    });
}

/// Records one project's new commissions, answering how many. Public so the
/// integration tests can run it without waiting for the task, and without
/// touching other tests' projects.
#[doc(hidden)]
pub async fn record_project_affiliate_commissions(
    server_context: Arc<ServerContext>,
    project_id: i32,
) -> Result<usize, String> {
    record_project_commissions(server_context, project_id)
        .await
        .map_err(|error| format!("{error:?}"))
}

/// Records new commissions for every program with affiliates.
async fn record_affiliate_commissions(server_context: Arc<ServerContext>) -> Result<(), String> {
    let project_ids: Vec<i32> = {
        let conn = open_main_database_write(server_context.clone())
            .await
            .map_err(|error| error.to_string())?;
        conn.query(
            "SELECT DISTINCT a.project_id
             FROM affiliates a
             JOIN affiliate_programs p ON p.project_id = a.project_id
             WHERE p.currency IS NOT NULL",
            &[],
        )
        .await
        .map_err(|error| error.to_string())?
        .iter()
        .map(|row| row.get(0))
        .collect()
    };
    let mut failures = Vec::new();
    for project_id in project_ids {
        match record_project_commissions(server_context.clone(), project_id).await {
            Ok(0) => {}
            Ok(recorded) => {
                info!("recorded {recorded} affiliate commissions for project {project_id}");
            }
            Err(error) => failures.push(format!("project {project_id}: {error:?}")),
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

/// The program's terms as they stand for this run.
struct Program {
    /// When off, purchases earn nothing, but refunds still reverse what
    /// earlier ones earned.
    enabled: bool,
    /// When it was last turned on, in unix seconds.
    opened_at: Option<i64>,
    currency: String,
    window_seconds: Option<i64>,
    holdback_bps: i32,
    holdback_seconds: i64,
    tiers: Vec<CommissionTier>,
}

struct Affiliate {
    id: i32,
    joined_at: i64,
}

struct Binding {
    affiliate_id: i32,
    referred_at: i64,
}

/// What a recorded purchase earned, for reversing it.
struct Earned {
    affiliate_id: i32,
    /// In the program's currency.
    sale_amount: i64,
    rate_bps: i32,
    commission: i64,
    /// Reversals recorded so far, negative.
    reversed: i64,
}

/// A successful payment, as the project database has it.
struct Payment {
    provider: String,
    provider_payment_id: String,
    payment_type: String,
    paid_at: i64,
    amount: i64,
    currency: String,
    settlement_amount: Option<i64>,
    settlement_currency: Option<String>,
    customer_id: Option<String>,
    customer_email: Option<String>,
    parent_provider_payment_id: Option<String>,
    /// The `ref` of its attributed session, preferring the session that first
    /// brought the customer over the one that paid. It's the session's latest
    /// `ref` metadata, so a later page with another `?ref=`, or the site's own
    /// script setting one, replaces the one it landed with.
    ref_code: Option<String>,
    /// When the session carrying `ref_code` started, in unix seconds.
    ref_session_started_at: Option<i64>,
}

impl Payment {
    fn key(&self) -> (String, String) {
        (self.provider.clone(), self.provider_payment_id.clone())
    }

    /// Who paid, so later purchases by the same customer find their binding.
    /// A payment naming neither an id nor an email binds only itself.
    fn customer_key(&self) -> String {
        if let Some(id) = self.customer_id.as_deref().filter(|id| !id.is_empty()) {
            return format!("{}:{id}", self.provider);
        }
        if let Some(email) = self
            .customer_email
            .as_deref()
            .filter(|email| !email.is_empty())
        {
            return format!("email:{}", email.trim().to_lowercase());
        }
        format!("payment:{}:{}", self.provider, self.provider_payment_id)
    }

    /// The amount in the program's currency: what was charged when that's
    /// the currency, else what settled when that is, else nothing, since
    /// there's no rate to convert at.
    fn amount_in(&self, currency: &str) -> Option<i64> {
        if self.currency.eq_ignore_ascii_case(currency) {
            return Some(self.amount);
        }
        match (&self.settlement_currency, self.settlement_amount) {
            (Some(settled), Some(amount)) if settled.eq_ignore_ascii_case(currency) => Some(amount),
            _ => None,
        }
    }

    fn is_reversal(&self) -> bool {
        self.amount < 0
    }
}

struct NewCommission {
    affiliate_id: i32,
    provider: String,
    provider_payment_id: String,
    payment_type: String,
    reverses_payment_id: Option<String>,
    paid_at: i64,
    sale_amount: i64,
    rate_bps: i32,
    commission: i64,
    held: i64,
    releases_at: i64,
}

struct NewBinding {
    customer_key: String,
    affiliate_id: i32,
    referred_at: i64,
}

/// Records the project's new commissions and answers how many. Reads the
/// payments first, then holds a lock on the project while it works out and
/// writes what they earned, so a payout sees all of a run or none of it.
///
/// Every run reads all payments since the first affiliate joined, which is
/// cheap next to an integration sync at the sizes projects have today. A
/// cursor would have to cope with attribution arriving after a payment.
async fn record_project_commissions(
    server_context: Arc<ServerContext>,
    project_id: i32,
) -> Result<usize, AuthError> {
    let conn = open_main_database_write(server_context.clone()).await?;
    let Some(since) = conn
        .query_one(
            "SELECT EXTRACT(EPOCH FROM MIN(joined_at))::bigint FROM affiliates
             WHERE project_id = $1",
            &[&project_id],
        )
        .await?
        .get::<_, Option<i64>>(0)
    else {
        return Ok(0);
    };
    let Some(project) = crate::projects::fetch_project(server_context.clone(), project_id).await?
    else {
        return Ok(0);
    };
    let payments = {
        let project_conn = open_project_database_read_for(&server_context, &project)?;
        load_payments(&project_conn, since).map_err(|error| AuthError::Db(error.to_string()))?
    };
    let by_key: FxHashMap<(String, String), &Payment> = payments
        .iter()
        .map(|payment| (payment.key(), payment))
        .collect();
    conn.in_transaction(async |conn| {
        conn.execute(
            "SELECT pg_advisory_xact_lock($1, $2)",
            &[&LOCK_NAMESPACE, &project_id],
        )
        .await?;
        let Some(program) = load_program(conn, project_id).await? else {
            return Ok(0);
        };
        // One who joined after `since` was read joined later than it, so the
        // payments that could earn them were read too, or come next run.
        let affiliates = load_affiliates(conn, project_id).await?;
        let mut state = State {
            bindings: load_bindings(conn, project_id).await?,
            earned: load_earned(conn, project_id).await?,
            recorded: load_recorded(conn, project_id).await?,
            new_commissions: Vec::new(),
            new_bindings: Vec::new(),
            new_skips: Vec::new(),
        };
        for payment in &payments {
            state.consider(&program, &affiliates, payment, &by_key);
        }
        insert(conn, project_id, &program.currency, &state).await?;
        Ok(state.new_commissions.len())
    })
    .await
}

struct State {
    bindings: FxHashMap<String, Binding>,
    /// Each affiliate's commissions so far, for their tier.
    earned: FxHashMap<i32, i64>,
    /// Every payment recorded so far, with what the purchases earned.
    recorded: FxHashMap<(String, String), Option<Earned>>,
    new_commissions: Vec<NewCommission>,
    new_bindings: Vec<NewBinding>,
    new_skips: Vec<(String, String)>,
}

impl State {
    fn consider(
        &mut self,
        program: &Program,
        affiliates: &FxHashMap<String, Affiliate>,
        payment: &Payment,
        payments: &FxHashMap<(String, String), &Payment>,
    ) {
        if self.recorded.contains_key(&payment.key()) {
            return;
        }
        if payment.is_reversal() {
            self.reverse(payment, &program.currency, payments);
            return;
        }
        let Some(sale_amount) = payment.amount_in(&program.currency) else {
            return;
        };
        if sale_amount > 0 {
            self.earn(program, affiliates, payment, sale_amount);
        }
    }

    fn earn(
        &mut self,
        program: &Program,
        affiliates: &FxHashMap<String, Affiliate>,
        payment: &Payment,
        sale_amount: i64,
    ) {
        let customer_key = payment.customer_key();
        let affiliate_id = match self.bindings.get(&customer_key) {
            Some(binding) => {
                let in_window = payment.paid_at >= binding.referred_at
                    && program
                        .window_seconds
                        .is_none_or(|window| payment.paid_at < binding.referred_at + window);
                // An affiliate whose account was deleted earns nothing more.
                let active = affiliates
                    .values()
                    .any(|affiliate| affiliate.id == binding.affiliate_id);
                if !in_window || !active {
                    self.skip(payment);
                    return;
                }
                binding.affiliate_id
            }
            None => {
                // Exact, as the ref was typed when the affiliate signed up.
                let Some(affiliate) = payment
                    .ref_code
                    .as_deref()
                    .and_then(|ref_code| affiliates.get(ref_code))
                    // A visit from before they joined came from someone else's
                    // link, such as a campaign that used the ref first.
                    .filter(|affiliate| {
                        payment
                            .ref_session_started_at
                            .is_some_and(|started| started >= affiliate.joined_at)
                    })
                else {
                    return;
                };
                // A closed program binds nobody, and neither does a visit from
                // before it last opened, which a renewal's attribution carries
                // forward, so reopening never pays for customers who arrived
                // while it was closed.
                let opened_after_visit = program.opened_at.is_none_or(|opened| {
                    payment
                        .ref_session_started_at
                        .is_none_or(|started| started < opened)
                });
                if !program.enabled || opened_after_visit {
                    self.skip(payment);
                    return;
                }
                self.bindings.insert(
                    customer_key.clone(),
                    Binding {
                        affiliate_id: affiliate.id,
                        referred_at: payment.paid_at,
                    },
                );
                self.new_bindings.push(NewBinding {
                    customer_key,
                    affiliate_id: affiliate.id,
                    referred_at: payment.paid_at,
                });
                affiliate.id
            }
        };
        if !program.enabled {
            self.skip(payment);
            return;
        }
        let earned = self.earned.entry(affiliate_id).or_default();
        let rate_bps = rate_for(&program.tiers, *earned);
        let commission = share(sale_amount, rate_bps);
        *earned += commission;
        self.recorded.insert(
            payment.key(),
            Some(Earned {
                affiliate_id,
                sale_amount,
                rate_bps,
                commission,
                reversed: 0,
            }),
        );
        self.new_commissions.push(NewCommission {
            affiliate_id,
            provider: payment.provider.clone(),
            provider_payment_id: payment.provider_payment_id.clone(),
            payment_type: payment.payment_type.clone(),
            reverses_payment_id: None,
            paid_at: payment.paid_at,
            sale_amount,
            rate_bps,
            commission,
            held: share(commission, program.holdback_bps),
            releases_at: payment.paid_at + program.holdback_seconds,
        });
    }

    fn skip(&mut self, payment: &Payment) {
        self.recorded.insert(payment.key(), None);
        self.new_skips.push(payment.key());
    }

    /// Takes back the share of a refund or chargeback that its purchase
    /// earned, at the purchase's rate, never more than it earned in all.
    fn reverse(
        &mut self,
        payment: &Payment,
        currency: &str,
        payments: &FxHashMap<(String, String), &Payment>,
    ) {
        let Some(parent) = payment.parent_provider_payment_id.as_deref() else {
            return;
        };
        let parent_key = (payment.provider.clone(), parent.to_string());
        let Some(Some(earned)) = self.recorded.get_mut(&parent_key) else {
            return;
        };
        // A refund carries no settlement amount, so one of a purchase that
        // earned through its settlement is converted as that purchase was.
        let Some(sale_amount) = payment.amount_in(currency).or_else(|| {
            let purchase = payments.get(&parent_key)?;
            (purchase.currency == payment.currency && purchase.amount > 0).then(|| {
                (i128::from(payment.amount) * i128::from(earned.sale_amount)
                    / i128::from(purchase.amount)) as i64
            })
        }) else {
            return;
        };
        let commission =
            share(sale_amount, earned.rate_bps).max(-(earned.commission + earned.reversed));
        earned.reversed += commission;
        let affiliate_id = earned.affiliate_id;
        let rate_bps = earned.rate_bps;
        *self.earned.entry(affiliate_id).or_default() += commission;
        self.recorded.insert(payment.key(), None);
        self.new_commissions.push(NewCommission {
            affiliate_id,
            provider: payment.provider.clone(),
            provider_payment_id: payment.provider_payment_id.clone(),
            payment_type: payment.payment_type.clone(),
            reverses_payment_id: Some(parent.to_string()),
            paid_at: payment.paid_at,
            sale_amount,
            rate_bps,
            commission,
            held: 0,
            releases_at: payment.paid_at,
        });
    }
}

async fn load_program(conn: &Connection, project_id: i32) -> Result<Option<Program>, AuthError> {
    let Some(row) = conn
        .query_opt(
            "SELECT enabled, currency, commission_window_days, holdback_bps, holdback_days,
                    EXTRACT(EPOCH FROM enabled_at)::bigint
             FROM affiliate_programs WHERE project_id = $1 AND currency IS NOT NULL",
            &[&project_id],
        )
        .await?
    else {
        return Ok(None);
    };
    Ok(Some(Program {
        enabled: row.get(0),
        currency: row.get(1),
        window_seconds: row
            .get::<_, Option<i32>>(2)
            .map(|days| i64::from(days) * SECONDS_PER_DAY),
        holdback_bps: row.get(3),
        holdback_seconds: i64::from(row.get::<_, i32>(4)) * SECONDS_PER_DAY,
        opened_at: row.get(5),
        tiers: load_tiers(conn, project_id).await?,
    }))
}

/// The program's affiliates by ref, leaving out those whose account was
/// deleted.
async fn load_affiliates(
    conn: &Connection,
    project_id: i32,
) -> Result<FxHashMap<String, Affiliate>, AuthError> {
    let rows = conn
        .query(
            "SELECT id, ref, EXTRACT(EPOCH FROM joined_at)::bigint
             FROM affiliates WHERE project_id = $1 AND account_id IS NOT NULL",
            &[&project_id],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|row| {
            (
                row.get(1),
                Affiliate {
                    id: row.get(0),
                    joined_at: row.get(2),
                },
            )
        })
        .collect())
}

async fn load_bindings(
    conn: &Connection,
    project_id: i32,
) -> Result<FxHashMap<String, Binding>, AuthError> {
    let rows = conn
        .query(
            "SELECT customer_key, affiliate_id, EXTRACT(EPOCH FROM referred_at)::bigint
             FROM affiliate_customers WHERE project_id = $1",
            &[&project_id],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|row| {
            (
                row.get(0),
                Binding {
                    affiliate_id: row.get(1),
                    referred_at: row.get(2),
                },
            )
        })
        .collect())
}

async fn load_earned(conn: &Connection, project_id: i32) -> Result<FxHashMap<i32, i64>, AuthError> {
    let rows = conn
        .query(
            "SELECT affiliate_id, SUM(commission)::bigint
             FROM affiliate_commissions WHERE project_id = $1
             GROUP BY affiliate_id",
            &[&project_id],
        )
        .await?;
    Ok(rows.iter().map(|row| (row.get(0), row.get(1))).collect())
}

/// Every recorded payment, with what each purchase earned and has had
/// reversed so far.
async fn load_recorded(
    conn: &Connection,
    project_id: i32,
) -> Result<FxHashMap<(String, String), Option<Earned>>, AuthError> {
    let rows = conn
        .query(
            "SELECT c.provider, c.provider_payment_id, c.affiliate_id, c.rate_bps, c.commission,
                    c.reverses_payment_id IS NULL, c.sale_amount,
                    COALESCE((
                        SELECT SUM(r.commission) FROM affiliate_commissions r
                        WHERE r.project_id = c.project_id
                          AND r.provider = c.provider
                          AND r.reverses_payment_id = c.provider_payment_id
                    ), 0)::bigint
             FROM affiliate_commissions c
             WHERE c.project_id = $1",
            &[&project_id],
        )
        .await?;
    let skipped = conn
        .query(
            "SELECT provider, provider_payment_id FROM affiliate_skipped_purchases
             WHERE project_id = $1",
            &[&project_id],
        )
        .await?;
    Ok(skipped
        .iter()
        .map(|row| ((row.get(0), row.get(1)), None))
        .chain(rows.iter().map(|row| {
            let earned = row.get::<_, bool>(5).then(|| Earned {
                affiliate_id: row.get(2),
                sale_amount: row.get(6),
                rate_bps: row.get(3),
                commission: row.get(4),
                reversed: row.get(7),
            });
            ((row.get(0), row.get(1)), earned)
        }))
        .collect())
}

/// Successful payments from `since` (unix seconds) on, oldest first, so each
/// purchase's tier counts every one before it.
fn load_payments(
    conn: &crate::db::ProjectConnection,
    since: i64,
) -> Result<Vec<Payment>, rusqlite::Error> {
    let sql = format!(
        "SELECT p.provider, p.provider_payment_id, p.payment_type, p.paid_at, p.amount,
                p.currency, p.settlement_amount, p.settlement_currency, p.provider_customer_id,
                COALESCE(p.customer_email, p.order_email), p.parent_provider_payment_id,
                COALESCE(attributed.value, paid.value),
                CASE WHEN attributed.value IS NOT NULL THEN attributed.visitor_timestamp_id
                     ELSE paid.visitor_timestamp_id END / {NANOS_PER_SECOND}
         FROM payments p
         LEFT JOIN metadata attributed
           ON attributed.visitor_timestamp_id = p.attributed_visitor_timestamp_id
          AND attributed.key = '{REF_PARAM}'
         LEFT JOIN metadata paid
           ON paid.visitor_timestamp_id = p.visitor_timestamp_id
          AND paid.key = '{REF_PARAM}'
         WHERE p.status = 'ok' AND p.paid_at >= ?1
         ORDER BY p.paid_at, p.id"
    );
    conn.with_query(&sql, params![since], |mut rows| {
        let mut payments = Vec::new();
        while let Some(row) = rows.next()? {
            payments.push(Payment {
                provider: row.get(0)?,
                provider_payment_id: row.get(1)?,
                payment_type: row.get(2)?,
                paid_at: row.get(3)?,
                amount: row.get(4)?,
                currency: row.get(5)?,
                settlement_amount: row.get(6)?,
                settlement_currency: row.get(7)?,
                customer_id: row.get(8)?,
                customer_email: row.get(9)?,
                parent_provider_payment_id: row.get(10)?,
                ref_code: row.get(11)?,
                ref_session_started_at: row.get(12)?,
            });
        }
        Ok(payments)
    })
}

async fn insert(
    conn: &Connection,
    project_id: i32,
    currency: &str,
    state: &State,
) -> Result<(), AuthError> {
    for binding in &state.new_bindings {
        conn.execute(
            "INSERT INTO affiliate_customers (project_id, customer_key, affiliate_id, referred_at)
             VALUES ($1, $2, $3, to_timestamp($4))",
            &[
                &project_id,
                &binding.customer_key,
                &binding.affiliate_id,
                &(binding.referred_at as f64),
            ],
        )
        .await?;
    }
    for (provider, provider_payment_id) in &state.new_skips {
        conn.execute(
            "INSERT INTO affiliate_skipped_purchases (project_id, provider, provider_payment_id)
             VALUES ($1, $2, $3)",
            &[&project_id, provider, provider_payment_id],
        )
        .await?;
    }
    for commission in &state.new_commissions {
        conn.execute(
            "INSERT INTO affiliate_commissions
                (project_id, affiliate_id, provider, provider_payment_id, payment_type,
                 reverses_payment_id, paid_at, sale_amount, rate_bps, commission, held,
                 releases_at, currency)
             VALUES ($1, $2, $3, $4, $5, $6, to_timestamp($7), $8, $9, $10, $11,
                     to_timestamp($12), $13)",
            &[
                &project_id,
                &commission.affiliate_id,
                &commission.provider,
                &commission.provider_payment_id,
                &commission.payment_type,
                &commission.reverses_payment_id,
                &(commission.paid_at as f64),
                &commission.sale_amount,
                &commission.rate_bps,
                &commission.commission,
                &commission.held,
                &(commission.releases_at as f64),
                &currency,
            ],
        )
        .await?;
    }
    Ok(())
}
