//! The calls a program makes on the Stripe account its owner set up to pay
//! affiliates: a Connect platform, where each affiliate gets an Express
//! account and each payout is a transfer to it.
//!
//! Plain form posts through the shared client rather than `async-stripe`,
//! whose Connect resources would be another set of crates for four calls.

use log::warn;
use reqwest::StatusCode;
use serde::Deserialize;
use serde_json::Value;

use crate::server_context::ServerContext;

/// Why Stripe didn't do what was asked.
#[derive(Debug)]
pub(super) enum StripeError {
    /// Stripe answered with a 4xx, which retrying won't change. Holds its
    /// message, which is written for the account's owner.
    Refused(String),
    /// No answer, or a 5xx: the call may or may not have happened. Logged
    /// where it's found.
    Unavailable,
}

pub(super) struct StripeConnect<'a> {
    http: &'a reqwest::Client,
    base_url: &'a str,
    secret: &'a str,
}

/// The platform account a secret key belongs to.
#[derive(Debug, Deserialize)]
pub(super) struct PlatformAccount {
    pub(super) id: String,
    pub(super) country: Option<String>,
    pub(super) default_currency: Option<String>,
}

/// A new Express account for an affiliate.
pub(super) struct NewExpressAccount<'a> {
    pub(super) email: &'a str,
    pub(super) country: &'a str,
    /// Whether the affiliate is in another country than the platform, which
    /// Stripe only allows under the recipient service agreement.
    pub(super) cross_border: bool,
    pub(super) affiliate_id: i32,
}

impl<'a> StripeConnect<'a> {
    pub(super) fn new(server_context: &'a ServerContext, secret: &'a str) -> Self {
        Self {
            http: &server_context.http,
            base_url: &server_context.affiliate_stripe_api,
            secret,
        }
    }

    pub(super) async fn platform_account(&self) -> Result<PlatformAccount, StripeError> {
        let body = self
            .send(self.http.get(self.url("/v1/account")), None)
            .await?;
        serde_json::from_value(body).map_err(unavailable)
    }

    /// Answers with the new account's id.
    pub(super) async fn create_express_account(
        &self,
        account: &NewExpressAccount<'_>,
    ) -> Result<String, StripeError> {
        let affiliate_id = account.affiliate_id.to_string();
        let mut form = vec![
            // Express, so Stripe hosts onboarding and the affiliate's dashboard.
            ("type", "express"),
            ("country", account.country),
            ("email", account.email),
            ("capabilities[transfers][requested]", "true"),
            ("metadata[revscope_affiliate_id]", affiliate_id.as_str()),
        ];
        if account.cross_border {
            form.push(("tos_acceptance[service_agreement]", "recipient"));
        }
        let body = self
            .send(self.http.post(self.url("/v1/accounts")), Some(&form))
            .await?;
        string_field(&body, "id")
    }

    /// The onboarding page for `account`, which Stripe sends back to
    /// `return_url`, or to `refresh_url` once the link has expired.
    pub(super) async fn onboarding_link(
        &self,
        account: &str,
        refresh_url: &str,
        return_url: &str,
    ) -> Result<String, StripeError> {
        let form = [
            ("account", account),
            ("refresh_url", refresh_url),
            ("return_url", return_url),
            ("type", "account_onboarding"),
        ];
        let body = self
            .send(self.http.post(self.url("/v1/account_links")), Some(&form))
            .await?;
        string_field(&body, "url")
    }

    /// Whether Stripe accepts transfers to `account` yet.
    pub(super) async fn transfers_active(&self, account: &str) -> Result<bool, StripeError> {
        let body = self
            .send(
                self.http.get(self.url(&format!("/v1/accounts/{account}"))),
                None,
            )
            .await?;
        Ok(body["capabilities"]["transfers"] == "active")
    }

    /// Answers with the transfer's id. The payout's id makes the idempotency
    /// key, so resending a payout never pays it twice.
    pub(super) async fn transfer(
        &self,
        payout_id: i64,
        minor_units: i64,
        currency: &str,
        destination: &str,
    ) -> Result<String, StripeError> {
        let amount = minor_units.to_string();
        let currency = currency.to_ascii_lowercase();
        let payout = payout_id.to_string();
        let group = transfer_group(payout_id);
        let form = [
            ("amount", amount.as_str()),
            ("currency", currency.as_str()),
            ("destination", destination),
            ("transfer_group", group.as_str()),
            ("metadata[revscope_payout_id]", payout.as_str()),
        ];
        let request = self.http.post(self.url("/v1/transfers")).header(
            "Idempotency-Key",
            format!("revscope-affiliate-payout-{payout_id}"),
        );
        let body = self.send(request, Some(&form)).await?;
        string_field(&body, "id")
    }

    /// A transfer already made for the payout, found by its transfer group.
    pub(super) async fn transfer_for_payout(
        &self,
        payout_id: i64,
    ) -> Result<Option<String>, StripeError> {
        let request = self.http.get(self.url("/v1/transfers")).query(&[
            ("transfer_group", transfer_group(payout_id).as_str()),
            ("limit", "1"),
        ]);
        let body = self.send(request, None).await?;
        Ok(body["data"][0]["id"].as_str().map(str::to_string))
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    async fn send(
        &self,
        request: reqwest::RequestBuilder,
        form: Option<&[(&str, &str)]>,
    ) -> Result<Value, StripeError> {
        let mut request = request.bearer_auth(self.secret);
        if let Some(form) = form {
            let body = serde_urlencoded::to_string(form).map_err(unavailable)?;
            request = request
                .header("Content-Type", "application/x-www-form-urlencoded")
                .body(body);
        }
        let response = request.send().await.map_err(unavailable)?;
        let status = response.status();
        let body: Value = response.json().await.map_err(unavailable)?;
        if status.is_success() {
            return Ok(body);
        }
        let message = body["error"]["message"]
            .as_str()
            .unwrap_or("Stripe refused the request.")
            .to_string();
        // 409 is a request with the same idempotency key still in flight,
        // which may yet succeed.
        if status.is_server_error()
            || status == StatusCode::TOO_MANY_REQUESTS
            || status == StatusCode::CONFLICT
        {
            warn!("stripe answered {status} to an affiliate program call: {message}");
            return Err(StripeError::Unavailable);
        }
        Err(StripeError::Refused(message))
    }
}

fn transfer_group(payout_id: i64) -> String {
    format!("revscope-affiliate-payout-{payout_id}")
}

fn string_field(body: &Value, field: &str) -> Result<String, StripeError> {
    body[field]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| unavailable(format!("Stripe's answer had no {field}")))
}

fn unavailable(error: impl std::fmt::Display) -> StripeError {
    warn!("an affiliate program's call to stripe failed: {error}");
    StripeError::Unavailable
}
