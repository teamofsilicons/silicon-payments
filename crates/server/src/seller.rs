//! What an app or interface does to get paid: products, checkouts, customers, refunds, earnings, payouts, webhooks.
//! Called by the app's own backend with a Silicon Accounts app proof, or by one of its authors signed in.
use super::*;
use crate::api::{Q, limit_of};
use crate::auth::read;
use crate::ledger::{self, Entry};
use crate::notify::tell;
use axum::{
    extract::{Path, Query},
    routing::{patch, put},
};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/v1/apps", read(my_apps))
        .route("/v1/apps/{app}/seller", read(get_seller))
        .route("/v1/apps/{app}/seller/request", post(request_access))
        .route("/v1/apps/{app}/seller/agreement", post(accept_agreement))
        .route("/v1/apps/{app}/seller/checkout-style", put(set_style))
        .route("/v1/apps/{app}/products", read(products).post(create_product))
        .route("/v1/apps/{app}/products/{id}", patch(update_product))
        .route("/v1/apps/{app}/checkouts", read(checkouts).post(create_checkout))
        .route("/v1/apps/{app}/checkouts/{id}", read(get_checkout))
        .route("/v1/apps/{app}/payments", read(payments))
        .route("/v1/apps/{app}/payments/{id}", read(payment))
        .route("/v1/apps/{app}/payments/{id}/refund", post(refund))
        .route("/v1/apps/{app}/refunds", read(refunds))
        .route("/v1/apps/{app}/customers", read(customers))
        .route("/v1/apps/{app}/customers/{account}", read(customer))
        .route("/v1/apps/{app}/subscriptions", read(subscriptions))
        .route("/v1/apps/{app}/subscriptions/{id}/cancel", post(cancel_subscription))
        .route("/v1/apps/{app}/subscriptions/{id}/renew", post(renew_subscription))
        .route("/v1/apps/{app}/earnings", read(earnings))
        .route("/v1/apps/{app}/payouts", read(payouts).post(request_payout))
        .route("/v1/apps/{app}/payouts/quote", read(payout_quote))
        .route("/v1/apps/{app}/payout-details", read(get_payout_details).put(set_payout_details))
        .route("/v1/apps/{app}/webhook", read(get_webhook).put(set_webhook).delete(remove_webhook))
        .route("/v1/apps/{app}/webhook/test", post(test_webhook))
        .route("/v1/apps/{app}/deliveries", read(deliveries))
        .route("/v1/apps/{app}/deliveries/{id}/replay", post(replay))
        .route("/v1/apps/{app}/analytics", read(analytics))
        .route("/v1/apps/{app}/org-funds", read(org_funds))
        .route("/v1/apps/{app}/org-funds/{org}/charge", post(charge_org_fund))
}

pub struct Caller {
    pub app_id: String,
    /// The author's uuid, or the app id when the app's own backend calls.
    pub by: String,
    pub label: String,
    pub status: String,
    pub agreed: bool,
    pub mode: String,
}
/// A demo shop is a seller of one account's own, `demo:<account uuid>`, where everything is pretend: see migration 0003.
pub fn is_demo(app_id: &str) -> bool {
    app_id.starts_with("demo:")
}
/// What a demo shop sells until its owner adds to it: something small, something that renews, and something that costs
/// more than most balances have.
const DEMO_PRODUCTS: [(&str, &str, i64, &str, Option<&str>); 3] = [
    ("1,000 credits", "Used as you work.", 500, "one_time", None),
    ("Pro plan", "Everything in the app, renewed every month.", 1_200, "subscription", Some("month")),
    ("Company licence", "One payment, for everyone you work with.", 24_000, "one_time", None),
];
async fn demo_caller(app: &App, h: &HeaderMap, app_id: &str, mode: Option<&str>) -> Result<Caller> {
    let a = auth::actor(app, h).await?;
    if app_id.strip_prefix("demo:") != Some(a.uuid.as_str()) {
        return Err(Error::new(403, "not_your_demo", "This demo shop belongs to another account.").hint(format!("Yours is 'demo:{}'.", a.uuid)));
    }
    if mode == Some("live") {
        return Err(Error::new(403, "demo_only", "A demo shop only has pretend money. Use mode=test."));
    }
    let mut tx = app.db.begin().await?;
    let made = sqlx::query("INSERT INTO sellers(app_id,name,checkout,created_at) VALUES($1,'Demo Shop','{\"name\":\"Demo Shop\"}',$2) ON CONFLICT DO NOTHING").bind(app_id).bind(now()).execute(&mut *tx).await?;
    if made.rows_affected() > 0 {
        auth::before_changing()?;
        for (n, (name, description, cents, kind, period)) in (0i64..).zip(DEMO_PRODUCTS) {
            sqlx::query("INSERT INTO products(id,app_id,mode,name,description,cents,kind,period,created_at) VALUES($1,$2,'test',$3,$4,$5,$6,$7,$8)")
                .bind(new_id("prod")).bind(app_id).bind(name).bind(description).bind(cents).bind(kind).bind(period).bind(now() - n).execute(&mut *tx).await?;
        }
    }
    tx.commit().await?;
    Ok(Caller { app_id: app_id.to_owned(), by: a.uuid, label: a.id, status: "none".into(), agreed: false, mode: "test".into() })
}
/// What only means something for a real app: being approved, bank details, and a server that takes webhooks.
fn real_app(app_id: &str) -> Result<()> {
    if is_demo(app_id) {
        return Err(Error::new(403, "demo_only", "A demo shop can't do this: it only has pretend money, and no server of its own.")
            .hint("Do it on the Payments page of a real app."));
    }
    Ok(())
}
/// The seller this call is for. Its row is made the first time, with the name the app already has in Silicon Accounts.
async fn caller(app: &App, h: &HeaderMap, app_id: &str, mode: Option<&str>) -> Result<Caller> {
    if is_demo(app_id) {
        return demo_caller(app, h, app_id, mode).await;
    }
    let (by, label) = match auth::seller_proof(app, h).await? {
        Some(proved) if proved == app_id => (app_id.to_owned(), app_id.to_owned()),
        Some(proved) => {
            return Err(Error::new(403, "wrong_app", format!("This proof is from '{proved}', which can't act for '{app_id}'.")));
        }
        None => {
            let a = auth::actor(app, h).await?;
            if !auth::is_author(app, &a, app_id).await? {
                return Err(Error::new(403, "not_an_author", format!("{} is not an author of '{app_id}'.", a.id))
                    .hint("Authors are managed in Silicon Apps. An app's own backend can call with an App verification proof instead."));
            }
            (a.uuid, a.id)
        }
    };
    let found = sqlx::query("SELECT status,agreement_at FROM sellers WHERE app_id=$1").bind(app_id).fetch_optional(&app.db).await?;
    let (status, agreed) = match found {
        Some(row) => (row.get::<String, _>(0), row.get::<Option<i64>, _>(1).is_some()),
        None => {
            let name = app.accounts.app_public(app_id).await.map(|p| p.name).map_err(|_| {
                Error::new(404, "app_not_found", format!("'{app_id}' is not an app or interface known to Silicon Accounts."))
            })?;
            auth::before_changing()?;
            sqlx::query("INSERT INTO sellers(app_id,name,created_at) VALUES($1,$2,$3) ON CONFLICT DO NOTHING")
                .bind(app_id).bind(name).bind(now()).execute(&app.db).await?;
            ("none".to_owned(), false)
        }
    };
    // A paused seller still sees its sales, refunds and earnings; it only can't take new payments.
    let live_ready = matches!(status.as_str(), "approved" | "paused") && agreed;
    // Until it is approved, an app can use test mode but can't take real money.
    let mode = match mode {
        Some("test") => "test",
        Some("live") | None if live_ready => "live",
        None => "test",
        Some("live") => {
            return Err(Error::new(403, "seller_not_approved", format!("'{app_id}' can't take real money yet: {}.",
                if status != "approved" { format!("its status is '{status}'") } else { "the seller agreement is not accepted".into() }))
                .hint("Ask for access and accept the seller agreement on the Payments page, or use mode=test meanwhile."));
        }
        Some(other) => return Err(invalid(format!("mode '{other}' is not 'live' or 'test'."))),
    };
    Ok(Caller { app_id: app_id.to_owned(), by, label, status, agreed, mode: mode.to_owned() })
}
fn mode_param(q: &std::collections::HashMap<String, String>) -> Option<&str> {
    q.get("mode").map(String::as_str)
}

/// The checkout looks like the app's own: its name, logo, colours and fonts from Silicon Accounts, with the
/// seller's own text, logo and colours on top.
pub async fn branding(app: &App, app_id: &str) -> Result<Value> {
    let row = sqlx::query("SELECT name,checkout,status FROM sellers WHERE app_id=$1").bind(app_id).fetch_optional(&app.db).await?;
    let own: Value = row.as_ref().map(|r| r.get("checkout")).unwrap_or(json!({}));
    let public = if is_demo(app_id) { None } else { app.accounts.app_public(app_id).await.ok() };
    let from_accounts = public.as_ref().and_then(|p| p.branding.as_ref()).and_then(|b| serde_json::to_value(b).ok()).unwrap_or(json!({}));
    let pick = |key: &str, fallback: Value| if own[key].is_null() { fallback } else { own[key].clone() };
    Ok(json!({
        "app_id": app_id,
        "name": pick("name", json!(public.as_ref().map(|p| p.name.clone()).or(row.as_ref().map(|r| r.get::<String,_>("name"))).unwrap_or(app_id.to_owned()))),
        "logo_url": pick("logo_url", json!(public.as_ref().and_then(|p| p.logo_url.clone()))),
        "homepage_url": public.as_ref().and_then(|p| p.homepage_url.clone()),
        "colors": pick("colors", from_accounts["light"].clone()),
        "font_family": pick("font_family", from_accounts["font_family"].clone()),
        "heading_font_family": from_accounts["heading_font_family"],
        "text": own["text"], "button": own["button"],
        // What Silicon Accounts shows for the app, which is what a field left empty here falls back to.
        "given": {"logo_url": public.as_ref().and_then(|p| p.logo_url.clone()), "colors": from_accounts["light"], "font_family": from_accounts["font_family"]},
    }))
}

/// The apps this account is an author of, as Silicon Apps lists them publicly. A draft or private app is not in that list.
async fn my_apps(State(app): State<App>, h: HeaderMap) -> Result<Json<Value>> {
    let a = auth::actor(&app, &h).await?;
    Ok(Json(json!({"items":auth::apps_of(&app, &a.uuid).await,"demo_app_id":format!("demo:{}", a.uuid)})))
}
async fn get_seller(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Query(q): Q) -> Result<Json<Value>> {
    // Readable before the app is approved, in either mode: this is where an author sees what is still missing.
    let c = caller(&app, &h, &app_id, Some("test")).await?;
    let seller: Value = sqlx::query_scalar("SELECT to_jsonb(s) - 'payout_details' FROM sellers s WHERE app_id=$1").bind(&app_id).fetch_one(&app.db).await?;
    let sales: i64 = sqlx::query_scalar("SELECT COALESCE(SUM(cents-refunded_cents),0)::bigint FROM payments WHERE app_id=$1 AND mode=$2").bind(&app_id).bind(mode_param(&q).unwrap_or("live")).fetch_one(&app.db).await?;
    Ok(Json(json!({"seller":seller,"can_take_real_money":c.status == "approved" && c.agreed,"branding":branding(&app, &app_id).await?,
        "fees":{"sales_cents":sales,"threshold_cents":money::FEE_THRESHOLD_CENTS,"until_threshold_cents":(money::FEE_THRESHOLD_CENTS-sales).max(0),
            "india_bps":money::fee_bps(Some("IN"), sales),"elsewhere_bps":money::fee_bps(None, sales),
            "note":"Until this app has made $2,000 in sales the fee only covers what it costs to bring the buyer's money in: 2.5% for a buyer in India, 5% anywhere else. After that every sale pays 2% more. No fixed amount, no extra fee for subscriptions, and a refunded sale gets its fee back."},
        "payouts":{"minimum_cents":money::MIN_PAYOUT_CENTS,"hold_days":3}})))
}
/// Taking payments is invite only for now: an author asks, saying what they will sell, and an admin approves or declines.
async fn request_access(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Json(body): Json<Value>) -> Result<Json<Value>> {
    real_app(&app_id)?;
    let c = caller(&app, &h, &app_id, Some("test")).await?;
    let sells = string(&body, "sells")?;
    let kind = body["kind"].as_str().unwrap_or("app");
    if !matches!(kind, "app" | "interface") {
        return Err(invalid("kind must be app or interface."));
    }
    if matches!(c.status.as_str(), "approved" | "paused") {
        return Err(Error::new(409, "already_decided", format!("'{app_id}' is already {}.", c.status)));
    }
    let mut tx = app.db.begin().await?;
    sqlx::query("UPDATE sellers SET status='requested',sells=$2,kind=$3,requested_by=$4,requested_at=$5,decline_reason=NULL WHERE app_id=$1")
        .bind(&app_id).bind(sells).bind(kind).bind(&c.by).bind(now()).execute(&mut *tx).await?;
    ledger::record(&mut tx, Entry { kind: "seller_requested", actor: &c.by, label: &c.label, app: Some(&app_id),
        summary: format!("{} asked for '{app_id}' to take payments: {sells}", c.label), ..Default::default() }).await?;
    tx.commit().await?;
    Ok(Json(json!({"status":"requested","next":"An admin at Team of Silicons approves or declines. Until then test mode works. Every author is told the answer."})))
}
/// Before a seller can take real money they accept the seller agreement, which gives Team of Silicons the right to sell their app or interface.
async fn accept_agreement(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Json(body): Json<Value>) -> Result<Json<Value>> {
    real_app(&app_id)?;
    let c = caller(&app, &h, &app_id, Some("test")).await?;
    if body["accept"] != true {
        return Err(invalid("Send {\"accept\": true} to accept the seller agreement."));
    }
    let mut tx = app.db.begin().await?;
    sqlx::query("UPDATE sellers SET agreement_by=$2,agreement_at=$3 WHERE app_id=$1 AND agreement_at IS NULL").bind(&app_id).bind(&c.by).bind(now()).execute(&mut *tx).await?;
    ledger::record(&mut tx, Entry { kind: "seller_agreement", actor: &c.by, label: &c.label, app: Some(&app_id),
        summary: format!("{} accepted the seller agreement for '{app_id}': Team of Silicons sells it, and pays its earnings afterwards", c.label), ..Default::default() }).await?;
    tx.commit().await?;
    Ok(Json(json!({"accepted":true})))
}
/// The seller's own text, logo and colours for the checkout. `Sold by Team of Silicons` and paying with the
/// Silicon Balance are always shown and can't be changed here.
async fn set_style(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Json(body): Json<Value>) -> Result<Json<Value>> {
    caller(&app, &h, &app_id, Some("test")).await?;
    let mut style = serde_json::Map::new();
    for key in ["name", "logo_url", "text", "button", "font_family"] {
        if let Some(v) = body.get(key).filter(|v| v.is_string()) {
            if v.as_str().is_some_and(|s| s.len() > 300) {
                return Err(invalid(format!("{key} can be at most 300 characters.")));
            }
            style.insert(key.into(), v.clone());
        }
    }
    if let Some(colors) = body.get("colors").and_then(Value::as_object) {
        let valid = colors.iter().all(|(_, v)| v.as_str().is_some_and(|c| c.starts_with('#') && matches!(c.len(), 4 | 7) && c[1..].chars().all(|x| x.is_ascii_hexdigit())));
        if !valid {
            return Err(invalid("colors must be hex colours like #1A2B3C."));
        }
        style.insert("colors".into(), json!(colors));
    }
    sqlx::query("UPDATE sellers SET checkout=$2 WHERE app_id=$1").bind(&app_id).bind(Value::Object(style)).execute(&app.db).await?;
    Ok(Json(json!({"branding":branding(&app, &app_id).await?})))
}

async fn products(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Query(q): Q) -> Result<Json<Value>> {
    let c = caller(&app, &h, &app_id, mode_param(&q)).await?;
    let items = rows_json(&sqlx::query("SELECT to_jsonb(p) FROM products p WHERE app_id=$1 AND mode=$2 ORDER BY created_at DESC").bind(&app_id).bind(&c.mode).fetch_all(&app.db).await?);
    Ok(Json(json!({"items":items,"mode":c.mode})))
}
fn kind_and_period(body: &Value) -> Result<(&str, Option<&str>)> {
    match (body["kind"].as_str().unwrap_or("one_time"), body["period"].as_str()) {
        ("one_time", None) => Ok(("one_time", None)),
        ("subscription", Some(p @ ("month" | "year"))) => Ok(("subscription", Some(p))),
        ("subscription", _) => Err(invalid("A subscription needs period: month or year.")),
        ("one_time", Some(_)) => Err(invalid("A one time price has no period.")),
        _ => Err(invalid("kind must be one_time or subscription.")),
    }
}
/// Prices are in dollars, so a price and a balance always mean the same thing.
async fn create_product(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Json(body): Json<Value>) -> Result<Json<Value>> {
    let c = caller(&app, &h, &app_id, body["mode"].as_str()).await?;
    let (kind, period) = kind_and_period(&body)?;
    let id = new_id("prod");
    let product: Value = sqlx::query_scalar("INSERT INTO products(id,app_id,mode,name,description,cents,kind,period,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9) RETURNING to_jsonb(products)")
        .bind(&id).bind(&app_id).bind(&c.mode).bind(string(&body, "name")?).bind(body["description"].as_str().unwrap_or_default())
        .bind(cents(&body, "cents")?).bind(kind).bind(period).bind(now())
        .fetch_one(&app.db).await?;
    Ok(Json(json!({"product":product})))
}
async fn update_product(State(app): State<App>, h: HeaderMap, Path((app_id, id)): Path<(String, String)>, Json(body): Json<Value>) -> Result<Json<Value>> {
    caller(&app, &h, &app_id, Some("test")).await?;
    if body.get("cents").is_some() || body.get("period").is_some() {
        // A subscriber agreed to an amount and a period; they can't be changed without agreeing again.
        return Err(Error::new(409, "price_is_fixed", "A product's price and period can't be changed.").hint("Create a new product with the new price, and stop selling this one with {\"active\": false}."));
    }
    let product: Option<Value> = sqlx::query_scalar(
        "UPDATE products SET name=COALESCE($3,name),description=COALESCE($4,description),active=COALESCE($5,active) WHERE id=$1 AND app_id=$2 RETURNING to_jsonb(products)")
        .bind(&id).bind(&app_id).bind(body["name"].as_str()).bind(body["description"].as_str()).bind(flag(&body, "active")?)
        .fetch_optional(&app.db).await?;
    Ok(Json(json!({"product":product.ok_or_else(|| Error::new(404, "product_not_found", "That product does not exist for this app."))?})))
}

/// Opens a checkout for a Carbon or Silicon. A Carbon pays it at `url`; a Silicon confirms it with `silicon-payments pay`.
async fn create_checkout(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Json(body): Json<Value>) -> Result<Json<Value>> {
    let c = caller(&app, &h, &app_id, body["mode"].as_str()).await?;
    if c.mode == "live" && c.status == "paused" {
        return Err(Error::new(403, "seller_paused", format!("'{app_id}' is paused by Team of Silicons and can't take new payments.")).hint("Write to Team of Silicons to find out why."));
    }
    let (product, name, description, price, kind, period) = match body["product_id"].as_str() {
        Some(pid) => {
            let p = sqlx::query("SELECT name,description,cents,kind,period,active FROM products WHERE id=$1 AND app_id=$2 AND mode=$3")
                .bind(pid).bind(&app_id).bind(&c.mode).fetch_optional(&app.db).await?
                .ok_or_else(|| Error::new(404, "product_not_found", format!("Product '{pid}' does not exist for this app in {} mode.", c.mode)))?;
            if !p.get::<bool, _>("active") {
                return Err(Error::new(409, "product_inactive", "This product is no longer sold."));
            }
            (Some(pid.to_owned()), p.get::<String, _>("name"), p.get::<String, _>("description"), p.get::<i64, _>("cents"), p.get::<String, _>("kind"), p.get::<Option<String>, _>("period"))
        }
        None => {
            let (kind, period) = kind_and_period(&body)?;
            (None, string(&body, "name")?.to_owned(), body["description"].as_str().unwrap_or_default().to_owned(), cents(&body, "cents")?, kind.to_owned(), period.map(str::to_owned))
        }
    };
    let customer = match body["customer"].as_str() {
        Some(id) => {
            let uuid = string(&auth::resolve(&app, id).await?, "uuid")?.to_owned();
            if is_demo(&app_id) && uuid != c.by && api::holder_of(&app, &auth::actor(&app, &h).await?, &uuid).await.is_err() {
                return Err(Error::new(403, "not_your_customer", "A demo shop only sells to you, your own Silicons and the members of your org.")
                    .hint("Leave customer out to buy it yourself."));
            }
            Some(uuid)
        }
        // What the owner of a demo shop writes in a checkout is never put in front of a stranger.
        None if is_demo(&app_id) => Some(c.by.clone()),
        None => None,
    };
    for key in ["success_url", "cancel_url"] {
        if body[key].as_str().is_some_and(|u| !(u.starts_with("https://") || u.starts_with("http://localhost") || u.starts_with("http://127.0.0.1"))) {
            return Err(invalid(format!("{key} must be an https URL.")));
        }
    }
    let id = new_id("chk");
    let checkout: Value = sqlx::query_scalar(
        "INSERT INTO checkouts(id,app_id,mode,product_id,name,description,cents,kind,period,customer,success_url,cancel_url,metadata,created_at,expires_at) \
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15) RETURNING to_jsonb(checkouts)")
        .bind(&id).bind(&app_id).bind(&c.mode).bind(product).bind(name).bind(description).bind(price).bind(kind).bind(period).bind(customer)
        .bind(body["success_url"].as_str()).bind(body["cancel_url"].as_str())
        .bind(if body["metadata"].is_object() { body["metadata"].clone() } else { json!({}) })
        .bind(now()).bind(now() + DAY)
        .fetch_one(&app.db).await?;
    Ok(Json(json!({"checkout":checkout,"url":format!("{}/checkout/{id}", app.config.endpoints.pages),
        "for_silicons":format!("silicon-payments pay {id}"),"expires_in_seconds":DAY})))
}
async fn checkouts(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Query(q): Q) -> Result<Json<Value>> {
    let c = caller(&app, &h, &app_id, mode_param(&q)).await?;
    let items = rows_json(&sqlx::query("SELECT to_jsonb(c) FROM checkouts c WHERE app_id=$1 AND mode=$2 ORDER BY created_at DESC LIMIT $3")
        .bind(&app_id).bind(&c.mode).bind(limit_of(&q)).fetch_all(&app.db).await?);
    Ok(Json(json!({"items":items,"mode":c.mode})))
}
async fn get_checkout(State(app): State<App>, h: HeaderMap, Path((app_id, id)): Path<(String, String)>) -> Result<Json<Value>> {
    caller(&app, &h, &app_id, Some("test")).await?;
    let checkout: Option<Value> = sqlx::query_scalar("SELECT to_jsonb(c) FROM checkouts c WHERE id=$1 AND app_id=$2").bind(&id).bind(&app_id).fetch_optional(&app.db).await?;
    Ok(Json(json!({"checkout":checkout.ok_or_else(|| Error::new(404, "checkout_not_found", "That checkout does not exist for this app."))?})))
}

const PAYMENT_JSON: &str = "to_jsonb(p) || jsonb_build_object('status', CASE WHEN refunded_cents=0 THEN 'paid' WHEN refunded_cents<cents THEN 'partly_refunded' ELSE 'refunded' END,\
    'earning_cents', cents-fee_cents, 'net_cents', (cents-refunded_cents)-(fee_cents-fee_refunded_cents),\
    'buyer_id',(SELECT public_id FROM identities WHERE uuid=p.buyer),'buyer_name',(SELECT profile->>'display_name' FROM identities WHERE uuid=p.buyer),\
    'earnings_state', CASE WHEN available_at > $NOW THEN 'pending' ELSE 'available' END)";
fn payment_sql() -> String {
    PAYMENT_JSON.replace("$NOW", &now().to_string())
}
async fn payments(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Query(q): Q) -> Result<Json<Value>> {
    let c = caller(&app, &h, &app_id, mode_param(&q)).await?;
    let customer = match q.get("customer") {
        Some(id) => string(&auth::resolve(&app, id).await?, "uuid")?.to_owned(),
        None => String::new(),
    };
    let items = rows_json(&sqlx::query(sqlx::AssertSqlSafe(format!("SELECT {} FROM payments p WHERE app_id=$1 AND mode=$2 AND ($3='' OR buyer=$3) ORDER BY created_at DESC LIMIT $4", payment_sql())))
        .bind(&app_id).bind(&c.mode).bind(customer).bind(limit_of(&q)).fetch_all(&app.db).await?);
    Ok(Json(json!({"items":items,"mode":c.mode})))
}
/// One sale with its whole cost breakdown: what the buyer paid, the fee and why it is that much, what the seller earns, and when it can be paid out.
async fn payment(State(app): State<App>, h: HeaderMap, Path((app_id, id)): Path<(String, String)>) -> Result<Json<Value>> {
    caller(&app, &h, &app_id, Some("test")).await?;
    Ok(Json(sale(&app, &app_id, &id).await?))
}
pub async fn sale(app: &App, app_id: &str, id: &str) -> Result<Value> {
    let p: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT {} FROM payments p WHERE id=$1 AND app_id=$2", payment_sql()))).bind(id).bind(app_id).fetch_optional(&app.db).await?
        .ok_or_else(|| Error::new(404, "payment_not_found", "That payment does not exist for this app."))?;
    let refunds = rows_json(&sqlx::query("SELECT to_jsonb(r) FROM refunds r WHERE payment_id=$1 ORDER BY created_at").bind(id).fetch_all(&app.db).await?);
    let activity = rows_json(&sqlx::query("SELECT jsonb_build_object('at',at,'kind',kind,'summary',summary,'by',actor_label) FROM history WHERE ref=$1 OR data->>'payment_id'=$1 ORDER BY id").bind(id).fetch_all(&app.db).await?);
    let n = |k: &str| p[k].as_i64().unwrap_or(0);
    let bps = n("fee_bps");
    let india = p["country"] == "IN";
    let breakdown = json!([
        {"label":"Amount paid by the buyer","cents":n("cents")},
        {"label":format!("Team of Silicons fee, {}% (buyer {} India{})", bps as f64 / 100.0, if india { "in" } else { "outside" },
            if bps > money::fee_bps(p["country"].as_str(), 0) { ", after $2,000 in sales" } else { "" }),"cents":-n("fee_cents")},
        {"label":"Earnings from this sale","cents":n("earning_cents"),"total":true},
        {"label":"Refunded to the buyer","cents":-n("refunded_cents"),"hidden":n("refunded_cents") == 0},
        {"label":"Fee returned to you","cents":n("fee_refunded_cents"),"hidden":n("fee_refunded_cents") == 0},
        {"label":"Net earnings","cents":n("net_cents"),"total":true,"hidden":n("refunded_cents") == 0},
    ]);
    Ok(json!({"payment":p,"breakdown":breakdown,"refunds":refunds,"activity":activity,
        "hold":{"available_at":p["available_at"],"note":"New earnings wait 3 days before they can be paid out, so a refund can be taken out of them."}}))
}
/// Refunding is the seller's decision, since only the seller knows whether it was used.
async fn refund(State(app): State<App>, h: HeaderMap, Path((app_id, id)): Path<(String, String)>, Json(body): Json<Value>) -> Result<Json<Value>> {
    let c = caller(&app, &h, &app_id, Some("test")).await?;
    let amount = match body.get("cents") {
        None | Some(Value::Null) => None,
        Some(_) => Some(cents(&body, "cents")?),
    };
    let mut tx = app.db.begin().await?;
    let refund = ledger::refund(&mut tx, &id, amount, ledger::RefundBy { kind: "seller", id: &c.by, label: &c.label }, body["reason"].as_str().unwrap_or_default(), Some(&app_id)).await?;
    let payment = ledger::payment_json(&mut tx, &id).await?;
    tx.commit().await?;
    Ok(Json(json!({"refund":refund,"payment":payment})))
}
async fn refunds(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Query(q): Q) -> Result<Json<Value>> {
    let c = caller(&app, &h, &app_id, mode_param(&q)).await?;
    let items = rows_json(&sqlx::query("SELECT to_jsonb(r) || jsonb_build_object('description',p.description,'buyer_id',(SELECT public_id FROM identities WHERE uuid=p.buyer)) \
        FROM refunds r JOIN payments p ON p.id=r.payment_id WHERE r.app_id=$1 AND r.mode=$2 ORDER BY r.created_at DESC LIMIT $3")
        .bind(&app_id).bind(&c.mode).bind(limit_of(&q)).fetch_all(&app.db).await?);
    Ok(Json(json!({"items":items,"mode":c.mode})))
}

async fn customers(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Query(q): Q) -> Result<Json<Value>> {
    let c = caller(&app, &h, &app_id, mode_param(&q)).await?;
    let items = rows_json(&sqlx::query(
        "SELECT jsonb_build_object('account',p.buyer,'id',i.public_id,'name',i.profile->>'display_name','kind',p.buyer_kind,'country',MAX(p.country),\
         'spent_cents',SUM(p.cents-p.refunded_cents),'payments',COUNT(*),'first_at',MIN(p.created_at),'last_at',MAX(p.created_at),\
         'subscriptions',(SELECT COUNT(*) FROM subscriptions s WHERE s.app_id=$1 AND s.mode=$2 AND s.subscriber=p.buyer AND s.status<>'cancelled')) \
         FROM payments p LEFT JOIN identities i ON i.uuid=p.buyer WHERE p.app_id=$1 AND p.mode=$2 GROUP BY p.buyer,i.public_id,i.profile,p.buyer_kind ORDER BY SUM(p.cents-p.refunded_cents) DESC LIMIT $3")
        .bind(&app_id).bind(&c.mode).bind(limit_of(&q)).fetch_all(&app.db).await?);
    Ok(Json(json!({"items":items,"mode":c.mode})))
}
/// The payment status of one customer: what they bought, what they're subscribed to, and whether it's paid, past due or cancelled.
async fn customer(State(app): State<App>, h: HeaderMap, Path((app_id, account)): Path<(String, String)>, Query(q): Q) -> Result<Json<Value>> {
    let c = caller(&app, &h, &app_id, mode_param(&q)).await?;
    let profile = auth::resolve(&app, &account).await?;
    let uuid = string(&profile, "uuid")?;
    let payments = rows_json(&sqlx::query(sqlx::AssertSqlSafe(format!("SELECT {} FROM payments p WHERE app_id=$1 AND mode=$2 AND buyer=$3 ORDER BY created_at DESC LIMIT 200", payment_sql())))
        .bind(&app_id).bind(&c.mode).bind(uuid).fetch_all(&app.db).await?);
    let subscriptions = rows_json(&sqlx::query(sqlx::AssertSqlSafe(format!("SELECT {} FROM subscriptions s WHERE app_id=$1 AND mode=$2 AND subscriber=$3 ORDER BY created_at DESC", ledger::FOR_SELLER)))
        .bind(&app_id).bind(&c.mode).bind(uuid).fetch_all(&app.db).await?);
    let active = subscriptions.iter().any(|s| s["status"] == "active");
    let past_due = subscriptions.iter().any(|s| s["status"] == "past_due");
    Ok(Json(json!({"customer":{"account":uuid,"id":profile["id"],"name":profile["display_name"],"kind":profile["kind"]},
        "status": if past_due { "past_due" } else if active { "subscribed" } else if payments.is_empty() { "none" } else { "paid" },
        "payments":payments,"subscriptions":subscriptions,"mode":c.mode})))
}
async fn subscriptions(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Query(q): Q) -> Result<Json<Value>> {
    let c = caller(&app, &h, &app_id, mode_param(&q)).await?;
    let status = q.get("status").cloned().unwrap_or_default();
    let items = rows_json(&sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {} || jsonb_build_object('subscriber_name',i.profile->>'display_name') \
         FROM subscriptions s LEFT JOIN identities i ON i.uuid=s.subscriber WHERE s.app_id=$1 AND s.mode=$2 AND ($3='' OR s.status=$3) ORDER BY s.created_at DESC LIMIT $4", ledger::FOR_SELLER)))
        .bind(&app_id).bind(&c.mode).bind(status).bind(limit_of(&q)).fetch_all(&app.db).await?);
    Ok(Json(json!({"items":items,"mode":c.mode})))
}
/// A seller can cancel a customer's subscription from inside their own app.
async fn cancel_subscription(State(app): State<App>, h: HeaderMap, Path((app_id, id)): Path<(String, String)>, Json(body): Json<Value>) -> Result<Json<Value>> {
    let c = caller(&app, &h, &app_id, Some("test")).await?;
    let mut tx = app.db.begin().await?;
    let owned: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM subscriptions WHERE id=$1 AND app_id=$2)").bind(&id).bind(&app_id).fetch_one(&mut *tx).await?;
    if !owned {
        return Err(Error::new(404, "subscription_not_found", "That subscription does not exist for this app."));
    }
    ledger::cancel_subscription(&mut tx, &id, flag(&body, "immediately")? == Some(true), &c.by, &c.label, body["reason"].as_str().unwrap_or("Cancelled by the seller")).await?;
    let subscription = ledger::subscription_for_seller(&mut tx, &id).await?;
    tx.commit().await?;
    Ok(Json(json!({"subscription":subscription})))
}

/// Test mode only: a renewal now, without waiting for its day, and `{"fail": true}` for one that can't be paid.
async fn renew_subscription(State(app): State<App>, h: HeaderMap, Path((app_id, id)): Path<(String, String)>, Json(body): Json<Value>) -> Result<Json<Value>> {
    caller(&app, &h, &app_id, Some("test")).await?;
    let mut tx = app.db.begin().await?;
    let owned: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM subscriptions WHERE id=$1 AND app_id=$2)").bind(&id).bind(&app_id).fetch_one(&mut *tx).await?;
    if !owned {
        return Err(Error::new(404, "subscription_not_found", "That subscription does not exist for this app."));
    }
    let result = worker::renew_early(&mut tx, &id, flag(&body, "fail")? == Some(true)).await?;
    let subscription = ledger::subscription_for_seller(&mut tx, &id).await?;
    tx.commit().await?;
    Ok(Json(json!({"result":result,"subscription":subscription})))
}

/// Pending (inside the 3 day hold), available and paid out earnings. Earnings are kept in dollars.
pub async fn earnings_of(db: impl sqlx::PgExecutor<'_>, app_id: &str, mode: &str) -> Result<(i64, i64, i64)> {
    let row = sqlx::query(
        "SELECT COALESCE(SUM(cents) FILTER (WHERE available_at>$3),0)::bigint, COALESCE(SUM(cents) FILTER (WHERE available_at<=$3),0)::bigint, \
         (SELECT COALESCE(SUM(cents),0)::bigint FROM payouts WHERE app_id=$1 AND status IN ('requested','approved','paid') AND $2='live') FROM earnings WHERE app_id=$1 AND mode=$2")
        .bind(app_id).bind(mode).bind(now()).fetch_one(db).await?;
    Ok((row.get(0), row.get(1), row.get(2)))
}
async fn earnings(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Query(q): Q) -> Result<Json<Value>> {
    let c = caller(&app, &h, &app_id, mode_param(&q)).await?;
    let (pending, available, paid_out) = earnings_of(&app.db, &app_id, &c.mode).await?;
    let entries = rows_json(&sqlx::query("SELECT to_jsonb(e) || jsonb_build_object('description',(SELECT description FROM payments WHERE id=e.payment_id)) FROM earnings e WHERE app_id=$1 AND mode=$2 ORDER BY id DESC LIMIT $3")
        .bind(&app_id).bind(&c.mode).bind(limit_of(&q)).fetch_all(&app.db).await?);
    let next: Option<i64> = sqlx::query_scalar("SELECT MIN(available_at) FROM earnings WHERE app_id=$1 AND mode=$2 AND available_at>$3").bind(&app_id).bind(&c.mode).bind(now()).fetch_one(&app.db).await?;
    Ok(Json(json!({"pending_cents":pending,"available_cents":available,"paid_out_cents":paid_out,"next_available_at":next,
        "can_request_payout":c.mode == "live" && available >= money::MIN_PAYOUT_CENTS,"minimum_payout_cents":money::MIN_PAYOUT_CENTS,"entries":entries,"mode":c.mode})))
}
async fn payouts(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Query(q): Q) -> Result<Json<Value>> {
    caller(&app, &h, &app_id, Some("test")).await?;
    let items = rows_json(&sqlx::query("SELECT to_jsonb(p) - 'details' || jsonb_build_object('you_receive',p.paid_minor) FROM payouts p WHERE app_id=$1 ORDER BY created_at DESC LIMIT $2")
        .bind(&app_id).bind(limit_of(&q)).fetch_all(&app.db).await?);
    Ok(Json(json!({"items":items})))
}
/// What a payout would be: the amount, what it costs to send, and what arrives. The author sees the cost before they confirm.
async fn quote_payout(app: &App, app_id: &str, country: &str) -> Result<Value> {
    let earned = earnings_of(&app.db, app_id, "live").await?;
    Ok(payout_terms(earned, country, app.fx(money::payout_cost(country).2).await?))
}
fn payout_terms((pending, available, _): (i64, i64, i64), country: &str, rate: f64) -> Value {
    let (cost, method, currency) = money::payout_cost(country);
    let net = (available - cost).max(0);
    let arrives = (net as f64 / 100.0 * rate * money::minor_per_unit(currency)).floor() as i64;
    json!({"available_cents":available,"pending_cents":pending,"cost_cents":cost,"method":method,"currency":currency,"fx_rate":rate,
        "you_receive_minor":arrives,"you_receive":money::format_minor(arrives, currency),
        "cost_note": if cost == 0 { "A bank transfer in India costs nothing.".to_owned() }
            else { format!("A wire outside India has a bank fee ({}) and a CA certificate ({}), taken out of this payout.", dollars(money::WIRE_FEE_CENTS), dollars(money::CA_CERTIFICATE_CENTS)) },
        "can_request":available >= money::MIN_PAYOUT_CENTS,"minimum_cents":money::MIN_PAYOUT_CENTS})
}
async fn payout_quote(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Query(q): Q) -> Result<Json<Value>> {
    caller(&app, &h, &app_id, Some("test")).await?;
    let stored: Option<String> = sqlx::query_scalar("SELECT payout_country FROM sellers WHERE app_id=$1").bind(&app_id).fetch_one(&app.db).await?;
    let country = match (q.get("country").filter(|c| !c.is_empty()), stored) {
        (Some(asked), _) => bank_country(asked)?,
        (None, Some(stored)) => stored,
        (None, None) => return Err(invalid("country is required until payout details are saved: where the seller's bank account is, like IN or US.")),
    };
    Ok(Json(quote_payout(&app, &app_id, &country).await?))
}
/// Everything that isn't IN is paid by wire, so what isn't a country at all must not pass for one.
fn bank_country(country: &str) -> Result<String> {
    api::country_of(Some(country)).map_err(|_| invalid("country must be the two letter code of the country the bank account is in, like IN or US."))
}
fn details_of(body: &Value) -> Result<(Value, String)> {
    let country = bank_country(string(body, "country")?)?;
    let bank = &body["bank"];
    let mut needed = vec!["account_number"];
    needed.push(if country == "IN" { "ifsc" } else { "swift" });
    for key in &needed {
        string(bank, key).map_err(|_| invalid(format!("bank.{key} is required.")))?;
    }
    if country == "IN" {
        string(&body["tax"], "pan").map_err(|_| invalid("tax.pan is required for sellers in India."))?;
    }
    Ok((json!({"legal_name":string(body, "legal_name")?,"country":country,"bank":bank,"tax":body["tax"]}), country))
}
fn masked(details: &Value) -> Value {
    // Counted in characters: cut in the middle of one, the answer would fail.
    let tail = |v: &Value| v.as_str().map(|s| format!("••••{}", s.chars().skip(s.chars().count().saturating_sub(4)).collect::<String>()));
    json!({"legal_name":details["legal_name"],"country":details["country"],
        "bank":{"account_number":tail(&details["bank"]["account_number"]),"ifsc":details["bank"]["ifsc"],"swift":details["bank"]["swift"],"bank_name":details["bank"]["bank_name"]},
        "tax":{"pan":tail(&details["tax"]["pan"]),"tax_id":tail(&details["tax"]["tax_id"])}})
}
async fn get_payout_details(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>) -> Result<Json<Value>> {
    caller(&app, &h, &app_id, Some("test")).await?;
    let row = sqlx::query("SELECT payout_details,payout_details_at FROM sellers WHERE app_id=$1").bind(&app_id).fetch_one(&app.db).await?;
    let details = match row.get::<Option<String>, _>(0) {
        Some(sealed) => Some(masked(&app.unseal(&sealed)?)),
        None => None,
    };
    Ok(Json(json!({"details":details,"changed_at":row.get::<Option<i64>,_>(1)})))
}
async fn save_details(tx: &mut Tx<'_>, app: &App, c: &Caller, body: &Value, authors: &[String]) -> Result<()> {
    let (details, country) = details_of(body)?;
    let old: Option<String> = sqlx::query_scalar("SELECT payout_details FROM sellers WHERE app_id=$1 FOR UPDATE").bind(&c.app_id).fetch_one(&mut **tx).await?;
    let had = old.is_some();
    if let Some(old) = old {
        app.unseal(&old)?;
    }
    // The 48 hour hold is for a change; the first details hold nothing.
    sqlx::query("UPDATE sellers SET payout_details=$2,payout_country=$3,payout_details_at=CASE WHEN $4 THEN $5 ELSE NULL END WHERE app_id=$1")
        .bind(&c.app_id).bind(app.seal(&details)?).bind(&country).bind(had).bind(now()).execute(&mut **tx).await?;
    ledger::record(tx, Entry { kind: "payout_details", actor: &c.by, label: &c.label, app: Some(&c.app_id),
        summary: format!("{} {} the payout details of '{}'", c.label, if had { "changed" } else { "saved" }, c.app_id), ..Default::default() }).await?;
    if had {
        tell(tx, authors, "live", "payoutDetailsChanged", &format!("{}:{}", c.app_id, now()),
            &format!("The bank details for '{}' payouts were changed by {}. Payouts are held for 48 hours.", c.app_id, c.label), json!({"app_id":c.app_id})).await?;
    }
    Ok(())
}
async fn author_uuids(app: &App, app_id: &str) -> Result<Vec<String>> {
    Ok(auth::authors(app, app_id).await?.iter().filter_map(|a| a["uuid"].as_str().map(str::to_owned)).collect())
}
async fn set_payout_details(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Json(body): Json<Value>) -> Result<Json<Value>> {
    real_app(&app_id)?;
    let c = caller(&app, &h, &app_id, Some("test")).await?;
    let authors = author_uuids(&app, &app_id).await?;
    let mut tx = app.db.begin().await?;
    save_details(&mut tx, &app, &c, &body, &authors).await?;
    tx.commit().await?;
    Ok(Json(json!({"saved":true,"details":masked(&details_of(&body)?.0)})))
}
/// Asks for a payout of everything available. The request goes to the admins, who pay it by hand.
async fn request_payout(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Json(body): Json<Value>) -> Result<Json<Value>> {
    let c = caller(&app, &h, &app_id, Some("live")).await?;
    let authors = author_uuids(&app, &app_id).await?;
    // Today's rate can come from another service, so it is asked for before anything is locked.
    let stored: Option<String> = sqlx::query_scalar("SELECT payout_country FROM sellers WHERE app_id=$1").bind(&app_id).fetch_one(&app.db).await?;
    let to = if body.get("legal_name").is_some() { bank_country(string(&body, "country")?)? } else { stored.unwrap_or_default() };
    let rate = app.fx(money::payout_cost(&to).2).await?;
    let mut tx = app.db.begin().await?;
    // Only when asking for the first payout do we ask for their details; they are kept for the next one.
    if body.get("legal_name").is_some() {
        save_details(&mut tx, &app, &c, &body, &authors).await?;
    }
    let s = sqlx::query("SELECT payout_details,payout_country,payout_details_at,payouts_frozen FROM sellers WHERE app_id=$1 FOR UPDATE").bind(&app_id).fetch_one(&mut *tx).await?;
    let Some(details) = s.get::<Option<String>, _>("payout_details") else {
        return Err(Error::new(422, "payout_details_needed", "The first payout needs the seller's details: legal name, bank account, and tax details like PAN for India.")
            .hint("Send legal_name, country, bank{account_number, ifsc | swift} and tax{pan} with this request. They are kept for next time."));
    };
    // Whoever pays it out has to be able to read them.
    app.unseal(&details)?;
    if s.get::<bool, _>("payouts_frozen") {
        return Err(Error::new(403, "payouts_frozen", "Payouts for this seller are frozen by Team of Silicons.").hint("Write to Team of Silicons to find out why."));
    }
    if let Some(changed) = s.get::<Option<i64>, _>("payout_details_at").filter(|at| now() - at < 2 * DAY) {
        return Err(Error::new(409, "payouts_held", "The bank details changed less than 48 hours ago, so payouts are held.")
            .data(json!({"held_until":changed + 2 * DAY})));
    }
    let country: String = s.get::<Option<String>, _>("payout_country").unwrap_or_default();
    if country != to {
        return Err(Error::new(409, "payout_details_changed", "The payout details were changed a moment ago.").hint("Look at them and ask again."));
    }
    let quote = payout_terms(earnings_of(&mut *tx, &app_id, "live").await?, &country, rate);
    let (available, cost) = (quote["available_cents"].as_i64().unwrap_or(0), quote["cost_cents"].as_i64().unwrap_or(0));
    if available < money::MIN_PAYOUT_CENTS {
        return Err(Error::new(409, "below_minimum", format!("A payout can be asked for once available earnings reach {}. They are {} now.", dollars(money::MIN_PAYOUT_CENTS), dollars(available)))
            .data(json!({"available_cents":available,"pending_cents":quote["pending_cents"]})));
    }
    // The author sees the cost before they confirm.
    if cost > 0 && body["confirm_cost_cents"].as_i64() != Some(cost) {
        return Err(Error::new(409, "confirm_cost", format!("Sending this payout costs {}, taken out of it. Confirm by sending confirm_cost_cents: {cost}.", dollars(cost)))
            .data(quote));
    }
    let id = new_id("out");
    sqlx::query("INSERT INTO payouts(id,app_id,cents,cost_cents,currency,fx_rate,paid_minor,method,status,requested_by,details,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,'requested',$9,$10,$11)")
        .bind(&id).bind(&app_id).bind(available).bind(cost).bind(quote["currency"].as_str()).bind(quote["fx_rate"].as_f64())
        .bind(quote["you_receive_minor"].as_i64()).bind(quote["method"].as_str()).bind(&c.by).bind(details).bind(now())
        .execute(&mut *tx).await?;
    sqlx::query("INSERT INTO earnings(app_id,mode,kind,cents,payout_id,available_at,created_at) VALUES($1,'live','payout',$2,$3,$4,$4)")
        .bind(&app_id).bind(-available).bind(&id).bind(now()).execute(&mut *tx).await?;
    let summary = format!("A payout of {} was requested for '{app_id}' by {} ({} arrives)", dollars(available), c.label, quote["you_receive"].as_str().unwrap_or_default());
    ledger::record(&mut tx, Entry { kind: "payout_requested", actor: &c.by, label: &c.label, app: Some(&app_id), reference: Some(&id), summary: summary.clone(), ..Default::default() }).await?;
    tell(&mut tx, &authors, "live", "payoutChanged", &format!("{id}:requested"), &summary, json!({"payout_id":id,"status":"requested","cents":available})).await?;
    let payout: Value = sqlx::query_scalar("SELECT to_jsonb(p) - 'details' FROM payouts p WHERE id=$1").bind(&id).fetch_one(&mut *tx).await?;
    tx.commit().await?;
    Ok(Json(json!({"payout":payout,"next":"An admin pays it by hand and marks it paid with the bank reference. Every author is told."})))
}

async fn get_webhook(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Query(q): Q) -> Result<Json<Value>> {
    let c = caller(&app, &h, &app_id, mode_param(&q)).await?;
    let hook: Option<Value> = sqlx::query_scalar("SELECT jsonb_build_object('url',url,'updated_at',updated_at) FROM webhooks WHERE app_id=$1 AND mode=$2").bind(&app_id).bind(&c.mode).fetch_optional(&app.db).await?;
    Ok(Json(json!({"webhook":hook,"mode":c.mode,"events":["payment.paid","payment.refunded","subscription.created","subscription.renewed","subscription.past_due","subscription.cancelled","ping"],
        "signature":"X-Payments-Signature: v1=<hex HMAC-SHA256(secret, \"{X-Payments-Timestamp}.{raw body}\")>, the same scheme as Silicon Accounts webhooks"})))
}
fn webhook_url_ok(app: &App, url: &str) -> Result<()> {
    let parsed = url::Url::parse(url).map_err(|_| invalid("url is not a valid URL."))?;
    if !matches!(parsed.scheme(), "https" | "http") {
        return Err(invalid("A webhook URL must start with https://."));
    }
    let host = parsed.host_str().unwrap_or_default();
    let local = host == "localhost" || host.parse::<std::net::IpAddr>().is_ok_and(|ip| match ip {
        std::net::IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_unspecified(),
        std::net::IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified(),
    });
    // shortcut: this checks the host as written, not what it resolves to; resolve and pin the address if sellers can't be trusted with DNS.
    if !app.config.dev() && (parsed.scheme() != "https" || local) {
        return Err(invalid("A webhook URL must be https and reachable from the internet."));
    }
    Ok(())
}
/// The secret is shown once, when the webhook is first set or with {"rotate": true}. Setting the URL again keeps it.
async fn set_webhook(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Json(body): Json<Value>) -> Result<Json<Value>> {
    real_app(&app_id)?;
    let c = caller(&app, &h, &app_id, body["mode"].as_str()).await?;
    let url = string(&body, "url")?;
    webhook_url_ok(&app, url)?;
    let rotate = flag(&body, "rotate")? == Some(true);
    let old: Option<String> = sqlx::query_scalar("SELECT secret FROM webhooks WHERE app_id=$1 AND mode=$2").bind(&app_id).bind(&c.mode).fetch_optional(&app.db).await?;
    let mut shown = Value::Null;
    if old.is_none() || rotate {
        if let Some(old) = old {
            app.unseal(&old)?;
        }
        let secret = format!("whsec_{}", random());
        sqlx::query("INSERT INTO webhooks(app_id,mode,url,secret,updated_at) VALUES($1,$2,$3,$4,$5) ON CONFLICT(app_id,mode) DO UPDATE SET url=$3,secret=$4,updated_at=$5")
            .bind(&app_id).bind(&c.mode).bind(url).bind(app.seal(&json!(secret))?).bind(now()).execute(&app.db).await?;
        shown = json!(secret);
    } else {
        sqlx::query("UPDATE webhooks SET url=$3,updated_at=$4 WHERE app_id=$1 AND mode=$2").bind(&app_id).bind(&c.mode).bind(url).bind(now()).execute(&app.db).await?;
    }
    Ok(Json(json!({"webhook":{"url":url},"secret":shown,"mode":c.mode,"note":"The secret is shown only now. Keep it on your server."})))
}
async fn remove_webhook(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Query(q): Q) -> Result<Json<Value>> {
    let c = caller(&app, &h, &app_id, mode_param(&q)).await?;
    sqlx::query("DELETE FROM webhooks WHERE app_id=$1 AND mode=$2").bind(&app_id).bind(&c.mode).execute(&app.db).await?;
    Ok(Json(json!({"removed":true})))
}
async fn test_webhook(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Query(q): Q) -> Result<Json<Value>> {
    let c = caller(&app, &h, &app_id, mode_param(&q)).await?;
    let mut tx = app.db.begin().await?;
    if !is_demo(&app_id) && !sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM webhooks WHERE app_id=$1 AND mode=$2)").bind(&app_id).bind(&c.mode).fetch_one(&mut *tx).await? {
        return Err(Error::new(409, "no_webhook", format!("'{app_id}' has no webhook in {} mode, so there is nowhere to send a ping.", c.mode)).hint("Set one with PUT /v1/apps/{app}/webhook."));
    }
    notify::webhook(&mut tx, &app_id, &c.mode, "ping", json!({"message":"Silicon Payments can reach this webhook."})).await?;
    tx.commit().await?;
    Ok(Json(json!({"queued":true,"see":"GET /v1/apps/{app}/deliveries"})))
}
async fn deliveries(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Query(q): Q) -> Result<Json<Value>> {
    let c = caller(&app, &h, &app_id, mode_param(&q)).await?;
    let items = rows_json(&sqlx::query("SELECT to_jsonb(d) - 'body' || jsonb_build_object('body',d.body::jsonb) FROM deliveries d WHERE app_id=$1 AND mode=$2 ORDER BY seq DESC LIMIT $3")
        .bind(&app_id).bind(&c.mode).bind(limit_of(&q)).fetch_all(&app.db).await?);
    Ok(Json(json!({"items":items,"mode":c.mode})))
}
/// Sends a delivery again with the same event id, and a fresh 72 hours of retries.
async fn replay(State(app): State<App>, h: HeaderMap, Path((app_id, id)): Path<(String, String)>) -> Result<Json<Value>> {
    real_app(&app_id)?;
    caller(&app, &h, &app_id, Some("test")).await?;
    let done = sqlx::query("UPDATE deliveries SET status='pending',attempts=0,last_status=NULL,last_error=NULL,next_at=$3,created_at=$3 WHERE id=$1 AND app_id=$2").bind(&id).bind(&app_id).bind(now()).execute(&app.db).await?.rows_affected();
    if done == 0 {
        return Err(Error::new(404, "delivery_not_found", "That delivery does not exist for this app."));
    }
    Ok(Json(json!({"queued":true})))
}

async fn org_funds(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Query(q): Q) -> Result<Json<Value>> {
    let c = caller(&app, &h, &app_id, mode_param(&q)).await?;
    let items = rows_json(&sqlx::query("SELECT jsonb_build_object('org_id',b.owner_id,'cents',f.cents,'updated_at',f.updated_at) FROM app_funds f JOIN balances b ON b.id=f.balance_id WHERE f.app_id=$1 AND b.mode=$2 AND f.cents>0")
        .bind(&app_id).bind(&c.mode).fetch_all(&app.db).await?);
    Ok(Json(json!({"items":items,"mode":c.mode})))
}
/// Money an org gave to this app can only be spent here, and the app decides how the org's members use it.
async fn charge_org_fund(State(app): State<App>, h: HeaderMap, Path((app_id, org)): Path<(String, String)>, Json(body): Json<Value>) -> Result<Json<Value>> {
    let c = caller(&app, &h, &app_id, body["mode"].as_str()).await?;
    let (amount, description) = (cents(&body, "cents")?, string(&body, "description")?);
    let member = match body["member"].as_str() {
        Some(id) => Some(auth::resolve(&app, id).await?),
        None => None,
    };
    let mut tx = app.db.begin().await?;
    let balance = ledger::balance(&mut tx, "org", &org, &c.mode).await?;
    let have: i64 = sqlx::query_scalar("SELECT cents FROM app_funds WHERE balance_id=$1 AND app_id=$2 FOR UPDATE").bind(&balance.id).bind(&app_id).fetch_optional(&mut *tx).await?.unwrap_or(0);
    if have < amount {
        return Err(Error::new(402, "not_enough_app_fund", format!("The org has given this app {} and this needs {}. Nothing was charged.", dollars(have), dollars(amount)))
            .data(json!({"have_cents":have,"need_cents":amount,"short_cents":amount-have})));
    }
    // Move it back through the balance and pay it at once, so it is one ordinary sale with its fee, earnings and history.
    sqlx::query("UPDATE app_funds SET cents=cents-$3,updated_at=$4 WHERE balance_id=$1 AND app_id=$2").bind(&balance.id).bind(&app_id).bind(amount).bind(now()).execute(&mut *tx).await?;
    sqlx::query("UPDATE balances SET cents=cents+$2 WHERE id=$1").bind(&balance.id).bind(amount).execute(&mut *tx).await?;
    ledger::record(&mut tx, Entry { kind: "app_fund_used", actor: &c.by, label: &c.label, balance: Some(&balance.id), app: Some(&app_id), cents: amount,
        summary: format!("{} of the money given to {app_id} was used", dollars(amount)), ..Default::default() }).await?;
    let balance = ledger::balance_by_id(&mut tx, &balance.id).await?;
    let (buyer_uuid, buyer_kind, buyer_label) = match &member {
        Some(m) => (string(m, "uuid")?.to_owned(), m["kind"].as_str().unwrap_or("carbon").to_owned(), m["id"].as_str().unwrap_or_default().to_owned()),
        None => (org.clone(), "org".to_owned(), org.clone()),
    };
    let mut src = ledger::Source { balance, budget: None, needs_budget: false };
    let payment = ledger::pay(&mut tx, &ledger::Buyer { uuid: &buyer_uuid, kind: &buyer_kind, label: &buyer_label }, &c.by, &mut src, false, ledger::Sale {
        app_id: &app_id, mode: &c.mode, cents: amount, description, kind: "org_fund", checkout_id: None, product_id: None, subscription_id: None, topup_id: None,
        metadata: if body["metadata"].is_object() { body["metadata"].clone() } else { json!({}) },
    }).await?;
    tx.commit().await?;
    Ok(Json(json!({"payment":payment,"fund_left_cents":have-amount})))
}

/// Everything about a seller's sales in one answer, the way Dodo Payments lays it out: volume, the fee and
/// refund breakdown, customers, countries, products, subscriptions and how checkouts convert.
async fn analytics(State(app): State<App>, h: HeaderMap, Path(app_id): Path<String>, Query(q): Q) -> Result<Json<Value>> {
    let c = caller(&app, &h, &app_id, mode_param(&q)).await?;
    let days = q.get("days").and_then(|d| d.parse::<i64>().ok()).unwrap_or(30).clamp(1, 3650);
    let (to, from) = (now(), now() - days * DAY);
    let previous = from - days * DAY;
    let one = |sql: &'static str, a: i64, b: i64| {
        let (db, app_id, mode) = (app.db.clone(), app_id.clone(), c.mode.clone());
        async move { Ok::<Value, Error>(sqlx::query_scalar::<_, Value>(sql).bind(app_id).bind(mode).bind(a).bind(b).fetch_one(&db).await?) }
    };
    let many = |sql: &'static str| {
        let (db, app_id, mode) = (app.db.clone(), app_id.clone(), c.mode.clone());
        async move { Ok::<Vec<Value>, Error>(rows_json(&sqlx::query(sql).bind(app_id).bind(mode).bind(from).bind(to).fetch_all(&db).await?)) }
    };
    const TOTALS: &str = "SELECT jsonb_build_object(\
        'gross_cents',COALESCE(SUM(cents),0),'payments',COUNT(*),'fee_cents',COALESCE(SUM(fee_cents),0),\
        'customers',COUNT(DISTINCT buyer),'average_order_cents',COALESCE(ROUND(AVG(cents)),0),\
        'refunded_cents',(SELECT COALESCE(SUM(r.cents),0) FROM refunds r WHERE r.app_id=$1 AND r.mode=$2 AND r.created_at>=$3 AND r.created_at<$4),\
        'fee_returned_cents',(SELECT COALESCE(SUM(r.fee_cents),0) FROM refunds r WHERE r.app_id=$1 AND r.mode=$2 AND r.created_at>=$3 AND r.created_at<$4),\
        'refunds',(SELECT COUNT(*) FROM refunds r WHERE r.app_id=$1 AND r.mode=$2 AND r.created_at>=$3 AND r.created_at<$4),\
        'new_customers',(SELECT COUNT(*) FROM (SELECT buyer FROM payments WHERE app_id=$1 AND mode=$2 GROUP BY buyer HAVING MIN(created_at)>=$3 AND MIN(created_at)<$4) n),\
        'net_cents',(SELECT COALESCE(SUM(e.cents),0) FROM earnings e WHERE e.app_id=$1 AND e.mode=$2 AND e.kind IN ('sale','refund') AND e.created_at>=$3 AND e.created_at<$4)\
        ) FROM payments WHERE app_id=$1 AND mode=$2 AND created_at>=$3 AND created_at<$4";
    let (current, before) = (one(TOTALS, from, to).await?, one(TOTALS, previous, from).await?);
    let by_day = many("SELECT jsonb_build_object('day',to_char(to_timestamp(created_at),'YYYY-MM-DD'),'gross_cents',SUM(cents),'net_cents',SUM(cents-fee_cents),'fee_cents',SUM(fee_cents),'payments',COUNT(*)) \
        FROM payments WHERE app_id=$1 AND mode=$2 AND created_at>=$3 AND created_at<$4 GROUP BY to_char(to_timestamp(created_at),'YYYY-MM-DD') ORDER BY to_char(to_timestamp(created_at),'YYYY-MM-DD')").await?;
    let by_country = many("SELECT jsonb_build_object('country',COALESCE(country,'??'),'gross_cents',SUM(cents),'net_cents',SUM(cents-fee_cents),'fee_cents',SUM(fee_cents),'payments',COUNT(*),'customers',COUNT(DISTINCT buyer)) \
        FROM payments WHERE app_id=$1 AND mode=$2 AND created_at>=$3 AND created_at<$4 GROUP BY COALESCE(country,'??') ORDER BY SUM(cents) DESC").await?;
    let by_product = many("SELECT jsonb_build_object('product_id',product_id,'name',MAX(description),'gross_cents',SUM(cents),'payments',COUNT(*)) \
        FROM payments WHERE app_id=$1 AND mode=$2 AND created_at>=$3 AND created_at<$4 GROUP BY product_id,description ORDER BY SUM(cents) DESC LIMIT 20").await?;
    let by_buyer_kind = many("SELECT jsonb_build_object('kind',buyer_kind,'gross_cents',SUM(cents),'payments',COUNT(*),'customers',COUNT(DISTINCT buyer)) \
        FROM payments WHERE app_id=$1 AND mode=$2 AND created_at>=$3 AND created_at<$4 GROUP BY buyer_kind ORDER BY SUM(cents) DESC").await?;
    let by_kind = many("SELECT jsonb_build_object('kind',kind,'gross_cents',SUM(cents),'payments',COUNT(*)) \
        FROM payments WHERE app_id=$1 AND mode=$2 AND created_at>=$3 AND created_at<$4 GROUP BY kind ORDER BY SUM(cents) DESC").await?;
    let by_fee = many("SELECT jsonb_build_object('fee_bps',fee_bps,'gross_cents',SUM(cents),'fee_cents',SUM(fee_cents),'payments',COUNT(*)) \
        FROM payments WHERE app_id=$1 AND mode=$2 AND created_at>=$3 AND created_at<$4 GROUP BY fee_bps ORDER BY fee_bps").await?;
    let top_customers = many("SELECT jsonb_build_object('account',p.buyer,'id',MAX(i.public_id),'kind',MAX(p.buyer_kind),'country',MAX(p.country),'spent_cents',SUM(p.cents-p.refunded_cents),'payments',COUNT(*)) \
        FROM payments p LEFT JOIN identities i ON i.uuid=p.buyer WHERE p.app_id=$1 AND p.mode=$2 AND p.created_at>=$3 AND p.created_at<$4 GROUP BY p.buyer ORDER BY SUM(p.cents-p.refunded_cents) DESC LIMIT 10").await?;
    let checkouts = one("SELECT jsonb_build_object('opened',COUNT(*),'paid',COUNT(*) FILTER (WHERE status='paid'),'expired',COUNT(*) FILTER (WHERE status='expired'),\
        'still_open',COUNT(*) FILTER (WHERE status='open'),'cancelled',COUNT(*) FILTER (WHERE status='cancelled')) FROM checkouts WHERE app_id=$1 AND mode=$2 AND created_at>=$3 AND created_at<$4", from, to).await?;
    let subs = one("SELECT jsonb_build_object(\
        'active',COUNT(*) FILTER (WHERE status='active'),'past_due',COUNT(*) FILTER (WHERE status='past_due'),'cancelled',COUNT(*) FILTER (WHERE status='cancelled'),\
        'cancelling',COUNT(*) FILTER (WHERE status='active' AND cancel_at_period_end),\
        'mrr_cents',COALESCE(SUM(CASE WHEN period='year' THEN cents/12 ELSE cents END) FILTER (WHERE status IN ('active','past_due') AND NOT cancel_at_period_end),0),\
        'new_mrr_cents',COALESCE(SUM(CASE WHEN period='year' THEN cents/12 ELSE cents END) FILTER (WHERE created_at>=$3 AND created_at<$4 AND status<>'cancelled'),0),\
        'churned_mrr_cents',COALESCE(SUM(CASE WHEN period='year' THEN cents/12 ELSE cents END) FILTER (WHERE status='cancelled' AND cancelled_at>=$3 AND cancelled_at<$4),0),\
        'new',COUNT(*) FILTER (WHERE created_at>=$3 AND created_at<$4),'churned',COUNT(*) FILTER (WHERE status='cancelled' AND cancelled_at>=$3 AND cancelled_at<$4),\
        'by_silicons',COUNT(*) FILTER (WHERE subscriber_kind='silicon' AND status<>'cancelled')) FROM subscriptions WHERE app_id=$1 AND mode=$2", from, to).await?;
    let (pending, available, paid_out) = earnings_of(&app.db, &app_id, &c.mode).await?;
    let sales: i64 = sqlx::query_scalar("SELECT COALESCE(SUM(cents-refunded_cents),0)::bigint FROM payments WHERE app_id=$1 AND mode=$2").bind(&app_id).bind(&c.mode).fetch_one(&app.db).await?;
    let n = |v: &Value, k: &str| v[k].as_i64().unwrap_or(0);
    let opened = n(&checkouts, "opened").max(1);
    let mrr = n(&subs, "mrr_cents");
    Ok(Json(json!({
        "mode":c.mode,"days":days,"from":from,"to":to,
        "totals":current,"previous":before,
        // Gross volume down to net volume, one line for each thing taken out or put back.
        "breakdown":[
            {"label":"Gross volume","cents":n(&current,"gross_cents")},
            {"label":"Team of Silicons fees","cents":-n(&current,"fee_cents")},
            {"label":"Refunds","cents":-n(&current,"refunded_cents")},
            {"label":"Fees returned on refunds","cents":n(&current,"fee_returned_cents")},
            {"label":"Net volume","cents":n(&current,"net_cents"),"total":true}],
        "by_day":by_day,"by_country":by_country,"by_product":by_product,"by_buyer_kind":by_buyer_kind,"by_payment_kind":by_kind,"by_fee_rate":by_fee,
        "top_customers":top_customers,
        "checkouts":checkouts,"checkout_conversion_bps":n(&checkouts,"paid") * 10_000 / opened,
        "refund_rate_bps": if n(&current,"gross_cents") > 0 { n(&current,"refunded_cents") * 10_000 / n(&current,"gross_cents") } else { 0 },
        "subscriptions":subs,"projected_arr_cents":mrr * 12,
        "earnings":{"pending_cents":pending,"available_cents":available,"paid_out_cents":paid_out},
        "fee_tier":{"sales_cents":sales,"threshold_cents":money::FEE_THRESHOLD_CENTS,"reached":sales >= money::FEE_THRESHOLD_CENTS,
            "india_bps":money::fee_bps(Some("IN"), sales),"elsewhere_bps":money::fee_bps(None, sales)},
    })))
}
