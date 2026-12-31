// Affiliates sign up through revscope.co's signup, which a self-hosted build
// doesn't have.
#![cfg(not(feature = "self-hosted"))]

//! Affiliate programs end to end: the owner sets one up, an affiliate signs
//! up with a ref, referred purchases earn tiered commissions with a holdback
//! and refunds reverse them, and the owner pays out through a stubbed Stripe.

mod common;

use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::signup::{NewSignup, SIGNUP_PATH, mark_email_verified, unique_slug};
use common::{HttpResponse, TestServer};
use revscope_api::paths;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const DAY: i64 = 24 * 60 * 60;

#[tokio::test]
async fn referred_purchases_earn_tiered_commissions_that_refunds_reverse_and_payouts_send()
-> io::Result<()> {
    let stripe = StripeStub::start().await?;
    let server = spawn("affiliates", &stripe.base_url()).await?;
    let owner = sign_up_owner(&server, "affowner").await?;
    let program = enable_program(&server, &owner).await?;
    assert_eq!(program["currency"], "USD");
    assert_eq!(program["stripe_account_id"], "acct_platform");
    assert!(
        program["stripe_secret_masked"]
            .as_str()
            .is_some_and(|masked| !masked.contains("platformsecret")),
        "{program}"
    );

    let public = server
        .get_query(&paths::public_affiliate_program(&owner.project_name), &[])
        .await?;
    assert_eq!(public.status_code(), 200, "{}", public.body_str());
    assert_eq!(
        public.json::<Value>()["terms"]["tiers"][1]["rate_bps"],
        3_000
    );

    // Without a website: no project, and free whatever plan the form named.
    let affiliate = sign_up_affiliate(&server, &owner.project_name, "alice").await?;
    let me = get(&server, paths::ME, &affiliate.cookie).await?;
    assert_eq!(me["is_affiliate"], true);
    // Without the billing module every signup is complimentary.
    if cfg!(feature = "billing") {
        assert_eq!(me["plan"], "free");
    }
    assert_eq!(me["dashboard_locked"], Value::Null);
    assert_eq!(me["projects"], json!({}));

    // Refs are unique regardless of case, though matched exactly.
    let taken = server
        .post_json(
            SIGNUP_PATH,
            &affiliate_signup_body(&owner.project_name, "ALICE", &unique_slug("affdup")),
            &[],
        )
        .await?;
    assert_eq!(taken.status_code(), 409, "{}", taken.body_str());

    // Backdated so the purchases below come after joining.
    backdate_affiliate(&server, &owner.project_id, 100).await;
    let now = revscope::util::seconds_since_epoch() as i64;
    seed_payments(&server, &owner.project_id, now);
    assert_eq!(record(&server, &owner.project_id).await?, 3);
    assert_eq!(
        record(&server, &owner.project_id).await?,
        0,
        "nothing twice"
    );

    let listed = get(
        &server,
        &paths::affiliates(&owner.project_id),
        &owner.cookie,
    )
    .await?;
    let alice = &listed["affiliates"][0];
    assert_eq!(
        listed["affiliates"].as_array().map(Vec::len),
        Some(1),
        "{listed}"
    );
    assert_eq!(alice["ref"], "alice");
    assert_eq!(alice["email"], json!(affiliate.email));
    // $50 at 20%, then $50 at 30% once $10 was earned, less 20% of a $20 refund.
    assert_eq!(alice["earned"], 10_000 + 15_000 - 4_000, "{alice}");
    assert_eq!(alice["purchases"], 2);
    assert_eq!(alice["customers"], 1);
    assert_eq!(alice["revenue"], 50_000 + 50_000 - 20_000);
    // Only the recent purchase's 10% is still held.
    assert_eq!(alice["held"], 1_500);
    assert_eq!(alice["available"], 19_500);
    assert_eq!(alice["payable"], 19_500);
    assert_eq!(alice["pending_payout"], false);
    assert_eq!(alice["rate_bps"], 3_000);
    assert_eq!(
        listed["commissions"].as_array().map(Vec::len),
        Some(3),
        "{listed}"
    );
    let affiliate_id = alice["id"].as_i64().expect("affiliate id");

    let own_view = get(&server, paths::AFFILIATE, &affiliate.cookie).await?;
    let membership = &own_view["memberships"][0];
    assert_eq!(membership["link"], "https://shop.example/pricing?ref=alice");
    assert_eq!(membership["available"], 19_500);
    assert_eq!(membership["payouts_enabled"], false);

    let payout_path = paths::affiliate_payouts(&owner.project_id);
    let payout_body = json!({ "affiliate_id": affiliate_id }).to_string();
    let too_soon = post(&server, &payout_path, &payout_body, &owner.cookie).await?;
    assert_eq!(too_soon.status_code(), 403, "{}", too_soon.body_str());

    mark_email_verified(&server, &affiliate.email).await;
    let setup_body = json!({ "project_id": owner.project_id }).to_string();
    let no_country = post(
        &server,
        paths::AFFILIATE_PAYOUT_SETUP,
        &setup_body,
        &affiliate.cookie,
    )
    .await?;
    assert_eq!(no_country.status_code(), 400, "{}", no_country.body_str());
    let setup_body = json!({ "project_id": owner.project_id, "country": "de" }).to_string();
    let setup = post(
        &server,
        paths::AFFILIATE_PAYOUT_SETUP,
        &setup_body,
        &affiliate.cookie,
    )
    .await?;
    assert_eq!(setup.status_code(), 200, "{}", setup.body_str());
    assert_eq!(
        setup.json::<Value>()["url"],
        "https://connect.stripe.test/onboard"
    );
    let created = stripe.request("POST", "/v1/accounts");
    assert_eq!(created.form_value("country"), Some("DE"));
    assert_eq!(created.form_value("type"), Some("express"));
    // The platform is in the US, so a German affiliate is a recipient.
    assert_eq!(
        created.form_value("tos_acceptance[service_agreement]"),
        Some("recipient")
    );

    // Stripe makes the first transfer but its answer is lost: the payout
    // stays pending, and paying again finds that transfer instead of making
    // another.
    stripe.lose_next_transfer_answers(1);
    let lost = post(&server, &payout_path, &payout_body, &owner.cookie).await?;
    assert_eq!(lost.status_code(), 503, "{}", lost.body_str());
    let listed = get(
        &server,
        &paths::affiliates(&owner.project_id),
        &owner.cookie,
    )
    .await?;
    assert_eq!(listed["affiliates"][0]["pending_payout"], true);
    assert_eq!(listed["affiliates"][0]["payable"], 0);
    let paid = post(&server, &payout_path, &payout_body, &owner.cookie).await?;
    assert_eq!(paid.status_code(), 200, "{}", paid.body_str());
    let paid: Value = paid.json();
    assert_eq!(paid["status"], "paid", "{paid}");
    assert_eq!(paid["amount"], 19_500);
    assert_eq!(paid["stripe_transfer_id"], "tr_1");
    // RevScope's 1%, which the owner pays on top: $0.195, to the nearest
    // cent. Only the billing module collects it, so only it charges it.
    let fee = if cfg!(feature = "billing") {
        json!(200)
    } else {
        Value::Null
    };
    assert_eq!(paid["fee"], fee);
    let transfers = stripe.requests("POST", "/v1/transfers");
    assert_eq!(transfers.len(), 1, "one transfer, never a second");
    assert_eq!(transfers[0].form_value("amount"), Some("1950"));
    assert_eq!(transfers[0].form_value("currency"), Some("usd"));
    assert_eq!(
        transfers[0].form_value("destination"),
        Some("acct_affiliate")
    );
    assert!(transfers[0].idempotency_key.is_some());

    let nothing_left = post(&server, &payout_path, &payout_body, &owner.cookie).await?;
    assert_eq!(
        nothing_left.status_code(),
        400,
        "{}",
        nothing_left.body_str()
    );
    let listed = get(
        &server,
        &paths::affiliates(&owner.project_id),
        &owner.cookie,
    )
    .await?;
    assert_eq!(
        listed["payout_fee_bps"],
        if cfg!(feature = "billing") { 100 } else { 0 }
    );
    assert_eq!(listed["payouts"][0]["fee"], fee);
    let own_view = get(&server, paths::AFFILIATE, &affiliate.cookie).await?;
    assert!(
        own_view["memberships"][0]["payouts"][0]
            .get("fee")
            .is_none(),
        "the owner's fee isn't the affiliate's business: {own_view}"
    );
    assert_eq!(own_view["memberships"][0]["paid"], 19_500);
    assert_eq!(own_view["memberships"][0]["available"], 0);
    Ok(())
}

#[tokio::test]
async fn existing_accounts_join_other_programs_but_not_their_own_or_closed_ones() -> io::Result<()>
{
    let stripe = StripeStub::start().await?;
    let server = spawn("affiliate-join", &stripe.base_url()).await?;
    let owner = sign_up_owner(&server, "affjoinowner").await?;
    enable_program(&server, &owner).await?;
    let other = sign_up_owner(&server, "affjoinother").await?;

    let join =
        |program: &str, ref_code: &str| json!({ "program": program, "ref": ref_code }).to_string();
    let own = post(
        &server,
        paths::AFFILIATE_JOIN,
        &join(&owner.project_name, "myself"),
        &owner.cookie,
    )
    .await?;
    assert_eq!(own.status_code(), 403, "{}", own.body_str());
    let bad_ref = post(
        &server,
        paths::AFFILIATE_JOIN,
        &join(&owner.project_name, "a b"),
        &other.cookie,
    )
    .await?;
    assert_eq!(bad_ref.status_code(), 400, "{}", bad_ref.body_str());
    // A campaign already sends this site ?ref=producthunt.
    {
        let conn = project_db(&server, &owner.project_id);
        let now = revscope::util::seconds_since_epoch() as i64;
        seed_ref_session(&conn, now, 3, "producthunt");
    }
    let in_use = post(
        &server,
        paths::AFFILIATE_JOIN,
        &join(&owner.project_name, "ProductHunt"),
        &other.cookie,
    )
    .await?;
    assert_eq!(in_use.status_code(), 409, "{}", in_use.body_str());
    // A signup with an address that already has an account fails at its
    // last step, and its rollback frees the ref it took.
    let existing_email = json!({
        "name": "Dave",
        "email": other.email,
        "password": common::signup::PASSWORD,
        "account_name": "",
        "affiliate_program": owner.project_name,
        "affiliate_ref": "bob-99",
    });
    let failed = server
        .post_json(SIGNUP_PATH, &existing_email.to_string(), &[])
        .await?;
    assert_eq!(failed.status_code(), 409, "{}", failed.body_str());
    let joined = post(
        &server,
        paths::AFFILIATE_JOIN,
        &join(&owner.project_name, "bob-99"),
        &other.cookie,
    )
    .await?;
    assert_eq!(joined.status_code(), 200, "{}", joined.body_str());
    assert_eq!(joined.json::<Value>()["memberships"][0]["ref"], "bob-99");
    let again = post(
        &server,
        paths::AFFILIATE_JOIN,
        &join(&owner.project_name, "bob-100"),
        &other.cookie,
    )
    .await?;
    assert_eq!(again.status_code(), 409, "{}", again.body_str());

    let closed = post(
        &server,
        paths::AFFILIATE_JOIN,
        &join(&other.project_name, "carol"),
        &owner.cookie,
    )
    .await?;
    assert_eq!(closed.status_code(), 404, "{}", closed.body_str());
    let public = server
        .get_query(&paths::public_affiliate_program(&other.project_name), &[])
        .await?;
    assert_eq!(public.status_code(), 404, "{}", public.body_str());
    Ok(())
}

#[tokio::test]
async fn enabling_a_program_needs_a_landing_page_and_a_key_stripe_accepts() -> io::Result<()> {
    let stripe = StripeStub::start().await?;
    let server = spawn("affiliate-settings", &stripe.base_url()).await?;
    let owner = sign_up_owner(&server, "affsettings").await?;
    let settings = paths::settings(&owner.project_id);

    let defaults = get(&server, &settings, &owner.cookie).await?;
    assert_eq!(defaults["affiliate_program"]["enabled"], false);
    assert_eq!(defaults["affiliate_program"]["commission_window_days"], 365);

    let mut program = program_input();
    program["landing_url"] = Value::Null;
    let no_page = post(
        &server,
        &settings,
        &json!({ "affiliate_program": program }).to_string(),
        &owner.cookie,
    )
    .await?;
    assert_eq!(no_page.status_code(), 400, "{}", no_page.body_str());

    let mut program = program_input();
    program["stripe_secret"] = json!("sk_test_rejected");
    // A refused program saves nothing else sent with it either.
    let refused = post(
        &server,
        &settings,
        &json!({ "affiliate_program": program, "timezone": "Europe/Berlin" }).to_string(),
        &owner.cookie,
    )
    .await?;
    assert_eq!(refused.status_code(), 400, "{}", refused.body_str());
    let unchanged = get(&server, &settings, &owner.cookie).await?;
    assert_eq!(unchanged["affiliate_program"]["enabled"], false);
    assert_eq!(unchanged["timezone"], "UTC");

    let mut program = program_input();
    program["commission_window_days"] = Value::Null;
    let saved = post(
        &server,
        &settings,
        &json!({ "affiliate_program": program }).to_string(),
        &owner.cookie,
    )
    .await?;
    assert_eq!(saved.status_code(), 200, "{}", saved.body_str());
    let saved: Value = saved.json();
    assert_eq!(
        saved["affiliate_program"]["commission_window_days"],
        Value::Null
    );
    assert_eq!(saved["affiliate_program"]["enabled"], true);
    Ok(())
}

#[tokio::test]
async fn purchases_made_while_off_or_outside_the_window_never_earn_later() -> io::Result<()> {
    let stripe = StripeStub::start().await?;
    let server = spawn("affiliate-skips", &stripe.base_url()).await?;
    let owner = sign_up_owner(&server, "affskips").await?;
    let settings = paths::settings(&owner.project_id);
    let save = |program: Value| json!({ "affiliate_program": program }).to_string();
    let mut program = program_input();
    program["commission_window_days"] = json!(30);
    let saved = post(&server, &settings, &save(program.clone()), &owner.cookie).await?;
    assert_eq!(saved.status_code(), 200, "{}", saved.body_str());
    sign_up_affiliate(&server, &owner.project_name, "alice").await?;
    backdate_affiliate(&server, &owner.project_id, 100).await;

    let now = revscope::util::seconds_since_epoch() as i64;
    {
        let conn = project_db(&server, &owner.project_id);
        let referred = seed_ref_session(&conn, now, 50, "alice");
        seed_payment(
            &conn,
            &Seeded {
                session: Some(referred),
                ..Seeded::purchase("pi_in", "cus_9", 50_000, now - 40 * DAY)
            },
        );
        // Past the 30 days since the first purchase.
        seed_payment(
            &conn,
            &Seeded::purchase("pi_late", "cus_9", 50_000, now - 5 * DAY),
        );
    }
    record(&server, &owner.project_id).await?;

    program["enabled"] = json!(false);
    program
        .as_object_mut()
        .expect("program")
        .remove("stripe_secret");
    let off = post(&server, &settings, &save(program.clone()), &owner.cookie).await?;
    assert_eq!(off.status_code(), 200, "{}", off.body_str());
    let closed_visit = seed_ref_session(&project_db(&server, &owner.project_id), now, 3, "alice");
    {
        let conn = project_db(&server, &owner.project_id);
        seed_payment(
            &conn,
            &Seeded {
                session: Some(closed_visit),
                ..Seeded::purchase("pi_off", "cus_10", 50_000, now - 2 * DAY)
            },
        );
    }
    record(&server, &owner.project_id).await?;

    program["enabled"] = json!(true);
    program["commission_window_days"] = Value::Null;
    let on = post(&server, &settings, &save(program), &owner.cookie).await?;
    assert_eq!(on.status_code(), 200, "{}", on.body_str());
    // The customer who arrived while the program was closed renews, which
    // attribution credits to that same visit.
    seed_payment(
        &project_db(&server, &owner.project_id),
        &Seeded {
            payment_type: "subscription",
            session: Some(closed_visit),
            ..Seeded::purchase("pi_reopened", "cus_10", 50_000, now - DAY)
        },
    );
    record(&server, &owner.project_id).await?;

    let earned = |listed: &Value| listed["affiliates"][0]["earned"].clone();
    let affiliates = paths::affiliates(&owner.project_id);
    let listed = get(&server, &affiliates, &owner.cookie).await?;
    assert_eq!(earned(&listed), 10_000, "only the first purchase: {listed}");
    assert_eq!(listed["affiliates"][0]["purchases"], 1);

    // Deleting alice's account keeps her record but stops her earning, though
    // the window is now lifetime.
    let conn = revscope::db::open_main_database_write(server.context.clone())
        .await
        .expect("open main database");
    conn.execute(
        "DELETE FROM accounts WHERE id = (
            SELECT account_id FROM affiliates WHERE project_id = $1)",
        &[&owner.project_id.parse::<i32>().expect("project id")],
    )
    .await
    .expect("delete alice's account");
    seed_payment(
        &project_db(&server, &owner.project_id),
        &Seeded::purchase("pi_orphaned", "cus_9", 50_000, now - DAY),
    );
    record(&server, &owner.project_id).await?;
    let listed = get(&server, &affiliates, &owner.cookie).await?;
    assert_eq!(earned(&listed), 10_000, "{listed}");
    Ok(())
}

#[tokio::test]
async fn a_refund_is_converted_as_its_purchase_settled_and_releases_its_holdback() -> io::Result<()>
{
    let stripe = StripeStub::start().await?;
    let server = spawn("affiliate-settled", &stripe.base_url()).await?;
    let owner = sign_up_owner(&server, "affsettled").await?;
    enable_program(&server, &owner).await?;
    sign_up_affiliate(&server, &owner.project_name, "alice").await?;
    backdate_affiliate(&server, &owner.project_id, 100).await;
    let now = revscope::util::seconds_since_epoch() as i64;
    {
        let conn = project_db(&server, &owner.project_id);
        let referred = seed_ref_session(&conn, now, 20, "alice");
        seed_payment(
            &conn,
            &Seeded {
                currency: "EUR",
                session: Some(referred),
                settled_usd: Some(33_000),
                ..Seeded::purchase("pi_eur", "cus_e", 30_000, now - 10 * DAY)
            },
        );
        // Refunded in full. Stripe's refunds carry no settlement amount.
        seed_payment(
            &conn,
            &Seeded {
                payment_type: "refund",
                currency: "EUR",
                parent: Some("pi_eur"),
                ..Seeded::purchase("re_eur", "cus_e", -30_000, now - 5 * DAY)
            },
        );
    }
    assert_eq!(record(&server, &owner.project_id).await?, 2);
    let listed = get(
        &server,
        &paths::affiliates(&owner.project_id),
        &owner.cookie,
    )
    .await?;
    let alice = &listed["affiliates"][0];
    assert_eq!(alice["revenue"], 0, "{alice}");
    assert_eq!(alice["earned"], 0, "{alice}");
    // The purchase's holdback isn't due yet, but nothing of it is left to hold.
    assert_eq!(alice["held"], 0, "{alice}");
    assert_eq!(alice["available"], 0, "{alice}");
    Ok(())
}

async fn record(server: &TestServer, project_id: &str) -> io::Result<usize> {
    revscope::record_project_affiliate_commissions(
        server.context.clone(),
        project_id.parse().expect("project id"),
    )
    .await
    .map_err(io::Error::other)
}

/// Payout keys are stored encrypted, like integration keys.
async fn spawn(label: &str, stripe_api: &str) -> io::Result<TestServer> {
    static KEY: std::sync::Once = std::sync::Once::new();
    // SAFETY: set once, before any server in this process reads it.
    KEY.call_once(|| unsafe { std::env::set_var("INTEGRATION_ENCRYPTION_KEY", "11".repeat(32)) });
    TestServer::spawn_with_affiliate_stripe_api(label, stripe_api).await
}

struct Owner {
    cookie: String,
    email: String,
    project_id: String,
    project_name: String,
}

struct Affiliate {
    cookie: String,
    email: String,
}

async fn sign_up_owner(server: &TestServer, tag: &str) -> io::Result<Owner> {
    let signup = NewSignup::new(tag);
    let response = server.post_json(SIGNUP_PATH, &signup.body(), &[]).await?;
    assert_eq!(response.status_code(), 200, "{}", response.body_str());
    let cookie = session_cookie(&response);
    let body: Value = response.json();
    // Payouts wait for a confirmed email, as integrations do.
    mark_email_verified(server, &signup.email).await;
    let project_id = body["projects"][&signup.project_name]["id"]
        .as_str()
        .expect("project id")
        .to_string();
    Ok(Owner {
        cookie,
        email: signup.email.clone(),
        project_id,
        project_name: signup.project_name,
    })
}

async fn sign_up_affiliate(
    server: &TestServer,
    program: &str,
    ref_code: &str,
) -> io::Result<Affiliate> {
    let slug = unique_slug("affiliate");
    let response = server
        .post_json(
            SIGNUP_PATH,
            &affiliate_signup_body(program, ref_code, &slug),
            &[],
        )
        .await?;
    assert_eq!(response.status_code(), 200, "{}", response.body_str());
    Ok(Affiliate {
        cookie: session_cookie(&response),
        email: format!("{slug}@example.com"),
    })
}

fn affiliate_signup_body(program: &str, ref_code: &str, slug: &str) -> String {
    json!({
        "name": "Alice Affiliate",
        "email": format!("{slug}@example.com"),
        "password": common::signup::PASSWORD,
        "account_name": "",
        "plan": "growth",
        "events": "1m",
        "billing": "monthly",
        "affiliate_program": program,
        "affiliate_ref": ref_code,
    })
    .to_string()
}

fn program_input() -> Value {
    json!({
        "enabled": true,
        "landing_url": "https://shop.example/pricing",
        "commission_window_days": 365,
        "holdback_bps": 1_000,
        "holdback_days": 30,
        "tiers": [
            { "earned_from": 0, "rate_bps": 2_000 },
            { "earned_from": 10_000, "rate_bps": 3_000 },
        ],
        "stripe_secret": "sk_test_platformsecret",
    })
}

async fn enable_program(server: &TestServer, owner: &Owner) -> io::Result<Value> {
    let response = post(
        server,
        &paths::settings(&owner.project_id),
        &json!({ "affiliate_program": program_input() }).to_string(),
        &owner.cookie,
    )
    .await?;
    assert_eq!(response.status_code(), 200, "{}", response.body_str());
    Ok(response.json::<Value>()["affiliate_program"].clone())
}

/// Moves the affiliate's joining, and the program's opening, `days` back.
async fn backdate_affiliate(server: &TestServer, project_id: &str, days: i32) {
    let conn = revscope::db::open_main_database_write(server.context.clone())
        .await
        .expect("open main database");
    let project_id = project_id.parse::<i32>().expect("project id");
    for table in [
        "affiliates SET joined_at",
        "affiliate_programs SET enabled_at",
    ] {
        conn.execute(
            &format!("UPDATE {table} = NOW() - make_interval(days => $2) WHERE project_id = $1"),
            &[&project_id, &days],
        )
        .await
        .expect("backdate affiliate");
    }
}

/// Two purchases by a customer who first came through alice's link, a
/// refund of the first, and purchases that earn nothing: one never
/// referred, one whose ref differs only in case, one in a currency the
/// program doesn't pay in, and one from a visit before alice joined.
fn seed_payments(server: &TestServer, project_id: &str, now: i64) {
    let conn = project_db(server, project_id);
    let alice = seed_ref_session(&conn, now, 91, "alice");
    let wrong_case = seed_ref_session(&conn, now, 9, "Alice");
    // Before alice joined, so someone else's link brought this visitor.
    let before_joining = seed_ref_session(&conn, now, 120, "alice");
    let purchase = |id, payment_type, customer, amount, currency, days_ago: i64, session| Seeded {
        id,
        payment_type,
        customer,
        amount,
        currency,
        paid_at: now - days_ago * DAY,
        session,
        parent: None,
        settled_usd: None,
    };
    for payment in [
        purchase("pi_1", "single", "cus_1", 50_000, "USD", 90, Some(alice)),
        purchase("pi_2", "subscription", "cus_1", 50_000, "USD", 10, None),
        purchase("pi_3", "single", "cus_2", 40_000, "USD", 9, None),
        purchase(
            "pi_4",
            "single",
            "cus_3",
            40_000,
            "USD",
            8,
            Some(wrong_case),
        ),
        Seeded {
            parent: Some("pi_1"),
            ..purchase("re_1", "refund", "cus_1", -20_000, "USD", 5, None)
        },
        purchase("pi_5", "single", "cus_1", 30_000, "EUR", 4, None),
        purchase(
            "pi_6",
            "single",
            "cus_4",
            40_000,
            "USD",
            7,
            Some(before_joining),
        ),
    ] {
        seed_payment(&conn, &payment);
    }
}

fn project_db(server: &TestServer, project_id: &str) -> revscope::db::ProjectConnection {
    revscope::db::open_project_database_write(server.context.as_ref(), project_id)
        .expect("open project database")
}

/// A session that landed `days_ago` with `ref_code`, answering its id.
fn seed_ref_session(
    conn: &revscope::db::ProjectConnection,
    now: i64,
    days_ago: i64,
    ref_code: &str,
) -> i64 {
    conn.execute(
        "INSERT OR IGNORE INTO paths (id, path, hostname) VALUES (1, '/pricing', 'shop.example')",
        [],
    )
    .expect("insert path");
    // Session ids are nanosecond timestamps; the ref's bytes keep two
    // sessions on one day apart.
    let session = (now - days_ago * DAY) * 1_000_000_000 + ref_code.len() as i64;
    conn.execute(
        "INSERT INTO pageviews (timestamp_id, visitor_timestamp_id, path_id) VALUES (?1, ?1, 1)",
        [session],
    )
    .expect("insert landing");
    conn.execute(
        "INSERT INTO metadata (key, value, visitor_timestamp_id, page_timestamp_id)
         VALUES ('ref', ?1, ?2, ?2)",
        rusqlite::params![ref_code, session],
    )
    .expect("insert ref");
    session
}

fn seed_payment(conn: &revscope::db::ProjectConnection, payment: &Seeded) {
    conn.execute(
        "INSERT INTO payments (provider, provider_payment_id, payment_type, provider_customer_id,
            amount, currency, paid_at, created_at, visitor_timestamp_id,
            parent_provider_payment_id, settlement_amount, settlement_currency)
         VALUES ('stripe', ?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7, ?8, ?9,
                 CASE WHEN ?9 IS NULL THEN NULL ELSE 'USD' END)",
        rusqlite::params![
            payment.id,
            payment.payment_type,
            payment.customer,
            payment.amount,
            payment.currency,
            payment.paid_at,
            payment.session,
            payment.parent,
            payment.settled_usd
        ],
    )
    .expect("insert payment");
}

struct Seeded {
    id: &'static str,
    payment_type: &'static str,
    customer: &'static str,
    amount: i64,
    currency: &'static str,
    paid_at: i64,
    session: Option<i64>,
    parent: Option<&'static str>,
    /// What a payment in another currency settled as, in USD.
    settled_usd: Option<i64>,
}

impl Seeded {
    fn purchase(id: &'static str, customer: &'static str, amount: i64, paid_at: i64) -> Self {
        Self {
            id,
            payment_type: "single",
            customer,
            amount,
            currency: "USD",
            paid_at,
            session: None,
            parent: None,
            settled_usd: None,
        }
    }
}

fn session_cookie(response: &HttpResponse) -> String {
    response
        .header("set-cookie")
        .expect("set-cookie header")
        .split(';')
        .next()
        .expect("cookie pair")
        .trim()
        .to_string()
}

async fn get(server: &TestServer, path: &str, cookie: &str) -> io::Result<Value> {
    let response = server.get_query(path, &[("Cookie", cookie)]).await?;
    assert_eq!(
        response.status_code(),
        200,
        "{path}: {}",
        response.body_str()
    );
    Ok(response.json())
}

async fn post(
    server: &TestServer,
    path: &str,
    body: &str,
    cookie: &str,
) -> io::Result<HttpResponse> {
    server.post_json(path, body, &[("Cookie", cookie)]).await
}

#[derive(Clone, Debug)]
struct StubRequest {
    method: String,
    path: String,
    form: Vec<(String, String)>,
    idempotency_key: Option<String>,
}

impl StubRequest {
    fn form_value(&self, key: &str) -> Option<&str> {
        self.form
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }
}

/// Answers the Stripe Connect calls a program makes, as a US platform whose
/// affiliates onboard at once.
struct StripeStub {
    addr: SocketAddr,
    state: Arc<StubState>,
}

#[derive(Default)]
struct StubState {
    requests: Mutex<Vec<StubRequest>>,
    /// Transfers to make but answer with a 500, as when the answer is lost.
    lost_answers: AtomicUsize,
    /// The transfer group of each transfer made.
    transfer_groups: Mutex<Vec<String>>,
}

impl StripeStub {
    async fn start() -> io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let state = Arc::new(StubState::default());
        let served = state.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream, served.clone()));
            }
        });
        Ok(Self { addr, state })
    }

    fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn lose_next_transfer_answers(&self, count: usize) {
        self.state.lost_answers.store(count, Ordering::SeqCst);
    }

    fn requests(&self, method: &str, path: &str) -> Vec<StubRequest> {
        self.state
            .requests
            .lock()
            .expect("stub requests")
            .iter()
            .filter(|request| request.method == method && request.path == path)
            .cloned()
            .collect()
    }

    fn request(&self, method: &str, path: &str) -> StubRequest {
        self.requests(method, path)
            .pop()
            .unwrap_or_else(|| panic!("stripe never got {method} {path}"))
    }
}

async fn serve(mut stream: TcpStream, state: Arc<StubState>) -> Option<()> {
    let mut raw = Vec::new();
    let mut buffer = [0_u8; 4096];
    let (head, body) = loop {
        let read = stream.read(&mut buffer).await.ok()?;
        if read == 0 {
            return None;
        }
        raw.extend_from_slice(&buffer[..read]);
        let Some(split) = raw.windows(4).position(|window| window == b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8_lossy(&raw[..split]).into_owned();
        let content_length = header(&head, "content-length")
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(0);
        if raw.len() >= split + 4 + content_length {
            break (head, raw[split + 4..split + 4 + content_length].to_vec());
        }
    };
    let mut request_line = head.lines().next()?.split(' ');
    let method = request_line.next()?.to_string();
    let target = request_line.next()?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let request = StubRequest {
        method,
        path: path.to_string(),
        form: serde_urlencoded::from_bytes(&body).unwrap_or_default(),
        idempotency_key: header(&head, "idempotency-key").map(str::to_string),
    };
    let query: Vec<(String, String)> = serde_urlencoded::from_str(query).unwrap_or_default();
    let authorized = header(&head, "authorization") == Some("Bearer sk_test_platformsecret");
    let (status, body) = match (request.method.as_str(), request.path.as_str()) {
        _ if !authorized => (
            401,
            json!({ "error": { "message": "Invalid API Key provided" } }),
        ),
        ("GET", "/v1/account") => (
            200,
            json!({ "id": "acct_platform", "country": "US", "default_currency": "usd" }),
        ),
        ("POST", "/v1/accounts") => (200, json!({ "id": "acct_affiliate" })),
        ("POST", "/v1/account_links") => {
            (200, json!({ "url": "https://connect.stripe.test/onboard" }))
        }
        ("GET", "/v1/accounts/acct_affiliate") => (
            200,
            json!({ "id": "acct_affiliate", "capabilities": { "transfers": "active" } }),
        ),
        ("GET", "/v1/transfers") => {
            let groups = state.transfer_groups.lock().expect("transfer groups");
            let data: Vec<Value> = query
                .iter()
                .filter(|(key, value)| key == "transfer_group" && groups.contains(value))
                .map(|_| json!({ "id": "tr_1" }))
                .collect();
            (200, json!({ "data": data }))
        }
        ("POST", "/v1/transfers") => {
            if let Some(group) = request.form_value("transfer_group") {
                state
                    .transfer_groups
                    .lock()
                    .expect("transfer groups")
                    .push(group.to_string());
            }
            let lost = state
                .lost_answers
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                    left.checked_sub(1)
                })
                .is_ok();
            if lost {
                (500, json!({ "error": { "message": "try again" } }))
            } else {
                (200, json!({ "id": "tr_1" }))
            }
        }
        _ => (404, json!({ "error": { "message": "no such route" } })),
    };
    state.requests.lock().expect("stub requests").push(request);
    let body = body.to_string();
    let response = format!(
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await.ok()?;
    stream.flush().await.ok()
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(key, _)| key.trim().eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim())
}
