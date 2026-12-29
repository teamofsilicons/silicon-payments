//! What Carbons, Silicons and orgs do: see a balance, add money, give budgets, pay, subscribe, ask.
use super::*;
use crate::auth::{Actor, actor, read};
use crate::ledger::{self, Balance, Buyer, Entry, Source};
use crate::notify::{owners, tell};
use axum::{
    extract::{Path, Query},
    routing::{patch, put},
};
use std::collections::HashMap;

pub type Q = Query<HashMap<String, String>>;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/v1/balance", read(get_balance))
        .route("/v1/history", read(history))
        .route("/v1/quote", read(quote))
        .route("/v1/topups", read(topups).post(create_topup))
        .route("/v1/topups/{id}", read(get_topup))
        .route("/v1/topups/{id}/confirm", post(confirm_topup))
        .route("/v1/topups/{id}/check", post(check_topup))
        .route("/v1/razorpay/webhook", post(razorpay_webhook))
        .route("/v1/auto-topup", read(get_auto_topup).put(set_auto_topup).delete(stop_auto_topup))
        .route("/v1/people", read(people))
        .route("/v1/budgets", read(budgets))
        .route("/v1/budgets/{holder}", put(put_budget))
        .route("/v1/budgets/{holder}/{action}", post(budget_action))
        .route("/v1/budget/pass", post(pass_budget))
        .route("/v1/limits", patch(set_limits))
        .route("/v1/requests", read(requests).post(make_request))
        .route("/v1/requests/{id}/answer", post(answer_request))
        .route("/v1/subscriptions", read(subscriptions))
        .route("/v1/subscriptions/{id}/cancel", post(cancel_subscription))
        .route("/v1/checkouts/{id}", read(get_checkout))
        .route("/v1/checkouts/{id}/pay", post(pay_checkout))
        .route("/v1/payments", read(payments))
        .route("/v1/payments/{id}", read(payment))
        .route("/v1/org/members", read(org_members))
        .route("/v1/org/spending", read(org_spending))
        .route("/v1/org/gstin", put(set_gstin))
        .route("/v1/org/app-funds", post(fund_app))
        .route("/v1/org/app-funds/{app_id}/take-back", post(unfund_app))
        .route("/v1/reports", post(report))
}

pub fn mode_of(q: &HashMap<String, String>) -> Result<&str> {
    match q.get("mode").map(String::as_str) {
        None | Some("live") => Ok("live"),
        Some("test") => Ok("test"),
        Some(other) => Err(invalid(format!("mode '{other}' is not 'live' or 'test'."))),
    }
}
/// For the few changes that have no body of their own: the mode from the body when there is one, else from the query.
fn mode_either<'a>(q: &'a HashMap<String, String>, body: &'a Option<Json<Value>>) -> Result<&'a str> {
    match body {
        Some(Json(b)) if b.get("mode").is_some() => body_mode(b),
        _ => mode_of(q),
    }
}
fn body_mode(body: &Value) -> Result<&str> {
    match body["mode"].as_str() {
        None | Some("live") => Ok("live"),
        Some("test") => Ok("test"),
        Some(other) => Err(invalid(format!("mode '{other}' is not 'live' or 'test'."))),
    }
}
pub fn limit_of(q: &HashMap<String, String>) -> i64 {
    q.get("limit").and_then(|l| l.parse().ok()).unwrap_or(50).clamp(1, 500)
}
/// The balance this account manages: a Carbon their own, an org's owners and admins the org's.
async fn managed(tx: &mut Tx<'_>, a: &Actor, mode: &str) -> Result<Balance> {
    match (&a.org, a.silicon) {
        (_, true) => Err(Error::new(403, "carbon_only", "A Silicon never has a balance of its own: it spends through the budget its custodian gives it.")
            .hint("See your budget with `silicon-payments balance`. Ask for more with `silicon-payments requests money AMOUNT`.")),
        (Some(org), _) if org.admin => ledger::balance(tx, "org", &org.id, mode).await,
        (Some(org), _) => Err(Error::new(403, "org_admin_only", format!("Only the owners and admins of {} manage its Silicon Balance.", org.name))),
        (None, _) => ledger::balance(tx, "carbon", &a.uuid, mode).await,
    }
}
async fn list(db: &PgPool, sql: &str, binds: &[&str], limit: i64) -> Result<Vec<Value>> {
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()));
    for bind in binds {
        query = query.bind(*bind);
    }
    Ok(rows_json(&query.bind(limit).fetch_all(db).await?))
}
fn buyer_of(a: &Actor) -> Buyer<'_> {
    Buyer { uuid: &a.uuid, kind: a.kind(), label: &a.id }
}

async fn get_balance(State(app): State<App>, h: HeaderMap, Query(q): Q) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let mode = mode_of(&q)?;
    let mut tx = app.db.begin().await?;
    let src = ledger::source(&mut tx, &a, mode).await?;
    let out = if src.needs_budget {
        // A Silicon sees its budget as the balance it can spend.
        let left = src.budget.as_ref().map_or(0, |b| if b.status == "active" && !b.frozen { b.left() } else { 0 });
        let spendable = if src.budget.as_ref().is_some_and(|b| b.set_aside()) { left } else { left.min(src.balance.cents) };
        json!({"view":"budget","mode":mode,"spendable_cents":spendable,"budget":src.budget,
            "budget_left_cents":src.budget.as_ref().map(|b| b.left()),
            "pays_from": match &a.org { Some(o) => json!({"org_id":o.id,"name":o.name}),
                None => json!({"custodian": auth::label(&mut *tx, a.custodian.as_deref().unwrap_or_default()).await}) },
            "limits":{"max_payment_cents":src.budget.as_ref().and_then(|b| b.max_payment_cents).or(src.balance.max_payment_cents),
                "approval_above_cents":src.budget.as_ref().and_then(|b| b.approval_above_cents).or(src.balance.approval_above_cents),
                "can_pass_budget":src.balance.allow_passing}})
    } else {
        let set_aside: Vec<Value> = rows_json(
            &sqlx::query("SELECT jsonb_build_object('budget_id',b.id,'holder',b.holder,'holder_id',COALESCE(i.public_id,b.holder),'cents',b.held_cents) \
                FROM budgets b LEFT JOIN identities i ON i.uuid=b.holder WHERE b.balance_id=$1 AND b.status<>'removed' AND b.kind='set_aside' AND b.held_cents>0 ORDER BY b.created_at")
                .bind(&src.balance.id).fetch_all(&mut *tx).await?,
        );
        let app_funds: Vec<Value> = rows_json(
            &sqlx::query("SELECT jsonb_build_object('app_id',app_id,'cents',cents) FROM app_funds WHERE balance_id=$1 AND cents>0 ORDER BY app_id")
                .bind(&src.balance.id).fetch_all(&mut *tx).await?,
        );
        let held: i64 = set_aside.iter().chain(&app_funds).filter_map(|s| s["cents"].as_i64()).sum();
        json!({"view":"balance","mode":mode,"balance_id":src.balance.id,"owner": match &a.org { Some(o) => json!({"org_id":o.id,"name":o.name}), None => json!({"id":a.id}) },
            "spendable_cents":src.balance.cents,"set_aside":set_aside,"app_funds":app_funds,"total_cents":src.balance.cents+held,
            "country":src.balance.country,"gstin":src.balance.gstin,"frozen":src.balance.frozen,
            "limits":{"max_payment_cents":src.balance.max_payment_cents,"approval_above_cents":src.balance.approval_above_cents,"allow_passing":src.balance.allow_passing}})
    };
    tx.commit().await?;
    Ok(Json(out))
}

async fn history(State(app): State<App>, h: HeaderMap, Query(q): Q) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let mut tx = app.db.begin().await?;
    let src = ledger::source(&mut tx, &a, mode_of(&q)?).await?;
    tx.commit().await?;
    let before = q.get("before").and_then(|b| b.parse::<i64>().ok()).unwrap_or(i64::MAX).to_string();
    // A Silicon sees what was about it; whoever manages the balance sees everything on it, with each Silicon's si:id.
    let items = list(&app.db,
        "SELECT to_jsonb(x) - 'actor' || jsonb_build_object('subject_id',(SELECT public_id FROM identities WHERE uuid=x.subject)) FROM history x \
         WHERE balance_id=$1 AND ($2='' OR subject=$2) AND id<$3::bigint ORDER BY id DESC LIMIT $4",
        &[&src.balance.id, if src.needs_budget { &a.uuid } else { "" }, &before], limit_of(&q)).await?;
    Ok(Json(for_buyer(json!({"items":items}))))
}

/// What `cents` dollars cost in the buyer's own currency at today's rate, before they pay.
async fn quote(State(app): State<App>, h: HeaderMap, Query(q): Q) -> Result<Json<Value>> {
    actor(&app, &h).await?;
    let cents = q.get("cents").and_then(|c| c.parse::<i64>().ok()).filter(|c| (1..=100_000_000).contains(c)).ok_or_else(|| invalid("cents is required: a whole number from 1 to 100000000."))?;
    let country = country_of(q.get("country").map(String::as_str))?;
    Ok(Json(price(&app, cents, &country).await?))
}
pub fn country_of(country: Option<&str>) -> Result<String> {
    country
        .map(|c| c.trim().to_ascii_uppercase())
        .filter(|c| c.len() == 2 && c.chars().all(|ch| ch.is_ascii_alphabetic()))
        .ok_or_else(|| invalid("country is required: the two letter code of the country you pay from, like IN or US."))
}
async fn price(app: &App, cents: i64, country: &str) -> Result<Value> {
    let currency = money::currency_for(country);
    let rate = app.fx(currency).await?;
    let (paid, tax) = money::charge(cents, rate, currency, country);
    Ok(json!({"cents":cents,"country":country,"currency":currency,"fx_rate":rate,"paid_minor":paid,"tax_minor":tax,
        "you_pay":money::format_minor(paid, currency),"tax":money::format_minor(tax, currency),
        "tax_label": if tax > 0 { "GST 18%" } else { "" },
        "max_minor": (currency == "INR").then_some(money::RAZORPAY_MAX_PAISE)}))
}

async fn topups(State(app): State<App>, h: HeaderMap, Query(q): Q) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let mut tx = app.db.begin().await?;
    let balance = managed(&mut tx, &a, mode_of(&q)?).await?;
    tx.commit().await?;
    let items = list(&app.db, "SELECT to_jsonb(t) - 'rzp_customer_id' FROM topups t WHERE balance_id=$1 ORDER BY created_at DESC LIMIT $2", &[&balance.id], limit_of(&q)).await?;
    Ok(Json(for_buyer(json!({"items":items}))))
}

/// Starts adding money. In test mode the pretend money is there at once. Otherwise the answer carries what
/// Razorpay's checkout needs, and the money shows only after Razorpay confirms the payment.
async fn create_topup(State(app): State<App>, h: HeaderMap, Json(body): Json<Value>) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    a.require_carbon("add money")?;
    let mut mode = body_mode(&body)?.to_owned();
    let mut tx = app.db.begin().await?;
    let checkout = match body["checkout_id"].as_str() {
        Some(id) => {
            let c = sqlx::query("SELECT c.name,c.cents,c.kind,c.period,c.mode,c.status,c.customer,s.status AS seller FROM checkouts c LEFT JOIN sellers s ON s.app_id=c.app_id WHERE c.id=$1").bind(id).fetch_optional(&mut *tx).await?
                .ok_or_else(|| Error::new(404, "checkout_not_found", "That checkout does not exist."))?;
            if c.get::<String, _>("status") != "open" {
                return Err(Error::new(409, "checkout_not_open", "This checkout is already paid or no longer open. Nothing was charged."));
            }
            // Refused before any money is taken: the payment itself would be refused after it.
            if c.get::<Option<String>, _>("customer").is_some_and(|only| only != a.uuid) {
                return Err(Error::new(403, "checkout_for_someone_else", "This checkout was opened for a different account. Nothing was charged."));
            }
            mode = c.get("mode");
            match c.get::<Option<String>, _>("seller").as_deref() {
                Some("paused") => return Err(Error::new(403, "seller_paused", "This app can't take payments right now. Nothing was charged.")),
                Some("approved") => {}
                _ if mode == "live" => return Err(Error::new(403, "seller_not_approved", "This app is not approved to take real money yet. Nothing was charged.")),
                _ => {}
            }
            Some((id.to_owned(), c))
        }
        None => None,
    };
    let balance = managed(&mut tx, &a, &mode).await?;
    if balance.frozen {
        return Err(Error::new(403, "balance_frozen", "This Silicon Balance is frozen by Team of Silicons, so money can't be added."));
    }
    let country = country_of(body["country"].as_str().or(balance.country.as_deref()))?;
    let short = checkout.as_ref().map(|(_, c)| (c.get::<i64, _>("cents") - balance.cents).max(0));
    // At a checkout the buyer pays the missing amount, or more if they choose to: the extra stays in their Silicon Balance.
    let cents = match (body["cents"].as_i64(), short) {
        (Some(c), Some(short)) if c < short => {
            return Err(invalid(format!("This checkout is short by {}, so at least that much has to be paid.", dollars(short))));
        }
        (Some(c), _) => c,
        (None, Some(short)) => short,
        (None, None) => return Err(invalid("cents is required: how many cents of dollars to add.")),
    };
    let floor = if checkout.is_some() { money::MIN_CHARGE_CENTS } else { money::MIN_TOPUP_CENTS };
    let cents = cents.max(if checkout.is_some() { floor } else { 0 });
    if !(floor..=10_000_000).contains(&cents) {
        return Err(invalid(format!("An amount between {} and $100,000.00 can be added at once.", dollars(floor))));
    }
    let mandate = match (body["autopay"].as_str(), flag(&body, "auto_topup")?) {
        (_, Some(true)) => Some("auto_topup"),
        (Some(_), _) if checkout.as_ref().is_some_and(|(_, c)| c.get::<String, _>("kind") == "subscription") => Some("subscription"),
        _ => None,
    };
    let currency = money::currency_for(&country);
    if mandate.is_some() && (currency != "INR" || mode == "test") {
        return Err(Error::new(422, "approval_not_available", "Paying renewals and auto top-ups straight from a card or UPI is only available for payments in rupees, and not in test mode.")
            .hint("Renewals are always paid from the Silicon Balance first, so keeping money in the balance works everywhere."));
    }
    let contact = body["contact"].as_str().unwrap_or_default().chars().filter(|c| c.is_ascii_digit() || *c == '+').collect::<String>();
    if mandate.is_some() && !(10..=15).contains(&contact.trim_start_matches('+').len()) {
        return Err(invalid("contact is required for this approval: the phone number your bank knows you by, like +919876543210.")
            .hint("Banks send the approval's alerts to it. It goes to Razorpay with the approval and is not kept by Silicon Payments."));
    }
    // The rate can come from another service, so the balance is not kept locked while asking for it.
    tx.commit().await?;
    let rate = app.fx(currency).await?;
    let mut tx = app.db.begin().await?;
    let (paid_minor, tax_minor) = money::charge(cents, rate, currency, &country);
    if mode != "test" && currency == "INR" && paid_minor > money::RAZORPAY_MAX_PAISE {
        return Err(Error::new(422, "over_payment_limit", format!("One payment can be at most {}, GST included. This one is {}.", money::format_minor(money::RAZORPAY_MAX_PAISE, currency), money::format_minor(paid_minor, currency)))
            .hint("Add the money in smaller parts."));
    }
    let id = new_id("top");
    let purpose = if checkout.is_some() { "checkout" } else if mandate == Some("auto_topup") { "auto_topup" } else { "add_money" };
    sqlx::query(
        "INSERT INTO topups(id,balance_id,mode,actor,cents,currency,paid_minor,tax_minor,fx_rate,country,purpose,checkout_id,mandate,status,created_at) \
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,'created',$14)",
    )
    .bind(&id).bind(&balance.id).bind(&mode).bind(&a.uuid).bind(cents).bind(currency).bind(paid_minor).bind(tax_minor).bind(rate)
    .bind(&country).bind(purpose).bind(checkout.as_ref().map(|(id, _)| id.clone())).bind(mandate).bind(now())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    if mode == "test" {
        // Test mode: pretend money, and nothing reaches Razorpay. A pretend card can be declined too.
        if body["test_card"] == "declined" {
            return Ok(Json(for_buyer(declined(&app, &id, &balance, "The card was declined.").await?)));
        }
        return Ok(Json(for_buyer(settle(&app, &id, None).await?)));
    }
    let description = match &checkout {
        Some((_, c)) => format!("{} · paid with your Silicon Balance", c.get::<String, _>("name")),
        None => format!("Add {} to your Silicon Balance", dollars(cents)),
    };
    let mut extra = json!({"notes":{"topup_id":id,"purpose":purpose}});
    let mut customer = None;
    if mandate.is_some() {
        let customer_id = app.rzp_customer(a.profile["display_name"].as_str().unwrap_or(&a.id), a.email.as_deref().unwrap_or("billing@teamofsilicons.com"), &contact).await?;
        // Each approval is for exactly this payment's amount, never a bigger limit: the bank shows the buyer what will be taken.
        let max = paid_minor;
        let frequency = if checkout.as_ref().is_some_and(|(_, c)| c.get::<Option<String>, _>("period").as_deref() == Some("year")) { "yearly" } else { "monthly" };
        extra["customer_id"] = json!(customer_id);
        extra["method"] = json!(if body["autopay"] == "upi" { "upi" } else { "card" });
        extra["token"] = json!({"max_amount":max,"expire_at":now() + 10 * 365 * DAY,"frequency":frequency});
        customer = Some(customer_id);
    }
    let order = app.rzp_order(paid_minor, currency, &id, extra).await?;
    let order_id = string(&order, "id")?;
    sqlx::query("UPDATE topups SET rzp_order_id=$2,rzp_customer_id=$3 WHERE id=$1").bind(&id).bind(order_id).bind(&customer).execute(&app.db).await?;
    let mut tx = app.db.begin().await?;
    let topup = ledger::topup_json(&mut tx, &id).await?;
    tx.commit().await?;
    Ok(Json(json!({"topup":for_buyer(topup),"paid":false,
        "finish_url":format!("{}/add-money/{id}", app.config.endpoints.pages),
        "razorpay":{"key":app.config.rzp_key_id,"order_id":order_id,"amount":paid_minor,"currency":currency,
            "name":"Silicon Payments","description":description,"customer_id":customer,"recurring":mandate.is_some(),
            "prefill":{"name":a.profile["display_name"],"email":a.email}},
        "you_pay":money::format_minor(paid_minor, currency),"tax":money::format_minor(tax_minor, currency)})))
}

async fn confirm_topup(State(app): State<App>, h: HeaderMap, Path(id): Path<String>, Json(body): Json<Value>) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let missing = || Error::new(404, "topup_not_found", "That top-up does not exist.");
    let t = sqlx::query("SELECT mode,rzp_order_id,actor FROM topups WHERE id=$1").bind(&id).fetch_optional(&app.db).await?.ok_or_else(missing)?;
    if t.get::<String, _>("actor") != a.uuid {
        return Err(missing());
    }
    if t.get::<String, _>("mode") == "test" {
        // Test mode is pretend money: there is no payment to confirm.
        return Ok(Json(for_buyer(settle(&app, &id, None).await?)));
    }
    let order = t.get::<Option<String>, _>("rzp_order_id").ok_or_else(|| Error::new(409, "topup_not_started", "This top-up was never sent to Razorpay."))?;
    let payment = string(&body, "razorpay_payment_id")?;
    // Only Razorpay knows our secret, so only a payment it signed for this order is believed.
    if !app.rzp_signed(&order, payment, string(&body, "razorpay_signature")?) {
        return Err(Error::new(400, "invalid_signature", "This payment confirmation was not signed by Razorpay, so no money was added."));
    }
    Ok(Json(for_buyer(settle(&app, &id, Some(payment)).await?)))
}
/// A top-up that was started somewhere without a browser (the CLI), with what Razorpay's checkout needs to finish it.
async fn get_topup(State(app): State<App>, h: HeaderMap, Path(id): Path<String>) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let t = sqlx::query("SELECT actor,mode,balance_id,status,rzp_order_id,rzp_customer_id,paid_minor,tax_minor,currency,cents,mandate FROM topups WHERE id=$1").bind(&id).fetch_optional(&app.db).await?;
    let missing = || Error::new(404, "topup_not_found", "That top-up does not exist.");
    let t = t.ok_or_else(missing)?;
    let mut tx = app.db.begin().await?;
    // Whoever manages the balance can open its invoices; only the one who started a top-up can finish paying it.
    let own = t.get::<String, _>("actor") == a.uuid;
    if !own && !managed(&mut tx, &a, t.get("mode")).await.is_ok_and(|b| b.id == t.get::<String, _>("balance_id")) {
        return Err(missing());
    }
    let topup = ledger::topup_json(&mut tx, &id).await?;
    tx.commit().await?;
    let (status, paid_minor, currency): (String, i64, String) = (t.get("status"), t.get("paid_minor"), t.get("currency"));
    // The buyer's GSTIN shows on the invoice of a top-up, so the GST on it can be claimed.
    let gstin: Option<String> = sqlx::query_scalar("SELECT b.gstin FROM balances b JOIN topups t ON t.balance_id=b.id WHERE t.id=$1").bind(&id).fetch_one(&app.db).await?;
    let razorpay = match t.get::<Option<String>, _>("rzp_order_id") {
        Some(order) if own && status == "created" => json!({"key":app.config.rzp_key_id,"order_id":order,"amount":paid_minor,"currency":currency,
            "name":"Silicon Payments","description":format!("Add {} to your Silicon Balance", dollars(t.get("cents"))),
            "customer_id":t.get::<Option<String>, _>("rzp_customer_id"),"recurring":t.get::<Option<String>, _>("mandate").is_some(),
            "prefill":{"name":a.profile["display_name"],"email":a.email}}),
        _ => Value::Null,
    };
    Ok(Json(json!({"topup":for_buyer(topup),"gstin":gstin,"seller_gstin":app.config.gstin,"seller_legal_name":app.config.legal_name,"seller_address":app.config.address,"billed_to":a.org.as_ref().map_or(a.profile["display_name"].clone(), |o| json!(o.name)),"paid":status == "paid","razorpay":razorpay,
        "you_pay":money::format_minor(paid_minor, &currency),"tax":money::format_minor(t.get("tax_minor"), &currency)})))
}
/// What a buyer is shown never carries what a sale earned the seller or what a top-up cost Team of Silicons.
fn for_buyer(mut v: Value) -> Value {
    const PRIVATE: [&str; 13] = ["charge_key", "fee_cents", "fee_bps", "fee_refunded_cents", "fee_returned_cents", "earning_cents", "available_at", "rzp_fee_paise", "rzp_tax_paise", "cost_cents", "fx_loss_cents", "settled_paise", "rzp_customer_id"];
    match &mut v {
        Value::Object(o) => {
            for key in PRIVATE {
                o.remove(key);
            }
            for inner in o.values_mut() {
                *inner = for_buyer(inner.take());
            }
        }
        Value::Array(a) => {
            for inner in a {
                *inner = for_buyer(inner.take());
            }
        }
        _ => {}
    }
    v
}
async fn check_topup(State(app): State<App>, h: HeaderMap, Path(id): Path<String>) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    // Only whoever started a top-up may ask about it, the same as confirming it.
    let owner: Option<String> = sqlx::query_scalar("SELECT actor FROM topups WHERE id=$1").bind(&id).fetch_optional(&app.db).await?;
    if owner.as_deref() != Some(a.uuid.as_str()) {
        return Err(Error::new(404, "topup_not_found", "That top-up does not exist."));
    }
    Ok(Json(for_buyer(settle(&app, &id, None).await?)))
}
async fn razorpay_webhook(State(app): State<App>, h: HeaderMap, body: axum::body::Bytes) -> Result<Json<Value>> {
    if !app.rzp_webhook_signed(&body, header(&h, "x-razorpay-signature").unwrap_or_default()) {
        return Err(Error::new(400, "invalid_signature", "This webhook was not signed by Razorpay."));
    }
    let event: Value = serde_json::from_slice(&body).map_err(|_| invalid("The webhook body is not JSON."))?;
    let event_id = header(&h, "x-razorpay-event-id").map(str::to_owned).unwrap_or_else(|| hash(&String::from_utf8_lossy(&body)));
    let payment = &event["payload"]["payment"]["entity"];
    let order = payment["order_id"].as_str().or(event["payload"]["order"]["entity"]["id"].as_str());
    let Some(order) = order else { return Ok(Json(json!({"ignored":true}))) };
    let Some(topup): Option<String> = sqlx::query_scalar("SELECT id FROM topups WHERE rzp_order_id=$1").bind(order).fetch_optional(&app.db).await? else {
        return Ok(Json(json!({"ignored":true})));
    };
    // The card's owner says they did not pay this: nothing more is spent from it until an admin has looked.
    if event["event"] == "payment.dispute.created" {
        let mut tx = app.db.begin().await?;
        let balance: Option<String> = sqlx::query_scalar("UPDATE balances b SET frozen=true FROM topups t WHERE t.id=$1 AND b.id=t.balance_id AND NOT b.frozen RETURNING b.id").bind(&topup).fetch_optional(&mut *tx).await?;
        if balance.is_some() {
            ledger::record(&mut tx, Entry { kind: "balance_frozen", actor: "system", label: "system", balance: balance.as_deref(), reference: Some(&topup),
                summary: "The Silicon Balance was frozen, because a payment into it is disputed at the bank".into(), admin: true, ..Default::default() }).await?;
        }
        tx.commit().await?;
        tracing::error!(topup, payment = payment["id"].as_str(), "A payment is disputed; its balance is frozen");
    }
    let outcome = settle(&app, &topup, payment["id"].as_str()).await?;
    // Remembered only once handled, so Razorpay's retry of a failed delivery is handled again.
    sqlx::query("INSERT INTO rzp_events(id,type,created_at) VALUES($1,$2,$3) ON CONFLICT DO NOTHING")
        .bind(event_id).bind(event["event"].as_str().unwrap_or_default()).bind(now()).execute(&app.db).await?;
    Ok(Json(json!({"handled":true,"paid":outcome["topup"]["status"] == "paid"})))
}

/// The payment was turned down: nothing is added, and they are told why once.
async fn declined(app: &App, topup_id: &str, balance: &Balance, why: &str) -> Result<Value> {
    let mut tx = app.db.begin().await?;
    let newly = sqlx::query("UPDATE topups SET status='failed',failure=$2 WHERE id=$1 AND status='created'")
        .bind(topup_id).bind(why).execute(&mut *tx).await?.rows_affected() > 0;
    if newly {
        sqlx::query("UPDATE auto_topups a SET last_error=$2 FROM topups t WHERE t.id=$1 AND t.purpose='auto_topup' AND t.mandate IS NULL AND a.balance_id=t.balance_id")
            .bind(topup_id).bind(why).execute(&mut *tx).await?;
        let to = owners(&mut tx, &balance.owner_kind, &balance.owner_id).await?;
        tell(&mut tx, &to, &balance.mode, "topupFailed", topup_id, &format!("Adding money failed: {why} Nothing was added to the Silicon Balance."), json!({"topup_id":topup_id,"reason":why})).await?;
    }
    let topup = ledger::topup_json(&mut tx, topup_id).await?;
    tx.commit().await?;
    Ok(json!({"topup":topup,"paid":false,"failure":why}))
}
/// Finishes a top-up from Razorpay's own record of it. Safe to call any number of times, from the browser,
/// the webhook and the worker: the money is added once. Adding the money and paying the app happen together.
pub async fn settle(app: &App, topup_id: &str, payment_id: Option<&str>) -> Result<Value> {
    let t = sqlx::query("SELECT mode,status,rzp_order_id,paid_minor,currency,purpose,checkout_id,subscription_id,mandate,rzp_customer_id,actor,balance_id FROM topups WHERE id=$1")
        .bind(topup_id)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(|| Error::new(404, "topup_not_found", "That top-up does not exist."))?;
    let test = t.get::<String, _>("mode") == "test";
    if test && t.get::<String, _>("status") == "failed" {
        return Err(Error::new(409, "topup_failed", "This pretend payment was declined, so there is nothing to confirm.").hint("Start a new one."));
    }
    let mut gateway = None;
    if !test && t.get::<String, _>("status") != "paid" {
        let order: String = t.get::<Option<String>, _>("rzp_order_id").ok_or_else(|| Error::new(409, "topup_not_started", "This top-up was never sent to Razorpay."))?;
        let mut found = match payment_id {
            Some(id) => Some(app.rzp_payment(id).await?),
            None => {
                let all = app.rzp_order_payments(&order).await?;
                // One that may still go through counts before one that failed.
                ["captured", "authorized", "created"].iter().find_map(|s| all.iter().find(|p| p["status"] == *s)).or(all.last()).cloned()
            }
        };
        if let Some(p) = &found
            && p["status"] == "authorized"
            && p["order_id"] == order.as_str()
        {
            let id = string(p, "id")?;
            found = Some(match app.rzp_capture(id, t.get("paid_minor"), t.get("currency")).await {
                Ok(captured) => captured,
                // Razorpay, or its other message to us, may have captured it a moment earlier. The payment itself says.
                Err(_) => app.rzp_payment(id).await?,
            });
        }
        match found {
            Some(p) if p["status"] == "captured" => {
                // Fees and card details are filled in once captured; read the final record.
                gateway = Some(app.rzp_payment(string(&p, "id")?).await?);
            }
            Some(p) if p["status"] == "failed" => {
                let why = p["error_description"].as_str().unwrap_or("The payment failed.").to_owned();
                let mut tx = app.db.begin().await?;
                let balance = ledger::balance_by_id(&mut tx, t.get("balance_id")).await?;
                tx.commit().await?;
                return declined(app, topup_id, &balance, &why).await;
            }
            other => {
                let mut tx = app.db.begin().await?;
                let topup = ledger::topup_json(&mut tx, topup_id).await?;
                // pending: a payment was started and may still go through, so paying again could pay twice.
                return Ok(json!({"topup":topup,"paid":false,"pending":other.is_some(),"waiting":"Razorpay has not confirmed a payment for this top-up yet."}));
            }
        }
    }
    let inr = if gateway.is_some() { app.fx("INR").await? } else { 1.0 };
    let mut tx = app.db.begin().await?;
    // A renewal locks its subscription first and then the balance. The same order here, or the two could wait for each other.
    if let Some(sub) = t.get::<Option<String>, _>("subscription_id") {
        sqlx::query("SELECT 1 FROM subscriptions WHERE id=$1 FOR UPDATE").bind(sub).fetch_optional(&mut *tx).await?;
    }
    let (topup, newly) = ledger::credit_topup(&mut tx, topup_id, gateway.as_ref(), inr).await?;
    let mut out = json!({"topup":topup,"paid":true,"newly_added":newly});
    if newly {
        let actor_uuid: String = t.get("actor");
        let label = auth::label(&mut *tx, &actor_uuid).await;
        let token = gateway.as_ref().and_then(|g| g["token_id"].as_str());
        let mandate = t.get::<Option<String>, _>("mandate");
        if let Some(checkout) = t.get::<Option<String>, _>("checkout_id") {
            let balance = ledger::balance_by_id(&mut tx, t.get("balance_id")).await?;
            let mut src = Source { balance, budget: None, needs_budget: false };
            let buyer = Buyer { uuid: &actor_uuid, kind: "carbon", label: &label };
            // A savepoint: if the app can't be paid, the money stays added and the buyer is told so.
            let mut inner = tx.begin().await?;
            match ledger::pay_checkout(&mut inner, &buyer, &actor_uuid, &mut src, true, &checkout, Some(topup_id)).await {
                Ok(paid) => {
                    if let (Some("subscription"), Some(token), Some(sub)) = (mandate.as_deref(), token, paid["subscription"]["id"].as_str()) {
                        sqlx::query("UPDATE subscriptions SET rzp_customer_id=$2,rzp_token_id=$3,mandate_currency=$4,mandate_max_minor=$5 WHERE id=$1")
                            .bind(sub).bind(t.get::<Option<String>, _>("rzp_customer_id")).bind(token).bind(t.get::<String, _>("currency")).bind(t.get::<i64, _>("paid_minor"))
                            .execute(&mut *inner).await?;
                    }
                    inner.commit().await?;
                    out["checkout"] = paid;
                }
                Err(e) => {
                    inner.rollback().await?;
                    let said = format!("{} was added to your Silicon Balance, but the app was not paid: {} The money stays in your balance.", dollars(topup["cents"].as_i64().unwrap_or(0)), e.message);
                    tell(&mut tx, std::slice::from_ref(&actor_uuid), &t.get::<String, _>("mode"), "paymentNotCompleted", topup_id, &said, json!({"topup_id":topup_id,"checkout_id":checkout,"code":e.code})).await?;
                    out["checkout"] = json!({"paid":false,"code":e.code,"message":said});
                }
            }
        }
        if let Some(sub) = t.get::<Option<String>, _>("subscription_id") {
            out["renewal"] = json!(worker::renew(&mut tx, &sub).await?);
        }
        if mandate.as_deref() == Some("auto_topup")
            && let Some(token) = token
        {
            // A new approval replaces the old one, which is ended at the bank.
            sqlx::query("INSERT INTO rzp_revocations(token_id,customer_id,created_at) SELECT rzp_token_id,rzp_customer_id,$3 FROM auto_topups \
                WHERE balance_id=$1 AND rzp_token_id IS NOT NULL AND rzp_token_id<>$2 AND rzp_customer_id IS NOT NULL ON CONFLICT DO NOTHING")
                .bind(t.get::<String, _>("balance_id")).bind(token).bind(now()).execute(&mut *tx).await?;
            sqlx::query("UPDATE auto_topups SET status='active',rzp_customer_id=$2,rzp_token_id=$3,max_minor=$4,next_at=$5,last_error=NULL,updated_at=$6 WHERE balance_id=$1")
                .bind(t.get::<String, _>("balance_id")).bind(t.get::<Option<String>, _>("rzp_customer_id")).bind(token)
                .bind(t.get::<i64, _>("paid_minor")).bind(money::period_end(now(), "month")).bind(now())
                .execute(&mut *tx).await?;
            out["auto_topup"] = json!("active");
        }
    }
    tx.commit().await?;
    Ok(out)
}

async fn get_auto_topup(State(app): State<App>, h: HeaderMap) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let mut tx = app.db.begin().await?;
    let balance = managed(&mut tx, &a, "live").await?;
    let row: Option<Value> = sqlx::query_scalar("SELECT to_jsonb(t) - 'rzp_customer_id' - 'rzp_token_id' FROM auto_topups t WHERE balance_id=$1").bind(&balance.id).fetch_optional(&mut *tx).await?;
    Ok(Json(json!({"auto_topup":row,"note":"Auto top-up adds a fixed amount every month. It doesn't add money when the balance gets low, and there is no bonus for turning it on."})))
}
/// Turns auto top-up on, or changes its amount. The first one is approved once with the bank or card.
async fn set_auto_topup(State(app): State<App>, h: HeaderMap, Json(body): Json<Value>) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let amount = cents(&body, "cents")?;
    let mut tx = app.db.begin().await?;
    let balance = managed(&mut tx, &a, "live").await?;
    let country = country_of(body["country"].as_str().or(balance.country.as_deref()))?;
    let currency = money::currency_for(&country);
    if currency != "INR" {
        return Err(Error::new(422, "approval_not_available", "Auto top-up needs a monthly approval from the bank, which Razorpay only supports for payments in rupees today.")
            .hint("Add money when you need it instead."));
    }
    tx.commit().await?;
    let (paid_minor, _) = money::charge(amount, app.fx(currency).await?, currency, &country);
    let mut tx = app.db.begin().await?;
    if paid_minor > money::INDIA_MANDATE_LIMIT_PAISE {
        return Err(Error::new(422, "over_bank_limit", "Indian bank rules need each charge above 15,000 rupees to be approved by you every time, so it can't be automatic.")
            .hint("Choose a smaller monthly amount."));
    }
    // The bank approved an exact amount. A smaller one fits inside it; a bigger one is approved again.
    let approved: Option<i64> = sqlx::query_scalar::<_, Option<i64>>("SELECT max_minor FROM auto_topups WHERE balance_id=$1 AND rzp_token_id IS NOT NULL").bind(&balance.id).fetch_optional(&mut *tx).await?.flatten();
    let active = approved.filter(|max| paid_minor <= *max);
    sqlx::query(
        "INSERT INTO auto_topups(balance_id,cents,currency,country,status,created_at,updated_at) VALUES($1,$2,$3,$4,'pending',$5,$5) \
         ON CONFLICT(balance_id) DO UPDATE SET cents=$2,currency=$3,country=$4,updated_at=$5,\
         status=CASE WHEN $7 THEN 'active' ELSE 'pending' END,\
         next_at=CASE WHEN auto_topups.status='off' THEN $6 ELSE auto_topups.next_at END",
    )
    .bind(&balance.id).bind(amount).bind(currency).bind(&country).bind(now()).bind(money::period_end(now(), "month")).bind(active.is_some())
    .execute(&mut *tx).await?;
    ledger::record(&mut tx, Entry { kind: "auto_topup_set", actor: &a.uuid, label: &a.id, balance: Some(&balance.id),
        summary: format!("Auto top-up set to {} every month", dollars(amount)), ..Default::default() }).await?;
    tx.commit().await?;
    Ok(Json(json!({"auto_topup":{"cents":amount,"status": if active.is_some() { "active" } else { "pending" }},
        "you_approve":money::format_minor(paid_minor, currency),
        "next": match (active, approved) {
            (Some(_), _) => "The new amount is used from the next auto top-up.".to_owned(),
            (None, Some(max)) => format!("This is more than the {} you approved, so approve it once more: POST /v1/topups with {{\"cents\":N,\"auto_topup\":true,\"autopay\":\"card\"}} and finish the payment.", money::format_minor(max, currency)),
            (None, None) => "Approve it once: POST /v1/topups with {\"cents\":N,\"auto_topup\":true,\"autopay\":\"card\"} and finish the payment. That first payment is the first top-up, and the bank approves exactly its amount.".to_owned(),
        }})))
}
async fn stop_auto_topup(State(app): State<App>, h: HeaderMap) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let mut tx = app.db.begin().await?;
    let balance = managed(&mut tx, &a, "live").await?;
    sqlx::query("INSERT INTO rzp_revocations(token_id,customer_id,created_at) SELECT rzp_token_id,rzp_customer_id,$2 FROM auto_topups \
        WHERE balance_id=$1 AND rzp_token_id IS NOT NULL AND rzp_customer_id IS NOT NULL ON CONFLICT DO NOTHING").bind(&balance.id).bind(now()).execute(&mut *tx).await?;
    sqlx::query("UPDATE auto_topups SET status='off',rzp_token_id=NULL,updated_at=$2 WHERE balance_id=$1").bind(&balance.id).bind(now()).execute(&mut *tx).await?;
    ledger::record(&mut tx, Entry { kind: "auto_topup_off", actor: &a.uuid, label: &a.id, balance: Some(&balance.id), summary: "Auto top-up turned off".into(), ..Default::default() }).await?;
    tx.commit().await?;
    Ok(Json(json!({"auto_topup":{"status":"off"}})))
}

/// Names and pictures for the c:ids and si:ids a page shows: what Silicon Accounts shows anyone about them.
// shortcut: answers from what was last seen of each account, so a new picture shows after its owner next signs in or is given a budget; look each up with Accounts when that is too stale.
async fn people(State(app): State<App>, h: HeaderMap, Query(q): Q) -> Result<Json<Value>> {
    actor(&app, &h).await?;
    let ids: Vec<&str> = q.get("ids").map(|ids| ids.split(',').take(100).collect()).unwrap_or_default();
    let items: Vec<Value> = sqlx::query_scalar("SELECT jsonb_build_object('id',public_id,'uuid',uuid,'display_name',profile->>'display_name','pfp_url',profile->>'pfp_url') FROM identities WHERE public_id = ANY($1)").bind(&ids).fetch_all(&app.db).await?;
    Ok(Json(json!({"items":items.into_iter().map(endpoints::photos).collect::<Vec<_>>()})))
}

async fn budgets(State(app): State<App>, h: HeaderMap, Query(q): Q) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let mode = mode_of(&q)?;
    const HOLDERS: &str = "SELECT holder FROM budgets WHERE balance_id=$1 AND status<>'removed'";
    let mut moved: Vec<String> = vec![];
    if a.org.is_none() {
        // Silicon Accounts is asked before the balance is locked: a lock held while waiting for it holds everyone else up.
        let mut tx = app.db.begin().await?;
        let balance = managed(&mut tx, &a, mode).await?;
        let holders: Vec<String> = sqlx::query_scalar(HOLDERS).bind(&balance.id).fetch_all(&mut *tx).await?;
        tx.commit().await?;
        // When Silicon Accounts can't answer, the page shows the Silicons it already knew.
        let _ = auth::remember_silicons(&app, &a.uuid).await;
        for holder in holders {
            // shortcut: a custodian change is noticed here and when the Silicon next signs in, not the moment it happens;
            // subscribe to Accounts' silicon.custodian_changed webhook when that delay matters.
            if let Ok(profile) = auth::resolve(&app, &holder).await
                && profile["custodian"]["uuid"].as_str().is_some_and(|c| c != a.uuid)
            {
                moved.push(holder);
            }
        }
    }
    let mut tx = app.db.begin().await?;
    let mut balance = managed(&mut tx, &a, mode).await?;
    let holders: Vec<String> = sqlx::query_scalar(HOLDERS).bind(&balance.id).fetch_all(&mut *tx).await?;
    for holder in &holders {
        if moved.contains(holder) {
            ledger::remove_budget(&mut tx, &mut balance, holder, "system", "system", Some("The Silicon moved to another custodian")).await?;
            continue;
        }
        ledger::budget(&mut tx, &mut balance, holder).await?;
    }
    let items = rows_json(
        &sqlx::query("SELECT to_jsonb(b) || jsonb_build_object('holder_id',COALESCE(i.public_id,b.holder),'holder_name',i.profile->>'display_name','holder_pfp',i.profile->>'pfp_url','holder_kind',i.kind,\
            'left_cents', CASE WHEN b.kind='set_aside' THEN b.held_cents ELSE GREATEST(b.amount_cents-b.spent_cents,0) END) \
            FROM budgets b LEFT JOIN identities i ON i.uuid=b.holder WHERE b.balance_id=$1 AND b.status<>'removed' ORDER BY b.created_at,b.id")
            .bind(&balance.id).fetch_all(&mut *tx).await?,
    );
    // Silicons of this Carbon, or other members of this org, that have no budget yet.
    let without = rows_json(
        &sqlx::query("SELECT jsonb_build_object('holder',uuid,'holder_id',public_id,'holder_name',profile->>'display_name','holder_pfp',profile->>'pfp_url') FROM identities \
            WHERE ((custodian=$1 AND $3='carbon') OR (org_id=$1 AND $3='org')) AND uuid NOT IN (SELECT holder FROM budgets WHERE balance_id=$2 AND status<>'removed') AND uuid<>$4 ORDER BY public_id")
            .bind(&balance.owner_id).bind(&balance.id).bind(&balance.owner_kind).bind(&a.uuid).fetch_all(&mut *tx).await?,
    );
    tx.commit().await?;
    let [items, without] = [items, without].map(|people| people.into_iter().map(endpoints::photos).collect::<Vec<_>>());
    Ok(Json(json!({"items":items,"without_budget":without,"balance_cents":balance.cents,
        "limits":{"max_payment_cents":balance.max_payment_cents,"approval_above_cents":balance.approval_above_cents,"allow_passing":balance.allow_passing}})))
}
/// A Carbon can only give budgets to the Silicons they are the custodian of; an org to its own members.
pub async fn holder_of(app: &App, a: &Actor, id: &str) -> Result<(String, String)> {
    a.require_carbon("give or change budgets")?;
    let profile = auth::resolve(app, id).await?;
    let (uuid, label) = (string(&profile, "uuid")?.to_owned(), profile["id"].as_str().unwrap_or(id).to_owned());
    match &a.org {
        Some(org) => {
            let members = auth::org_members(app, a).await?;
            if !members.iter().any(|m| m["uuid"] == uuid.as_str() || m["account_uuid"] == uuid.as_str()) {
                return Err(Error::new(403, "not_a_member", format!("{label} is not a member of {}.", org.name)));
            }
        }
        None => {
            if profile["kind"] != "silicon" || profile["custodian"]["uuid"] != a.uuid.as_str() {
                return Err(Error::new(403, "not_your_silicon", format!("{label} is not a Silicon you are the custodian of."))
                    .hint("Balance can't be sent to another Carbon or to someone else's Silicon."));
            }
        }
    }
    Ok((uuid, label))
}
async fn put_budget(State(app): State<App>, h: HeaderMap, Path(holder): Path<String>, Json(body): Json<Value>) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let (holder, _) = holder_of(&app, &a, &holder).await?;
    let mut tx = app.db.begin().await?;
    let mut balance = managed(&mut tx, &a, body_mode(&body)?).await?;
    ledger::end_stale_budgets(&mut tx, &holder, &balance.id).await?;
    let budget = ledger::set_budget(&mut tx, &mut balance, &holder, &body, &a.uuid, &a.id).await?;
    tx.commit().await?;
    Ok(Json(json!({"budget":budget,"left_cents":budget.left(),"balance_cents":balance.cents})))
}
async fn budget_action(State(app): State<App>, h: HeaderMap, Path((holder, action)): Path<(String, String)>, Query(q): Q, body: Option<Json<Value>>) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let profile = auth::resolve(&app, &holder).await?;
    let holder = string(&profile, "uuid")?;
    let mut tx = app.db.begin().await?;
    let mut balance = managed(&mut tx, &a, mode_either(&q, &body)?).await?;
    let budget = match action.as_str() {
        "pause" => Some(ledger::set_budget_status(&mut tx, &mut balance, holder, "paused", &a.uuid, &a.id).await?),
        "resume" => Some(ledger::set_budget_status(&mut tx, &mut balance, holder, "active", &a.uuid, &a.id).await?),
        "take-back" => Some(ledger::take_back(&mut tx, &mut balance, holder, &a.uuid, &a.id).await?),
        "remove" => {
            ledger::remove_budget(&mut tx, &mut balance, holder, &a.uuid, &a.id, None).await?;
            None
        }
        other => return Err(invalid(format!("'{other}' is not something a budget can do. Use pause, resume, take-back or remove."))),
    };
    tx.commit().await?;
    Ok(Json(json!({"budget":budget,"balance_cents":balance.cents})))
}
async fn pass_budget(State(app): State<App>, h: HeaderMap, Json(body): Json<Value>) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let amount = cents(&body, "cents")?;
    let to = auth::resolve(&app, string(&body, "to")?).await?;
    let mut tx = app.db.begin().await?;
    let mut src = ledger::source(&mut tx, &a, body_mode(&body)?).await?;
    if !src.needs_budget {
        return Err(Error::new(409, "not_a_budget_holder", "You spend your balance directly. Give budgets with `silicon-payments budgets give`."));
    }
    // Only to another Silicon of the same custodian.
    let same_custodian = match &a.org {
        Some(_) => sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM identities WHERE uuid=$1 AND org_id=$2)")
            .bind(string(&to, "uuid")?).bind(&src.balance.owner_id).fetch_one(&mut *tx).await?,
        None => to["custodian"]["uuid"].as_str() == a.custodian.as_deref(),
    };
    if to["kind"] != "silicon" || !same_custodian || to["uuid"] == a.uuid.as_str() {
        return Err(Error::new(403, "not_same_custodian", "Budget can only be passed to another Silicon of the same custodian."));
    }
    let out = ledger::pass_budget(&mut tx, &mut src, &buyer_of(&a), string(&to, "uuid")?, amount).await?;
    tx.commit().await?;
    Ok(Json(out))
}
/// Limits for every Silicon of this balance at once. A single budget can carry its own.
async fn set_limits(State(app): State<App>, h: HeaderMap, Json(body): Json<Value>) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let mut tx = app.db.begin().await?;
    let balance = managed(&mut tx, &a, body_mode(&body)?).await?;
    let limit = |key: &str, old: Option<i64>| -> Result<Option<i64>> {
        match body.get(key) {
            None => Ok(old),
            Some(Value::Null) => Ok(None),
            Some(v) => v.as_i64().filter(|c| *c > 0).map(Some).ok_or_else(|| invalid(format!("{key} must be a positive number of cents, or null to remove it."))),
        }
    };
    let (max, above) = (limit("max_payment_cents", balance.max_payment_cents)?, limit("approval_above_cents", balance.approval_above_cents)?);
    let passing = flag(&body, "allow_passing")?.unwrap_or(balance.allow_passing);
    sqlx::query("UPDATE balances SET max_payment_cents=$2,approval_above_cents=$3,allow_passing=$4 WHERE id=$1")
        .bind(&balance.id).bind(max).bind(above).bind(passing).execute(&mut *tx).await?;
    ledger::record(&mut tx, Entry { kind: "limits_changed", actor: &a.uuid, label: &a.id, balance: Some(&balance.id),
        summary: format!("Limits changed: most in one payment {}, approval above {}, passing budget {}", max.map_or("none".into(), dollars), above.map_or("none".into(), dollars), if passing { "on" } else { "off" }),
        ..Default::default() }).await?;
    tx.commit().await?;
    Ok(Json(json!({"limits":{"max_payment_cents":max,"approval_above_cents":above,"allow_passing":passing}})))
}

const REQUEST_JSON: &str = "to_jsonb(r) || jsonb_build_object('silicon_id',(SELECT public_id FROM identities WHERE uuid=r.silicon),\
    'checkout',(SELECT jsonb_build_object('name',c.name,'app_id',c.app_id,'kind',c.kind,'period',c.period,'status',c.status,\
    'seller_name',COALESCE((SELECT COALESCE(NULLIF(checkout->>'name',''),NULLIF(name,'')) FROM sellers WHERE app_id=c.app_id),c.app_id)) FROM checkouts c WHERE c.id=r.checkout_id))";
async fn requests(State(app): State<App>, h: HeaderMap, Query(q): Q) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let mut tx = app.db.begin().await?;
    let src = ledger::source(&mut tx, &a, mode_of(&q)?).await?;
    tx.commit().await?;
    let status = q.get("status").map(String::as_str).unwrap_or("");
    let items = list(&app.db, &format!("SELECT {REQUEST_JSON} FROM requests r WHERE balance_id=$1 AND ($2='' OR silicon=$2) AND ($3='' OR status=$3) ORDER BY created_at DESC LIMIT $4"),
        &[&src.balance.id, if src.needs_budget { &a.uuid } else { "" }, status], limit_of(&q)).await?;
    Ok(Json(json!({"items":items})))
}
/// A Silicon with no budget, or not enough left, asks its custodian: for money, a subscription, or a payment above its limit.
async fn make_request(State(app): State<App>, h: HeaderMap, Json(body): Json<Value>) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let kind = string(&body, "kind")?;
    if !matches!(kind, "money" | "subscription" | "payment") {
        return Err(invalid("kind must be money, subscription or payment."));
    }
    let mut tx = app.db.begin().await?;
    let checkout = match body["checkout_id"].as_str() {
        Some(id) => Some(sqlx::query("SELECT id,cents,mode,status,kind FROM checkouts WHERE id=$1").bind(id).fetch_optional(&mut *tx).await?
            .filter(|c| c.get::<String, _>("status") == "open")
            .ok_or_else(|| Error::new(404, "checkout_not_found", "That checkout does not exist or is no longer open."))?),
        None if kind != "money" => return Err(invalid("checkout_id is required: the checkout the app gave you for what you want.")),
        None => None,
    };
    let mode = checkout.as_ref().map(|c| c.get::<String, _>("mode")).unwrap_or(body_mode(&body)?.to_owned());
    let src = ledger::source(&mut tx, &a, &mode).await?;
    if !src.needs_budget {
        return Err(Error::new(409, "not_a_budget_holder", "Requests are for Silicons and members who spend through a budget. You spend your balance directly."));
    }
    let amount = match &checkout {
        Some(c) => c.get("cents"),
        None => cents(&body, "cents")?,
    };
    let note = body["note"].as_str().unwrap_or_default();
    let request = file_request(&mut tx, &a, &src.balance, kind, amount, checkout.as_ref().map(|c| c.get::<String, _>("id")).as_deref(), note).await?;
    tx.commit().await?;
    Ok(Json(json!({"request":request,"next":format!("Your custodian was told by {}. You are told the answer through Silicon Ting. A request that isn't answered in 2 weeks closes.", if mode == "test" || app.config.postmark_token.is_empty() { "ting" } else { "email and ting" })})))
}
async fn file_request(tx: &mut Tx<'_>, a: &Actor, balance: &Balance, kind: &str, cents: i64, checkout: Option<&str>, note: &str) -> Result<Value> {
    // Asking again for the same checkout keeps the one request, with the newest reason: a second could never be approved.
    let again: Option<String> = sqlx::query_scalar("UPDATE requests SET note=CASE WHEN $4='' THEN note ELSE $4 END WHERE silicon=$1 AND balance_id=$2 AND checkout_id=$3 AND status='open' RETURNING id")
        .bind(&a.uuid).bind(&balance.id).bind(checkout).bind(note).fetch_optional(&mut **tx).await?;
    if let Some(id) = again {
        return request_json(tx, &id).await;
    }
    let id = new_id("req");
    sqlx::query("INSERT INTO requests(id,silicon,balance_id,kind,cents,checkout_id,note,created_at,expires_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)")
        .bind(&id).bind(&a.uuid).bind(&balance.id).bind(kind).bind(cents).bind(checkout).bind(note).bind(now()).bind(now() + 14 * DAY)
        .execute(&mut **tx).await?;
    // The checkout stays open for as long as the request can be answered, or approving it later would find it expired.
    sqlx::query("UPDATE checkouts SET expires_at=GREATEST(expires_at,$2) WHERE id=$1 AND status='open'").bind(checkout).bind(now() + 14 * DAY).execute(&mut **tx).await?;
    let what = match kind {
        "money" => format!("{} more budget", dollars(cents)),
        "subscription" => format!("a subscription for {}", dollars(cents)),
        _ => format!("approval for a payment of {}", dollars(cents)),
    };
    let summary = format!("{} is asking for {what}{}", a.id, if note.is_empty() { String::new() } else { format!(": \"{note}\"") });
    ledger::record(tx, Entry { kind: "request_made", actor: &a.uuid, label: &a.id, balance: Some(&balance.id), subject: Some(&a.uuid), reference: Some(&id), summary: summary.clone(), ..Default::default() }).await?;
    let to = owners(tx, &balance.owner_kind, &balance.owner_id).await?;
    tell(tx, &to, &balance.mode, "requestMade", &id, &summary, json!({"request_id":id,"silicon":a.id,"kind":kind,"cents":cents,"note":note,"checkout_id":checkout})).await?;
    request_json(tx, &id).await
}
async fn request_json(tx: &mut Tx<'_>, id: &str) -> Result<Value> {
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT {REQUEST_JSON} FROM requests r WHERE id=$1"))).bind(id).fetch_one(&mut **tx).await?)
}
/// The custodian buys it for the Silicon, gives it the money as budget so it can buy it itself, approves a payment over the limit, or declines.
async fn answer_request(State(app): State<App>, h: HeaderMap, Path(id): Path<String>, Json(body): Json<Value>) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let answer = string(&body, "answer")?;
    let mut tx = app.db.begin().await?;
    let r = sqlx::query("SELECT r.silicon,r.balance_id,r.kind,r.cents,r.checkout_id,r.status,b.mode FROM requests r JOIN balances b ON b.id=r.balance_id WHERE r.id=$1 FOR UPDATE OF r")
        .bind(&id).fetch_optional(&mut *tx).await?
        .ok_or_else(|| Error::new(404, "request_not_found", "That request does not exist."))?;
    let mut balance = managed(&mut tx, &a, r.get("mode")).await?;
    if balance.id != r.get::<String, _>("balance_id") {
        return Err(Error::new(404, "request_not_found", "That request does not exist."));
    }
    if r.get::<String, _>("status") != "open" {
        return Err(Error::new(409, "request_closed", format!("This request is already {}.", r.get::<String, _>("status"))));
    }
    let (silicon, amount, checkout): (String, i64, Option<String>) = (r.get("silicon"), r.get("cents"), r.get("checkout_id"));
    let label = auth::label(&mut *tx, &silicon).await;
    // An org's budgets go to its Carbons too.
    let kind: String = sqlx::query_scalar("SELECT kind FROM identities WHERE uuid=$1").bind(&silicon).fetch_one(&mut *tx).await?;
    let buyer = Buyer { uuid: &silicon, kind: &kind, label: &label };
    let needs_checkout = || checkout.clone().ok_or_else(|| Error::new(409, "nothing_to_buy", "This request asks for money, not for something to buy.").hint("Answer with give or decline."));
    let (status, result) = match answer {
        // Paid from the custodian's own balance, for the Silicon.
        "buy" => {
            let mut src = Source { balance: balance.clone(), budget: None, needs_budget: false };
            ("approved", ledger::pay_checkout(&mut tx, &buyer, &a.uuid, &mut src, false, &needs_checkout()?, None).await?)
        }
        // Paid from the Silicon's own budget; the custodian's approval lifts the limit for this one payment.
        "approve" => {
            let budget = ledger::budget(&mut tx, &mut balance, &silicon).await?;
            let mut src = Source { balance: balance.clone(), budget, needs_budget: true };
            ("approved", ledger::pay_checkout(&mut tx, &buyer, &silicon, &mut src, false, &needs_checkout()?, None).await?)
        }
        "give" => {
            let had = ledger::budget(&mut tx, &mut balance, &silicon).await?.map_or(0, |b| b.amount_cents);
            let mut change = json!({"cents": had + body["cents"].as_i64().filter(|c| *c > 0).unwrap_or(amount)});
            if let Some(kind) = body["kind"].as_str() {
                change["kind"] = json!(kind);
            }
            let budget = ledger::set_budget(&mut tx, &mut balance, &silicon, &change, &a.uuid, &a.id).await?;
            ("approved", json!({"budget":budget,"left_cents":budget.left()}))
        }
        "decline" => ("declined", Value::Null),
        other => return Err(invalid(format!("'{other}' is not an answer. Use buy, give, approve or decline."))),
    };
    let note = body["note"].as_str().unwrap_or_default();
    sqlx::query("UPDATE requests SET status=$2,answer=$3,answer_note=$4,answered_by=$5,answered_at=$6 WHERE id=$1")
        .bind(&id).bind(status).bind(answer).bind(note).bind(&a.uuid).bind(now()).execute(&mut *tx).await?;
    // One wording for the Silicon that asked, one for whoever reads the balance's history.
    let (said, told) = match answer {
        "buy" => ("bought it for you", "bought it for them"),
        "approve" => ("approved the payment, and it is paid from your budget", "approved the payment from their budget"),
        "give" => ("gave you the money as budget, so you can buy it yourself", "gave them the money as budget"),
        _ => ("declined", "declined"),
    };
    let quoted = if note.is_empty() { String::new() } else { format!(": \"{note}\"") };
    let summary = format!("{} {said}{quoted}", a.id);
    ledger::record(&mut tx, Entry { kind: "request_answered", actor: &a.uuid, label: &a.id, balance: Some(&balance.id), subject: Some(&silicon), reference: Some(&id),
        summary: format!("{label}'s request: {} {told}{quoted}", a.id), ..Default::default() }).await?;
    tell(&mut tx, std::slice::from_ref(&silicon), &balance.mode, "requestAnswered", &id, &summary, json!({"request_id":id,"answer":answer,"note":note})).await?;
    let request: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT {REQUEST_JSON} FROM requests r WHERE id=$1"))).bind(&id).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(json!({"request":request,"result":for_buyer(result)})))
}

async fn subscriptions(State(app): State<App>, h: HeaderMap, Query(q): Q) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let mut tx = app.db.begin().await?;
    let src = ledger::source(&mut tx, &a, mode_of(&q)?).await?;
    tx.commit().await?;
    let items = list(&app.db,
        "SELECT to_jsonb(s) - 'rzp_customer_id' - 'rzp_token_id' || jsonb_build_object('subscriber_id',(SELECT public_id FROM identities WHERE uuid=s.subscriber),\
         'renews_from_card_or_upi', s.rzp_token_id IS NOT NULL, 'seller_name', COALESCE((SELECT COALESCE(NULLIF(checkout->>'name',''),NULLIF(name,'')) FROM sellers WHERE app_id=s.app_id), s.app_id)) \
         FROM subscriptions s WHERE balance_id=$1 AND ($2='' OR subscriber=$2) ORDER BY (status='cancelled'), period_end LIMIT $3",
        &[&src.balance.id, if src.needs_budget { &a.uuid } else { "" }], limit_of(&q)).await?;
    Ok(Json(json!({"items":items})))
}
async fn cancel_subscription(State(app): State<App>, h: HeaderMap, Path(id): Path<String>) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let mut tx = app.db.begin().await?;
    // The subscription is locked before the balance, the order a renewal takes them in.
    let s = sqlx::query("SELECT s.subscriber,s.balance_id,b.mode FROM subscriptions s JOIN balances b ON b.id=s.balance_id WHERE s.id=$1 FOR UPDATE OF s")
        .bind(&id).fetch_optional(&mut *tx).await?
        .ok_or_else(|| Error::new(404, "subscription_not_found", "That subscription does not exist."))?;
    let src = ledger::source(&mut tx, &a, s.get("mode")).await?;
    // The subscriber cancels their own; whoever manages the balance cancels any on it.
    let own = s.get::<String, _>("subscriber") == a.uuid;
    let manages = !src.needs_budget && src.balance.id == s.get::<String, _>("balance_id");
    if !own && !manages {
        return Err(Error::new(404, "subscription_not_found", "That subscription does not exist."));
    }
    let subscription = ledger::cancel_subscription(&mut tx, &id, false, &a.uuid, &a.id, "Cancelled by the subscriber").await?;
    tx.commit().await?;
    Ok(Json(json!({"subscription":subscription})))
}

/// The checkout: the app's name and logo, what is being bought, the price, and the balance it will be paid from.
async fn get_checkout(State(app): State<App>, h: HeaderMap, Path(id): Path<String>) -> Result<Json<Value>> {
    let c: Value = sqlx::query_scalar("SELECT to_jsonb(c) FROM checkouts c WHERE id=$1").bind(&id).fetch_optional(&app.db).await?
        .ok_or_else(|| Error::new(404, "checkout_not_found", "That checkout does not exist.").hint("Ask the app for a new checkout."))?;
    let app_id = string(&c, "app_id")?;
    let who = actor(&app, &h).await;
    if seller::is_demo(app_id) && !who.as_ref().is_ok_and(|a| app_id.strip_prefix("demo:") == Some(a.uuid.as_str()) || c["customer"] == a.uuid.as_str()) {
        return Err(Error::new(404, "checkout_not_found", "That checkout does not exist, or it is another account's demo.").hint("Sign in to the account that made it."));
    }
    // Anyone with the link reads this, so every field is named. The seller's notes, who it is for and what became of it are not.
    let shown = json!({"id":c["id"],"app_id":c["app_id"],"mode":c["mode"],"name":c["name"],"description":c["description"],"cents":c["cents"],
        "kind":c["kind"],"period":c["period"],"status":c["status"],"success_url":c["success_url"],"cancel_url":c["cancel_url"],"expires_at":c["expires_at"]});
    let mut out = json!({"checkout":shown,"seller":seller::branding(&app, app_id).await?,
        "always_shown":{"sold_by":"Sold by Team of Silicons","paid_with":"Paid with your Silicon Balance"}});
    if c["kind"] == "subscription" {
        out["mandate"] = json!(format!("By subscribing you agree that {} may be taken from your Silicon Balance every {}, without asking again, until you cancel. You can cancel at any time on {}; it then stays active until the end of the period already paid for.",
            dollars(c["cents"].as_i64().unwrap_or(0)), c["period"].as_str().unwrap_or("month"), app.config.endpoints.pages.trim_start_matches("https://")));
    }
    match who {
        Ok(a) => {
            // `customer` is told to that account, and in test mode to whoever can pay as it, as `pay_checkout` decides.
            let customer = c["customer"].as_str();
            let theirs = match customer {
                Some(only) if only != a.uuid => {
                    c["mode"] == "test" && !a.silicon && a.org.as_ref().is_none_or(|org| org.admin) && match holder_of(&app, &a, only).await {
                        Err(e) if e.status >= 500 => return Err(e),
                        found => found.is_ok(),
                    }
                }
                _ => true,
            };
            if theirs && customer.is_some() {
                out["checkout"]["customer"] = json!(customer);
            }
            let mut tx = app.db.begin().await?;
            let src = ledger::source(&mut tx, &a, string(&c, "mode")?).await?;
            tx.commit().await?;
            let price = c["cents"].as_i64().unwrap_or(0);
            let have = if src.needs_budget {
                let left = src.budget.as_ref().map_or(0, |b| if b.status == "active" { b.left() } else { 0 });
                if src.budget.as_ref().is_some_and(|b| b.set_aside()) { left } else { left.min(src.balance.cents) }
            } else {
                src.balance.cents
            };
            out["funding"] = json!({"signed_in":true,"account":a.id,"kind":a.kind(),"pays_from": if src.needs_budget { "budget" } else { "balance" },
                "have_cents":have,"covered":have >= price,"short_cents":(price-have).max(0),"for_another_account":!theirs,
                "can_add_money":!src.needs_budget,"country":src.balance.country,
                "min_charge_cents":money::MIN_CHARGE_CENTS});
        }
        Err(e) if e.status == 401 => out["funding"] = json!({"signed_in":false,"sign_in_url":format!("{}/auth/start?return_to=/checkout/{id}", app.config.endpoints.pages)}),
        Err(e) => return Err(e),
    }
    Ok(Json(out))
}
/// Confirms a checkout from the balance, or from a Silicon's budget. A Silicon does this with the CLI, with no browser.
/// In test mode a custodian can also pay as one of their own Silicons (`{"as": "si:id"}`), to see what its budget and limits do.
async fn pay_checkout(State(app): State<App>, h: HeaderMap, Path(id): Path<String>, body: Option<Json<Value>>) -> Result<Response> {
    let a = actor(&app, &h).await?;
    let paid = match body.as_ref().and_then(|b| b["as"].as_str()) {
        None => pay_as(&app, &a, &a.uuid, &id).await?,
        Some(holder) => {
            let test: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM checkouts WHERE id=$1 AND mode='test')").bind(&id).fetch_one(&app.db).await?;
            if !test {
                return Err(Error::new(403, "test_mode_only", "Paying as a Silicon is only for trying things in test mode. With real money the Silicon pays by itself."));
            }
            if a.org.as_ref().is_some_and(|org| !org.admin) {
                return Err(Error::new(403, "org_admin_only", "Only the owners and admins of an org can pay as one of its members."));
            }
            let (uuid, label) = holder_of(&app, &a, holder).await?;
            let silicon: bool = sqlx::query_scalar("SELECT kind='silicon' FROM identities WHERE uuid=$1").bind(&uuid).fetch_one(&app.db).await?;
            // Not a session: only who the ledger spends for, with the budget and the limits it has.
            let holder = Actor { uuid, id: label, silicon, email: None, custodian: Some(a.uuid.clone()), org: a.org.clone().map(|o| auth::Org { admin: false, ..o }),
                admin: false, profile: Value::Null, access_token: String::new() };
            pay_as(&app, &holder, &a.uuid, &id).await?
        }
    };
    let status = if paid["needs_approval"] == true { StatusCode::ACCEPTED } else { StatusCode::OK };
    Ok((status, Json(paid)).into_response())
}
async fn pay_as(app: &App, a: &Actor, paid_by: &str, id: &str) -> Result<Value> {
    let mode: String = sqlx::query_scalar("SELECT mode FROM checkouts WHERE id=$1").bind(id).fetch_optional(&app.db).await?
        .ok_or_else(|| Error::new(404, "checkout_not_found", "That checkout does not exist.").hint("Ask the app for a new checkout."))?;
    let mut tx = app.db.begin().await?;
    let mut src = ledger::source(&mut tx, a, &mode).await?;
    match ledger::pay_checkout(&mut tx, &buyer_of(a), paid_by, &mut src, true, id, None).await {
        Ok(paid) => {
            tx.commit().await?;
            Ok(for_buyer(paid))
        }
        // A payment above the approval amount becomes a request, and is paid when the custodian approves it.
        Err(e) if e.code == "needs_approval" => {
            tx.rollback().await?;
            let mut tx = app.db.begin().await?;
            // Locks the balance again, so two tries at once still leave one request.
            let src = ledger::source(&mut tx, a, &mode).await?;
            let request = file_request(&mut tx, a, &src.balance, "payment", e.data["need_cents"].as_i64().unwrap_or(0), Some(id), "").await?;
            tx.commit().await?;
            Ok(json!({"paid":false,"needs_approval":true,"request":request,"message":format!("{} It was sent to your custodian as a request and is paid when they approve it.", e.message)}))
        }
        Err(e) => Err(e),
    }
}

async fn payments(State(app): State<App>, h: HeaderMap, Query(q): Q) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let mut tx = app.db.begin().await?;
    let src = ledger::source(&mut tx, &a, mode_of(&q)?).await?;
    tx.commit().await?;
    let items = list(&app.db,
        "SELECT to_jsonb(p) - 'fee_cents' - 'fee_bps' - 'fee_refunded_cents' - 'available_at' || jsonb_build_object('buyer_id',(SELECT public_id FROM identities WHERE uuid=p.buyer),\
         'status', CASE WHEN refunded_cents=0 THEN 'paid' WHEN refunded_cents<cents THEN 'partly_refunded' ELSE 'refunded' END,'sold_by','Team of Silicons',\
         'seller_name', COALESCE((SELECT COALESCE(NULLIF(checkout->>'name',''),NULLIF(name,'')) FROM sellers WHERE app_id=p.app_id), p.app_id)) \
         FROM payments p WHERE balance_id=$1 AND ($2='' OR buyer=$2) ORDER BY created_at DESC LIMIT $3",
        &[&src.balance.id, if src.needs_budget { &a.uuid } else { "" }], limit_of(&q)).await?;
    Ok(Json(json!({"items":items})))
}
/// The receipt. It always says `Sold by Team of Silicons`, with the app or interface it was for.
async fn payment(State(app): State<App>, h: HeaderMap, Path(id): Path<String>) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let mut tx = app.db.begin().await?;
    let p = ledger::payment_json(&mut tx, &id).await?;
    let src = ledger::source(&mut tx, &a, string(&p, "mode")?).await?;
    let mine = p["buyer"] == a.uuid.as_str() || (!src.needs_budget && p["balance_id"] == src.balance.id.as_str());
    if !mine {
        return Err(Error::new(404, "payment_not_found", "That payment does not exist."));
    }
    let refunds = rows_json(&sqlx::query("SELECT to_jsonb(r) - 'fee_cents' - 'by' FROM refunds r WHERE payment_id=$1 ORDER BY created_at").bind(&id).fetch_all(&mut *tx).await?);
    let mut receipt = p.clone();
    for private in ["fee_cents", "fee_bps", "fee_refunded_cents", "earning_cents", "available_at"] {
        receipt.as_object_mut().map(|o| o.remove(private));
    }
    tx.commit().await?;
    // The app's name as the checkout showed it, not its id.
    let name = crate::seller::branding(&app, string(&p, "app_id")?).await.map(|b| b["name"].clone()).unwrap_or(p["app_id"].clone());
    Ok(Json(json!({"payment":receipt,"refunds":refunds,"receipt":{"sold_by":"Sold by Team of Silicons","for":name,"paid_with":"Silicon Balance",
        "refund_note":"Refunding this is the seller's decision. Ask the app first. If it doesn't answer, write to payments@teamofsilicons.com."}})))
}

async fn org_members(State(app): State<App>, h: HeaderMap) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    if !a.org.as_ref().is_some_and(|o| o.admin) {
        return Err(Error::new(403, "org_admin_only", "Only an org's owners and admins see its members here."));
    }
    Ok(Json(json!({"items":auth::org_members(&app, &a).await?})))
}
/// Everything every member spent, by member, by app and by time.
async fn org_spending(State(app): State<App>, h: HeaderMap, Query(q): Q) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let mut tx = app.db.begin().await?;
    let balance = managed(&mut tx, &a, mode_of(&q)?).await?;
    tx.commit().await?;
    let since = (now() - q.get("days").and_then(|d| d.parse::<i64>().ok()).unwrap_or(30).clamp(1, 3650) * DAY).to_string();
    let grouped = |by: &str, label: &str| {
        format!("SELECT jsonb_build_object('key',{by},'label',{label},'cents',SUM(cents-refunded_cents),'payments',COUNT(*)) FROM payments p \
            WHERE balance_id=$1 AND created_at>=$2::bigint GROUP BY {by} ORDER BY SUM(cents-refunded_cents) DESC LIMIT $3")
    };
    Ok(Json(json!({
        "by_member": list(&app.db, &grouped("p.buyer", "(SELECT public_id FROM identities WHERE uuid=p.buyer)"), &[&balance.id, &since], 500).await?,
        "by_app": list(&app.db, &grouped("p.app_id", "COALESCE((SELECT COALESCE(NULLIF(checkout->>'name',''),NULLIF(name,'')) FROM sellers WHERE app_id=p.app_id),p.app_id)"), &[&balance.id, &since], 500).await?,
        "by_day": list(&app.db, "SELECT jsonb_build_object('day',to_char(to_timestamp(created_at),'YYYY-MM-DD'),'cents',SUM(cents-refunded_cents),'payments',COUNT(*)) FROM payments \
            WHERE balance_id=$1 AND created_at>=$2::bigint GROUP BY to_char(to_timestamp(created_at),'YYYY-MM-DD') ORDER BY to_char(to_timestamp(created_at),'YYYY-MM-DD') LIMIT $3", &[&balance.id, &since], 3650).await?,
    })))
}
async fn set_gstin(State(app): State<App>, h: HeaderMap, Json(body): Json<Value>) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let gstin = string(&body, "gstin")?.trim().to_ascii_uppercase();
    if gstin.len() != 15 || !gstin.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(invalid("A GSTIN is 15 letters and digits, like 29ABCDE1234F1Z5."));
    }
    let mut tx = app.db.begin().await?;
    let balance = managed(&mut tx, &a, "live").await?;
    sqlx::query("UPDATE balances SET gstin=$2 WHERE id=$1").bind(&balance.id).bind(&gstin).execute(&mut *tx).await?;
    ledger::record(&mut tx, Entry { kind: "gstin_set", actor: &a.uuid, label: &a.id, balance: Some(&balance.id), summary: format!("GSTIN set to {gstin}; it shows on invoices"), ..Default::default() }).await?;
    tx.commit().await?;
    Ok(Json(json!({"gstin":gstin})))
}
/// An org gives money to a specific app. It can only be spent there, and the app decides how the org's members use it.
async fn fund_app(State(app): State<App>, h: HeaderMap, Json(body): Json<Value>) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let (app_id, amount) = (string(&body, "app_id")?, cents(&body, "cents")?);
    // A mistyped id would hold the money for an app that isn't there. Asked before the balance is locked.
    let missing = app.accounts.app_public(app_id).await.is_err_and(|e| e.status() == Some(404));
    let mut tx = app.db.begin().await?;
    let balance = managed(&mut tx, &a, body_mode(&body)?).await?;
    if balance.owner_kind != "org" {
        return Err(Error::new(409, "org_only", "Giving money to a specific app is for orgs."));
    }
    if missing {
        return Err(Error::new(404, "app_not_found", format!("There is no app '{app_id}'. Nothing was given.")));
    }
    if balance.cents < amount {
        return Err(Error::new(402, "not_enough_balance", format!("The org's balance has {} and this needs {}.", dollars(balance.cents), dollars(amount)))
            .data(json!({"have_cents":balance.cents,"need_cents":amount,"short_cents":amount-balance.cents})));
    }
    sqlx::query("UPDATE balances SET cents=cents-$2 WHERE id=$1").bind(&balance.id).bind(amount).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO app_funds(balance_id,app_id,cents,updated_at) VALUES($1,$2,$3,$4) ON CONFLICT(balance_id,app_id) DO UPDATE SET cents=app_funds.cents+$3,updated_at=$4")
        .bind(&balance.id).bind(app_id).bind(amount).bind(now()).execute(&mut *tx).await?;
    ledger::record(&mut tx, Entry { kind: "app_funded", actor: &a.uuid, label: &a.id, balance: Some(&balance.id), app: Some(app_id), cents: -amount,
        summary: format!("{} was given to {app_id}; it can only be spent there", dollars(amount)), ..Default::default() }).await?;
    tx.commit().await?;
    Ok(Json(json!({"app_id":app_id,"added_cents":amount,"balance_cents":balance.cents-amount})))
}
async fn unfund_app(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Query(q): Q, body: Option<Json<Value>>) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let mut tx = app.db.begin().await?;
    let balance = managed(&mut tx, &a, mode_either(&q, &body)?).await?;
    let back: i64 = sqlx::query_scalar("SELECT cents FROM app_funds WHERE balance_id=$1 AND app_id=$2 FOR UPDATE").bind(&balance.id).bind(&app_id).fetch_optional(&mut *tx).await?.unwrap_or(0);
    sqlx::query("UPDATE app_funds SET cents=0,updated_at=$3 WHERE balance_id=$1 AND app_id=$2").bind(&balance.id).bind(&app_id).bind(now()).execute(&mut *tx).await?;
    sqlx::query("UPDATE balances SET cents=cents+$2 WHERE id=$1").bind(&balance.id).bind(back).execute(&mut *tx).await?;
    ledger::record(&mut tx, Entry { kind: "app_fund_taken_back", actor: &a.uuid, label: &a.id, balance: Some(&balance.id), app: Some(&app_id), cents: back,
        summary: format!("{} given to {app_id} was taken back", dollars(back)), ..Default::default() }).await?;
    tx.commit().await?;
    Ok(Json(json!({"app_id":app_id,"taken_back_cents":back,"balance_cents":balance.cents+back})))
}

/// `silicon-payments report`: every report is mailed to the people who fix Silicon Payments.
async fn report(State(app): State<App>, h: HeaderMap, Json(body): Json<Value>) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    let message = string(&body, "message")?;
    if message.len() > 20_000 {
        return Err(invalid("A report can be at most 20000 characters."));
    }
    let id = new_id("rep");
    let mut tx = app.db.begin().await?;
    for to in notify::REPORT_TO {
        notify::mail(&mut tx, to, "bugReport", &id, json!({"summary":format!("Silicon Payments bug report from {}", a.id),"message":message,"pr":body["pr"],"from":a.id,"report_id":id})).await?;
    }
    tx.commit().await?;
    Ok(Json(json!({"report_id":id,"sent_to":notify::REPORT_TO})))
}
