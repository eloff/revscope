//! A program's affiliates, as its owner sees them.

use std::sync::Arc;

use revscope_api::affiliates::{ProgramAffiliate, ProgramAffiliatesResponse};

use crate::auth::AuthError;
use crate::authorize::OwnedProject;
use crate::db::open_main_database_read;
use crate::server_context::ServerContext;
use crate::util::block_on;

use super::{
    PAYOUT_FEE_BPS, load_recent_commissions, load_recent_payouts, load_tiers, load_totals, rate_for,
};

pub(crate) fn program_affiliates(
    server_context: Arc<ServerContext>,
    project: &OwnedProject,
) -> Result<ProgramAffiliatesResponse, AuthError> {
    let project_id = project.key();
    block_on(async move {
        let conn = open_main_database_read(server_context).await?;
        let currency: Option<String> = conn
            .query_opt(
                "SELECT currency FROM affiliate_programs WHERE project_id = $1",
                &[&project_id],
            )
            .await?
            .and_then(|row| row.get(0));
        // The account's first user stands for it, as the one who signed up.
        let rows = conn
            .query(
                "SELECT a.id, a.ref, EXTRACT(EPOCH FROM a.joined_at)::bigint, a.payouts_enabled,
                        COALESCE(u.name, ''), COALESCE(u.email, ''),
                        EXISTS (
                            SELECT 1 FROM affiliate_payouts pa
                            WHERE pa.affiliate_id = a.id AND pa.status = 'pending'
                        )
                 FROM affiliates a
                 LEFT JOIN LATERAL (
                    SELECT name, email FROM users
                    WHERE account_id = a.account_id
                    ORDER BY id
                    LIMIT 1
                 ) u ON TRUE
                 WHERE a.project_id = $1
                 ORDER BY a.joined_at, a.id",
                &[&project_id],
            )
            .await?;
        let ids: Vec<i32> = rows.iter().map(|row| row.get(0)).collect();
        let totals = load_totals(&conn, &ids, currency.as_deref()).await?;
        let tiers = load_tiers(&conn, project_id).await?;
        let affiliates = rows
            .iter()
            .zip(totals)
            .map(|(row, totals)| ProgramAffiliate {
                id: row.get(0),
                ref_code: row.get(1),
                joined_at: row.get(2),
                payouts_enabled: row.get(3),
                name: row.get(4),
                email: row.get(5),
                pending_payout: row.get(6),
                rate_bps: rate_for(&tiers, totals.earned),
                totals,
            })
            .collect();
        Ok(ProgramAffiliatesResponse {
            currency,
            affiliates,
            commissions: load_recent_commissions(&conn, &ids).await?,
            payouts: load_recent_payouts(&conn, &ids).await?,
            payout_fee_bps: PAYOUT_FEE_BPS,
        })
    })
}
