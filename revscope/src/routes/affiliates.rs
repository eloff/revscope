//! Affiliate programs: the owner's list and payouts, an affiliate's own view,
//! and the program a signup link names.

use revscope_api::affiliates::{
    JoinProgramRequest, PayoutRequest, PayoutSetupRequest, PublicAffiliateProgramQuery,
};

use crate::affiliates;
use crate::authorize::{Account, AdminAccount, AdminProject, OwnedProject};

use super::request::{ApiRequest, RouteResult, project_json};

pub(super) fn public_program(request: &ApiRequest) -> RouteResult {
    let query = request.query(parse_public_program_query)?;
    let outcome = affiliates::public_affiliate_program(request.context(), query.project.trim());
    project_json(outcome, "public_affiliate_program")
}

fn parse_public_program_query(target: &str) -> Result<PublicAffiliateProgramQuery, &'static str> {
    let query = target.split_once('?').map_or("", |(_, query)| query);
    serde_urlencoded::from_str(query).map_err(|_| "name the program with ?project=")
}

pub(super) fn program_affiliates(
    request: &ApiRequest,
    account: &Account,
    project: &OwnedProject,
) -> RouteResult {
    let outcome = affiliates::program_affiliates(request.context(), project);
    request.session_json(account, outcome, "program_affiliates")
}

pub(super) fn pay_affiliate(request: &ApiRequest, project: &AdminProject) -> RouteResult {
    let payload = request.json_body::<PayoutRequest>("invalid payout payload")?;
    let outcome = affiliates::pay_affiliate(request.context(), project, payload);
    request.session_json(project.admin(), outcome, "pay_affiliate")
}

pub(super) fn affiliate_account(request: &ApiRequest, account: &Account) -> RouteResult {
    let outcome = affiliates::affiliate_account(request.context(), account);
    request.session_json(account, outcome, "affiliate_account")
}

pub(super) fn join_program(request: &ApiRequest, admin: &AdminAccount) -> RouteResult {
    let payload = request.json_body::<JoinProgramRequest>("invalid join payload")?;
    let outcome = affiliates::join_program(request.context(), admin, payload);
    request.session_json(admin, outcome, "join_affiliate_program")
}

pub(super) fn payout_setup(request: &ApiRequest, admin: &AdminAccount) -> RouteResult {
    let payload = request.json_body::<PayoutSetupRequest>("invalid payout setup payload")?;
    let outcome = affiliates::payout_setup(request.context(), admin, payload);
    request.session_json(admin, outcome, "affiliate_payout_setup")
}
