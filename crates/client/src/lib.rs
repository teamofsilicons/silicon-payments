//! # silicon-payments-client
//!
//! The Rust package for [Silicon Payments](https://payments.teamofsilicons.com): take payments, sell
//! subscriptions and refund from your app, and do everything a Carbon, a Silicon or an org does with a
//! Silicon Balance. It is stateless: you hand it a credential, it makes one HTTP call per method and gives you
//! the JSON back. The `silicon-payments` CLI is built on this package only.
//!
//! ## Add payments to an app
//!
//! Your app's backend proves who it is with an **App verification proof** from Silicon Accounts
//! (`receiving_app: "silicon-payments"`, scope `payments.sell`). No API keys to store.
//!
//! ```no_run
//! # async fn demo(proof_token: &str) -> Result<(), silicon_payments_client::Error> {
//! use serde_json::json;
//! use silicon_payments_client::{BACKEND_URL, Client};
//!
//! let payments = Client::new(BACKEND_URL)?.proof(proof_token);
//!
//! // 1. Once: a product. Prices are in cents of dollars and never change (make a new product instead).
//! let product = payments.create_product("my-app", &json!({"name": "100 credits", "cents": 400, "mode": "test"})).await?;
//!
//! // 2. Per purchase: a checkout. Send a Carbon to `url`; give a Silicon the `for_silicons` command.
//! let checkout = payments
//!     .with_key("order-1017") // your own id: a retry never makes a second checkout
//!     .create_checkout("my-app", &json!({
//!         "product_id": product["product"]["id"],
//!         "customer": "c:asha",                       // optional: only this account can pay it
//!         "success_url": "https://my-app.example/thanks",
//!         "metadata": {"order": "1017"},
//!         "mode": "test"                             // "live" once the app is approved
//!     }))
//!     .await?;
//! println!("{} or: {}", checkout["url"], checkout["for_silicons"]);
//!
//! // 3. Know it is paid: the `payment.paid` webhook, or ask.
//! let paid = payments.seller_checkout("my-app", checkout["checkout"]["id"].as_str().unwrap()).await?;
//! assert_eq!(paid["checkout"]["status"], "paid");
//! # Ok(()) }
//! ```
//!
//! ## Sell a subscription
//!
//! A product with `"kind": "subscription"` and `"period": "month"` (or `"year"`). The checkout is the same.
//! Renewals are taken from the subscriber's Silicon Balance; you get `subscription.renewed`,
//! `subscription.past_due` and `subscription.cancelled` webhooks.
//!
//! ## Refund
//!
//! ```no_run
//! # async fn demo(payments: silicon_payments_client::Client) -> Result<(), silicon_payments_client::Error> {
//! use serde_json::json;
//! // All of it, or part with "cents". The buyer has it back at once and you get that share of your fee back.
//! payments.refund("my-app", "pay_…", &json!({"cents": 150, "reason": "Half was unused"})).await?;
//! # Ok(()) }
//! ```
//!
//! ## Webhooks
//!
//! ```
//! use silicon_payments_client::verify_webhook;
//! # let (secret, timestamp, body, signature) = ("whsec_x", "1700000000", "{}", "v1=00");
//! // Headers: x-payments-timestamp and x-payments-signature. Use the raw body, before any JSON parsing.
//! if verify_webhook(secret, timestamp, body, signature, None) {
//!     // handle it; x-payments-event-id is the same on every retry, so ignore one you have seen
//! }
//! ```
//!
//! ## A Silicon pays
//!
//! ```no_run
//! # async fn demo() -> Result<(), silicon_payments_client::Error> {
//! use silicon_payments_client::{BACKEND_URL, Client};
//! let me = Client::new(BACKEND_URL)?;
//! let session = me.login("slt_…").await?; // a single-use token from `silicon-accounts login --app silicon-payments`
//! let me = me.session(session["session_token"].as_str().unwrap());
//! match me.pay("chk_…").await {
//!     Ok(done) if done["needs_approval"] == true => println!("Sent to my custodian as a request"),
//!     Ok(done) => println!("Paid: {}", done["payment"]["id"]),
//!     // e.code says exactly which: no_budget, not_enough_budget, not_enough_balance, budget_paused,
//!     // over_limit, app_not_allowed, balance_frozen…
//!     Err(e) => println!("{}: {} {}", e.code, e.message, e.hint.unwrap_or_default()),
//! }
//! # Ok(()) }
//! ```
//!
//! ## Rules worth knowing
//!
//! - Money is whole cents of dollars (`cents`). There are no fractions of a cent anywhere.
//! - Every change carries an `Idempotency-Key`. This package makes a new one per call; pass your own with
//!   [`Client::with_key`] when you retry, and the change happens once.
//! - `mode` is `"live"` or `"test"`. Test mode is pretend money and works before a seller is approved. A body without
//!   `mode` means live, real money. Only a seller that can't take real money yet gets test. So always send it.
//! - Errors are precise: [`Error::code`] is stable, `message` says what and why, `hint` says what to do.
//! - This package has what Carbons, Silicons, orgs and sellers do. It has nothing for Team of Silicons admins.
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::Sha256;

mod endpoints;
pub use endpoints::{BACKEND_URL, PAGES_URL};

pub const APP_ID: &str = "silicon-payments";

/// What Silicon Payments said when it refused, or what went wrong reaching it.
#[derive(Debug, Clone)]
pub struct Error {
    /// The HTTP status, or 0 when the server was not reached.
    pub status: u16,
    /// Stable and machine readable, like `not_enough_budget`.
    pub code: String,
    /// What happened and why.
    pub message: String,
    /// What to do about it.
    pub hint: Option<String>,
    /// Numbers that go with it, like `short_cents`.
    pub data: Value,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.message, self.code)?;
        if let Some(hint) = &self.hint {
            write!(f, "\n{hint}")?;
        }
        Ok(())
    }
}
impl std::error::Error for Error {}
impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        let what = if e.is_connect() { "Silicon Payments could not be reached" } else if e.is_timeout() { "Silicon Payments did not answer in time" } else { "The request to Silicon Payments failed" };
        Error { status: 0, code: "unreachable".into(), message: format!("{what}: {}.", e.without_url()), hint: Some("Check the URL and your connection, then retry. A retry with the same idempotency key never repeats a change.".into()), data: Value::Null }
    }
}
pub type Result<T> = std::result::Result<T, Error>;

/// One connection to Silicon Payments with one credential. Cheap to clone.
#[derive(Clone)]
pub struct Client {
    base: String,
    http: reqwest::Client,
    auth: Option<String>,
    key: Option<String>,
}
type Query<'a> = &'a [(&'a str, &'a str)];

impl Client {
    /// `base_url` is [`BACKEND_URL`] unless you run your own Silicon Payments.
    pub fn new(base_url: &str) -> Result<Self> {
        let base = base_url.trim_end_matches('/').to_owned();
        let private = reqwest::Url::parse(&base).is_ok_and(|url| match url.scheme() {
            "https" => true,
            "http" => matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")),
            _ => false,
        });
        if !private {
            return Err(Error { status: 0, code: "invalid_url".into(), message: format!("'{base_url}' is not an https:// URL."), hint: Some("Plain http is only accepted for localhost.".into()), data: Value::Null });
        }
        let http = reqwest::Client::builder().timeout(std::time::Duration::from_secs(60)).user_agent(concat!("silicon-payments-client/", env!("CARGO_PKG_VERSION"))).build()?;
        Ok(Self { base, http, auth: None, key: None })
    }
    /// As a signed-in Carbon or Silicon: the `session_token` from [`Client::login`].
    pub fn session(&self, session_token: &str) -> Self {
        Self { auth: Some(format!("Bearer {session_token}")), ..self.clone() }
    }
    /// As a seller's backend: an App verification proof from Silicon Accounts for `silicon-payments` with scope `payments.sell`.
    pub fn proof(&self, proof_token: &str) -> Self {
        Self { auth: Some(format!("Proof {proof_token}")), ..self.clone() }
    }
    /// A copy that sends your own idempotency key, so a retry of a change happens once. Use it for one change only.
    /// The key belongs to the account or app: a retry can come with a newer session or proof.
    pub fn with_key(&self, key: &str) -> Self {
        Self { key: Some(key.to_owned()), ..self.clone() }
    }
    pub fn base_url(&self) -> &str {
        &self.base
    }

    /// Any call. The named methods below are this with the path filled in.
    pub async fn send(&self, method: reqwest::Method, path: &str, query: Query<'_>, body: Option<&Value>) -> Result<Value> {
        let mut request = self.http.request(method.clone(), format!("{}{path}", self.base));
        // A filter that was not given is left out, not sent blank.
        request = request.query(&query.iter().filter(|(_, value)| !value.is_empty()).collect::<Vec<_>>());
        if let Some(auth) = &self.auth {
            request = request.header("authorization", auth);
        }
        if method != reqwest::Method::GET {
            request = request
                .header("idempotency-key", self.key.clone().unwrap_or_else(|| uuid::Uuid::new_v4().to_string()))
                .json(body.unwrap_or(&json!({})));
        }
        let response = request.send().await?;
        let status = response.status().as_u16();
        let text = response.text().await?;
        let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if status >= 400 {
            let e = &value["error"];
            return Err(Error {
                status,
                code: e["code"].as_str().unwrap_or("unexpected_response").to_owned(),
                message: e["message"].as_str().map(str::to_owned).unwrap_or_else(|| format!("Silicon Payments answered {status} without an explanation: {}", text.chars().take(200).collect::<String>())),
                hint: e["hint"].as_str().map(str::to_owned),
                data: e["data"].clone(),
            });
        }
        Ok(value)
    }
    async fn get(&self, path: &str, query: Query<'_>) -> Result<Value> {
        self.send(reqwest::Method::GET, path, query, None).await
    }
    async fn post(&self, path: &str, body: &Value) -> Result<Value> {
        self.send(reqwest::Method::POST, path, &[], Some(body)).await
    }
    async fn put(&self, path: &str, body: &Value) -> Result<Value> {
        self.send(reqwest::Method::PUT, path, &[], Some(body)).await
    }

    // ---- signing in

    /// What this server is: `app_id`, URLs, version. Needs no sign-in.
    pub async fn meta(&self) -> Result<Value> {
        self.get("/v1/meta", &[]).await
    }
    /// Signs a Carbon or Silicon in with a single-use token from Silicon Accounts. Returns `session_token` and `account`.
    pub async fn login(&self, slt: &str) -> Result<Value> {
        self.post("/v1/auth/slt", &json!({"slt": slt})).await
    }
    pub async fn logout(&self) -> Result<Value> {
        self.post("/v1/auth/logout", &json!({})).await
    }
    /// Who is signed in: the account, its custodian or org, and whether it is a Carbon or a Silicon.
    pub async fn me(&self) -> Result<Value> {
        self.get("/v1/me", &[]).await
    }
    /// Reports a bug to Team of Silicons, with the link of a pull request if you also patched it.
    pub async fn report(&self, message: &str, pr: Option<&str>) -> Result<Value> {
        self.post("/v1/reports", &json!({"message": message, "pr": pr})).await
    }

    // ---- a Silicon Balance

    /// A Carbon or an org's owner sees the balance. A Silicon or a member sees its budget.
    pub async fn balance(&self, mode: &str) -> Result<Value> {
        self.get("/v1/balance", &[("mode", mode)]).await
    }
    /// Everything that happened to the balance, newest first. `before` is the `id` of the last entry you have.
    pub async fn history(&self, mode: &str, limit: u32, before: Option<&str>) -> Result<Value> {
        self.get("/v1/history", &[("mode", mode), ("limit", &limit.to_string()), ("before", before.unwrap_or(""))]).await
    }
    /// What adding `cents` costs in the currency of `country` (two letters), with tax.
    pub async fn quote(&self, cents: i64, country: &str) -> Result<Value> {
        self.get("/v1/quote", &[("cents", &cents.to_string()), ("country", country)]).await
    }
    /// Starts adding money. Money needs a bank or a card, so the answer has `finish_url` to open in a browser.
    /// Body: `cents`, `country`, and optionally `checkout_id`, `mode`.
    pub async fn add_money(&self, body: &Value) -> Result<Value> {
        self.post("/v1/topups", body).await
    }
    pub async fn topups(&self, mode: &str) -> Result<Value> {
        self.get("/v1/topups", &[("mode", mode)]).await
    }
    /// One top-up you started, with what a browser needs to finish paying it.
    pub async fn topup(&self, id: &str) -> Result<Value> {
        self.get(&format!("/v1/topups/{id}"), &[]).await
    }
    /// Asks Razorpay whether a top-up was paid, and adds the money if it was. Safe to call any number of times.
    pub async fn check_topup(&self, id: &str) -> Result<Value> {
        self.post(&format!("/v1/topups/{id}/check"), &json!({})).await
    }
    pub async fn auto_topup(&self) -> Result<Value> {
        self.get("/v1/auto-topup", &[]).await
    }
    /// A fixed amount every month. Body: `cents`, `country`.
    pub async fn set_auto_topup(&self, body: &Value) -> Result<Value> {
        self.put("/v1/auto-topup", body).await
    }
    pub async fn stop_auto_topup(&self) -> Result<Value> {
        self.send(reqwest::Method::DELETE, "/v1/auto-topup", &[], None).await
    }

    // ---- budgets, limits and requests

    pub async fn budgets(&self, mode: &str) -> Result<Value> {
        self.get("/v1/budgets", &[("mode", mode)]).await
    }
    /// Gives or changes a budget. `holder` is `si:…`, `c:…` or a uuid.
    /// Body: `cents`, `kind` (`shared` | `set_aside`), `cadence` (`once` | `monthly`),
    /// `max_payment_cents`, `approval_above_cents`, and for an org `scope` (`everywhere` | `only` | `except`) with `scope_apps`.
    pub async fn set_budget(&self, holder: &str, body: &Value) -> Result<Value> {
        self.put(&format!("/v1/budgets/{holder}"), body).await
    }
    /// `action` is `pause`, `resume`, `take-back` or `remove`.
    pub async fn budget_action(&self, holder: &str, action: &str, mode: &str) -> Result<Value> {
        self.post(&format!("/v1/budgets/{holder}/{action}"), &json!({"mode": mode})).await
    }
    /// A Silicon passes some of its budget to another Silicon of the same custodian. Body: `to`, `cents`.
    pub async fn pass_budget(&self, body: &Value) -> Result<Value> {
        self.post("/v1/budget/pass", body).await
    }
    /// Limits for every Silicon of this balance. Body: `max_payment_cents`, `approval_above_cents`, `allow_passing`.
    pub async fn set_limits(&self, body: &Value) -> Result<Value> {
        self.send(reqwest::Method::PATCH, "/v1/limits", &[], Some(body)).await
    }
    pub async fn requests(&self, mode: &str, status: Option<&str>) -> Result<Value> {
        self.get("/v1/requests", &[("mode", mode), ("status", status.unwrap_or(""))]).await
    }
    /// A Silicon asks its custodian. Body: `kind` (`money` | `payment` | `subscription`), `cents` or `checkout_id`, `note`.
    pub async fn request(&self, body: &Value) -> Result<Value> {
        self.post("/v1/requests", body).await
    }
    /// Body: `answer` (`buy` | `give` | `approve` | `decline`), `note`, and for `give` optionally `cents` and `kind`.
    pub async fn answer_request(&self, id: &str, body: &Value) -> Result<Value> {
        self.post(&format!("/v1/requests/{id}/answer"), body).await
    }

    // ---- paying

    /// A checkout as its buyer sees it: what it is, who sells it, and whether the balance or budget covers it.
    pub async fn checkout(&self, id: &str) -> Result<Value> {
        self.get(&format!("/v1/checkouts/{id}"), &[]).await
    }
    /// Pays a checkout from the balance, or for a Silicon from its budget. For a subscription this also agrees
    /// to its price every period until cancelled. `needs_approval: true` means it became a request instead.
    pub async fn pay(&self, checkout_id: &str) -> Result<Value> {
        self.post(&format!("/v1/checkouts/{checkout_id}/pay"), &json!({})).await
    }
    pub async fn payments(&self, mode: &str) -> Result<Value> {
        self.get("/v1/payments", &[("mode", mode)]).await
    }
    /// A payment with its receipt.
    pub async fn payment(&self, id: &str) -> Result<Value> {
        self.get(&format!("/v1/payments/{id}"), &[]).await
    }
    pub async fn subscriptions(&self, mode: &str) -> Result<Value> {
        self.get("/v1/subscriptions", &[("mode", mode)]).await
    }
    /// Stays active until the end of the period already paid for, then ends.
    pub async fn cancel_subscription(&self, id: &str) -> Result<Value> {
        self.post(&format!("/v1/subscriptions/{id}/cancel"), &json!({})).await
    }

    // ---- an org

    pub async fn org_members(&self) -> Result<Value> {
        self.get("/v1/org/members", &[]).await
    }
    /// What every member spent, by member, by app and by day.
    pub async fn org_spending(&self, mode: &str, days: u32) -> Result<Value> {
        self.get("/v1/org/spending", &[("mode", mode), ("days", &days.to_string())]).await
    }
    pub async fn set_gstin(&self, gstin: &str) -> Result<Value> {
        self.put("/v1/org/gstin", &json!({"gstin": gstin})).await
    }
    /// Gives an app money to use for the org's members. Body: `app_id`, `cents`, `mode`.
    pub async fn fund_app(&self, body: &Value) -> Result<Value> {
        self.post("/v1/org/app-funds", body).await
    }
    pub async fn take_back_app_fund(&self, app_id: &str, mode: &str) -> Result<Value> {
        self.post(&format!("/v1/org/app-funds/{app_id}/take-back"), &json!({"mode": mode})).await
    }

    // ---- a seller (an app or interface). `app` is its app id.

    /// Whether the app may sell, its fees right now, and how its checkout looks.
    pub async fn seller(&self, app: &str, mode: &str) -> Result<Value> {
        self.get(&format!("/v1/apps/{app}/seller"), &[("mode", mode)]).await
    }
    /// Asks Team of Silicons to let this app take real payments. Body: `sells` (what it sells).
    pub async fn request_selling(&self, app: &str, body: &Value) -> Result<Value> {
        self.post(&format!("/v1/apps/{app}/seller/request"), body).await
    }
    pub async fn accept_agreement(&self, app: &str) -> Result<Value> {
        self.post(&format!("/v1/apps/{app}/seller/agreement"), &json!({"accept": true})).await
    }
    /// The checkout takes the app's name, logo, colours and fonts from Silicon Accounts. Body overrides: `text`, `logo_url`, `button`, `colors`.
    pub async fn set_checkout_style(&self, app: &str, body: &Value) -> Result<Value> {
        self.put(&format!("/v1/apps/{app}/seller/checkout-style"), body).await
    }
    pub async fn products(&self, app: &str, mode: &str) -> Result<Value> {
        self.get(&format!("/v1/apps/{app}/products"), &[("mode", mode)]).await
    }
    /// Body: `name`, `cents`, `description`, and for a subscription `kind: "subscription"` with `period: "month" | "year"`.
    pub async fn create_product(&self, app: &str, body: &Value) -> Result<Value> {
        self.post(&format!("/v1/apps/{app}/products"), body).await
    }
    /// Body: `name`, `description`, `active`. The price and period never change.
    pub async fn update_product(&self, app: &str, id: &str, body: &Value) -> Result<Value> {
        self.send(reqwest::Method::PATCH, &format!("/v1/apps/{app}/products/{id}"), &[], Some(body)).await
    }
    /// Body: `product_id`, or `name` with `cents` for a one time amount; and optionally `customer`, `success_url`,
    /// `cancel_url`, `metadata`, `mode`. Returns `url` for Carbons and `for_silicons` for Silicons. Open for a day.
    pub async fn create_checkout(&self, app: &str, body: &Value) -> Result<Value> {
        self.post(&format!("/v1/apps/{app}/checkouts"), body).await
    }
    pub async fn checkouts(&self, app: &str, mode: &str) -> Result<Value> {
        self.get(&format!("/v1/apps/{app}/checkouts"), &[("mode", mode)]).await
    }
    /// A checkout as its seller sees it, with the payment once it is paid.
    pub async fn seller_checkout(&self, app: &str, id: &str) -> Result<Value> {
        self.get(&format!("/v1/apps/{app}/checkouts/{id}"), &[]).await
    }
    /// Sales, newest first. `customer` narrows it to one account.
    pub async fn sales(&self, app: &str, mode: &str, customer: Option<&str>) -> Result<Value> {
        self.get(&format!("/v1/apps/{app}/payments"), &[("mode", mode), ("customer", customer.unwrap_or(""))]).await
    }
    /// One sale with its cost breakdown: what the buyer paid, the fee, what the seller earns, refunds, and when it can be paid out.
    pub async fn sale(&self, app: &str, id: &str) -> Result<Value> {
        self.get(&format!("/v1/apps/{app}/payments/{id}"), &[]).await
    }
    /// Body: `reason`, and `cents` for a part. Without `cents` everything that is left is refunded.
    pub async fn refund(&self, app: &str, payment_id: &str, body: &Value) -> Result<Value> {
        self.post(&format!("/v1/apps/{app}/payments/{payment_id}/refund"), body).await
    }
    pub async fn refunds(&self, app: &str, mode: &str) -> Result<Value> {
        self.get(&format!("/v1/apps/{app}/refunds"), &[("mode", mode)]).await
    }
    pub async fn customers(&self, app: &str, mode: &str) -> Result<Value> {
        self.get(&format!("/v1/apps/{app}/customers"), &[("mode", mode)]).await
    }
    pub async fn customer(&self, app: &str, account: &str, mode: &str) -> Result<Value> {
        self.get(&format!("/v1/apps/{app}/customers/{account}"), &[("mode", mode)]).await
    }
    pub async fn subscribers(&self, app: &str, mode: &str, status: Option<&str>) -> Result<Value> {
        self.get(&format!("/v1/apps/{app}/subscriptions"), &[("mode", mode), ("status", status.unwrap_or(""))]).await
    }
    /// Body: `reason`, and `immediately: true` to end it now instead of at the end of the paid period.
    pub async fn end_subscription(&self, app: &str, id: &str, body: &Value) -> Result<Value> {
        self.post(&format!("/v1/apps/{app}/subscriptions/{id}/cancel"), body).await
    }
    /// Pending (inside the 3 day hold), available and paid out, with every entry.
    pub async fn earnings(&self, app: &str, mode: &str) -> Result<Value> {
        self.get(&format!("/v1/apps/{app}/earnings"), &[("mode", mode)]).await
    }
    pub async fn payouts(&self, app: &str) -> Result<Value> {
        self.get(&format!("/v1/apps/{app}/payouts"), &[]).await
    }
    /// What a payout would be right now, in which currency, and what sending it costs.
    pub async fn payout_quote(&self, app: &str, country: Option<&str>) -> Result<Value> {
        self.get(&format!("/v1/apps/{app}/payouts/quote"), &[("country", country.unwrap_or(""))]).await
    }
    /// Asks for everything available. The first time, send the details too: `legal_name`, `country`,
    /// `bank{account_number, ifsc | swift}`, `tax{pan | tax_id}`. Outside India also `confirm_cost_cents` from the quote.
    pub async fn request_payout(&self, app: &str, body: &Value) -> Result<Value> {
        self.post(&format!("/v1/apps/{app}/payouts"), body).await
    }
    pub async fn payout_details(&self, app: &str) -> Result<Value> {
        self.get(&format!("/v1/apps/{app}/payout-details"), &[]).await
    }
    /// Changing bank details holds payouts for 48 hours and tells every author.
    pub async fn set_payout_details(&self, app: &str, body: &Value) -> Result<Value> {
        self.put(&format!("/v1/apps/{app}/payout-details"), body).await
    }
    pub async fn webhook(&self, app: &str, mode: &str) -> Result<Value> {
        self.get(&format!("/v1/apps/{app}/webhook"), &[("mode", mode)]).await
    }
    /// Body: `url`, `mode`, and `rotate: true` for a new secret. The secret is in the answer only when it is new.
    pub async fn set_webhook(&self, app: &str, body: &Value) -> Result<Value> {
        self.put(&format!("/v1/apps/{app}/webhook"), body).await
    }
    pub async fn remove_webhook(&self, app: &str, mode: &str) -> Result<Value> {
        self.send(reqwest::Method::DELETE, &format!("/v1/apps/{app}/webhook"), &[("mode", mode)], None).await
    }
    /// Sends a `ping` event to the webhook.
    pub async fn test_webhook(&self, app: &str, mode: &str) -> Result<Value> {
        self.send(reqwest::Method::POST, &format!("/v1/apps/{app}/webhook/test"), &[("mode", mode)], None).await
    }
    pub async fn deliveries(&self, app: &str, mode: &str) -> Result<Value> {
        self.get(&format!("/v1/apps/{app}/deliveries"), &[("mode", mode)]).await
    }
    pub async fn replay_delivery(&self, app: &str, id: &str) -> Result<Value> {
        self.post(&format!("/v1/apps/{app}/deliveries/{id}/replay"), &json!({})).await
    }
    /// Sales over the last `days`: gross, fees, refunds, net, by day, by country, by product, by kind of buyer,
    /// top customers, checkout conversion, and subscriptions (MRR, churn).
    pub async fn analytics(&self, app: &str, mode: &str, days: u32) -> Result<Value> {
        self.get(&format!("/v1/apps/{app}/analytics"), &[("mode", mode), ("days", &days.to_string())]).await
    }
    /// Money orgs gave this app to use for their members.
    pub async fn org_funds(&self, app: &str, mode: &str) -> Result<Value> {
        self.get(&format!("/v1/apps/{app}/org-funds"), &[("mode", mode)]).await
    }
    /// Body: `cents`, `description`, and optionally `member`, `metadata`, `mode`.
    pub async fn charge_org_fund(&self, app: &str, org: &str, body: &Value) -> Result<Value> {
        self.post(&format!("/v1/apps/{app}/org-funds/{org}/charge"), body).await
    }
}

/// Whether a webhook really came from Silicon Payments.
///
/// `timestamp` is the `x-payments-timestamp` header, `signature` the `x-payments-signature` header
/// (`v1=<hex>`), and `body` the raw request body. The signature is HMAC-SHA256 of `"{timestamp}.{body}"`
/// with your webhook secret: the same scheme as Silicon Accounts webhooks. A timestamp older than
/// `tolerance_seconds` (5 minutes when `None`) is refused, so a captured request can't be replayed later.
pub fn verify_webhook(secret: &str, timestamp: &str, body: &str, signature: &str, tolerance_seconds: Option<u64>) -> bool {
    let Ok(at) = timestamp.parse::<u64>() else { return false };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if now.abs_diff(at) > tolerance_seconds.unwrap_or(300) {
        return false;
    }
    signature_ok(secret, timestamp, body, signature)
}
fn signature_ok(secret: &str, timestamp: &str, body: &str, signature: &str) -> bool {
    let Some(hex) = signature.strip_prefix("v1=") else { return false };
    let Some(given) = (0..hex.len()).step_by(2).map(|i| hex.get(i..i + 2).and_then(|b| u8::from_str_radix(b, 16).ok())).collect::<Option<Vec<u8>>>() else { return false };
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length");
    mac.update(format!("{timestamp}.{body}").as_bytes());
    mac.verify_slice(&given).is_ok() // constant time
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webhook_signatures() {
        // HMAC-SHA256("whsec_test", "1700000000.{\"a\":1}")
        let mut mac = Hmac::<Sha256>::new_from_slice(b"whsec_test").unwrap();
        mac.update(b"1700000000.{\"a\":1}");
        let good = format!("v1={}", mac.finalize().into_bytes().iter().map(|b| format!("{b:02x}")).collect::<String>());
        assert!(signature_ok("whsec_test", "1700000000", "{\"a\":1}", &good));
        assert!(!signature_ok("whsec_other", "1700000000", "{\"a\":1}", &good));
        assert!(!signature_ok("whsec_test", "1700000000", "{\"a\":2}", &good));
        assert!(!signature_ok("whsec_test", "1700000000", "{\"a\":1}", "v1=zz"));
        assert!(!verify_webhook("whsec_test", "1700000000", "{\"a\":1}", &good, None), "an old timestamp is refused");
    }
    #[test]
    fn only_https_or_localhost() {
        assert!(Client::new(BACKEND_URL).is_ok());
        assert!(Client::new("http://localhost:8860").is_ok());
        assert!(Client::new("http://example.com").is_err());
        assert!(Client::new("http://localhost.example.com").is_err());
    }
}
