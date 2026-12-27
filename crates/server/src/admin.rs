//! What admins at Team of Silicons do, so that when something goes wrong it can always be put right.
//! Everything an admin does is kept in the history with who did it and why. None of this is in the CLI or package.
use super::*;
use crate::api::{Q, limit_of};
use crate::auth::Actor;
use crate::ledger::{self, Entry};
use crate::notify::tell;
use axum::extract::{Path, Query};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/v1/admin/overview", get(overview))
        .route("/v1/admin/list/{what}", get(list))
        .route("/v1/admin/economics", get(economics))
        .route("/v1/admin/sellers/{app}/{action}", post(seller_action))
        .route("/v1/admin/payments/{id}/reverse", post(reverse_payment))
        .route("/v1/admin/subscriptions/{id}/refund", post(refund_subscription))
        .route("/v1/admin/balances/{id}/refund-unused", post(refund_unused))
        .route("/v1/admin/balances/{id}/{action}", post(balance_action))
        .route("/v1/admin/budgets/{id}/{action}", post(budget_action))
        .route("/v1/admin/payouts/{id}/{action}", post(payout_action))
        .route("/v1/admin/reconcile", post(reconcile_now))
}

async fn admin(app: &App, h: &HeaderMap) -> Result<Actor> {
    let a = auth::actor(app, h).await?;
    if !a.admin {
        return Err(Error::new(403, "admin_only", "Only admins at Team of Silicons can do this."));
    }
    Ok(a)
}
/// Every admin change says why.
fn reason(body: &Value) -> Result<&str> {
    string(body, "reason").map_err(|_| invalid("reason is required: everything an admin does is kept in the history with who did it and why."))
}

/// Real money only. The lists hold test mode too, each row saying which it is.
async fn overview(State(app): State<App>, h: HeaderMap) -> Result<Json<Value>> {
    admin(&app, &h).await?;
    let totals: Value = sqlx::query_scalar(
        "SELECT jsonb_build_object(\
         'balances_cents',(SELECT COALESCE(SUM(cents),0) FROM balances WHERE mode='live'),\
         'set_aside_cents',(SELECT COALESCE(SUM(b.held_cents),0) FROM budgets b JOIN balances x ON x.id=b.balance_id WHERE x.mode='live'),\
         'app_funds_cents',(SELECT COALESCE(SUM(f.cents),0) FROM app_funds f JOIN balances x ON x.id=f.balance_id WHERE x.mode='live'),\
         'topups_cents',(SELECT COALESCE(SUM(cents),0) FROM topups WHERE mode='live' AND status='paid'),\
         'topups',(SELECT COUNT(*) FROM topups WHERE mode='live' AND status='paid'),\
         'sales_cents',(SELECT COALESCE(SUM(cents-refunded_cents),0) FROM payments WHERE mode='live'),\
         'payments',(SELECT COUNT(*) FROM payments WHERE mode='live'),\
         'fees_cents',(SELECT COALESCE(SUM(fee_cents-fee_refunded_cents),0) FROM payments WHERE mode='live'),\
         'gateway_cost_cents',(SELECT COALESCE(SUM(cost_cents),0) FROM topups WHERE mode='live' AND status='paid'),\
         'earnings_owed_cents',(SELECT COALESCE(SUM(cents),0) FROM earnings WHERE mode='live'),\
         'active_subscriptions',(SELECT COUNT(*) FROM subscriptions WHERE mode='live' AND status='active'),\
         'past_due_subscriptions',(SELECT COUNT(*) FROM subscriptions WHERE mode='live' AND status='past_due'),\
         'open_requests',(SELECT COUNT(*) FROM requests r JOIN balances x ON x.id=r.balance_id WHERE r.status='open' AND x.mode='live'),\
         'sellers_waiting',(SELECT COUNT(*) FROM sellers WHERE status='requested'),\
         'payouts_waiting',(SELECT COUNT(*) FROM payouts WHERE status IN ('requested','approved')),\
         'frozen_balances',(SELECT COUNT(*) FROM balances WHERE frozen AND mode='live'))",
    )
    .fetch_one(&app.db)
    .await?;
    let feed = rows_json(&sqlx::query("SELECT to_jsonb(x) FROM history x WHERE balance_id IS NULL OR EXISTS(SELECT 1 FROM balances b WHERE b.id=x.balance_id AND b.mode='live') ORDER BY id DESC LIMIT 100").fetch_all(&app.db).await?);
    let whole = worker::WHOLE_DAY;
    let last: Option<Value> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT to_jsonb(r) || jsonb_build_object('whole_day',{whole}) FROM reconciliations r ORDER BY id DESC LIMIT 1"))).fetch_optional(&app.db).await?;
    // The last day that was checked as a whole. A look at today doesn't hide what the nightly check found.
    let last_whole: Option<Value> =
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT to_jsonb(r) || jsonb_build_object('whole_day',true) FROM reconciliations r WHERE {whole} ORDER BY day DESC,id DESC LIMIT 1"))).fetch_optional(&app.db).await?;
    Ok(Json(json!({"totals":totals,"feed":feed,"last_reconciliation":last,"last_whole_day":last_whole})))
}

/// Every top-up, payment, subscription, refund, request and payout as it happens.
async fn list(State(app): State<App>, h: HeaderMap, Path(what): Path<String>, Query(q): Q) -> Result<Json<Value>> {
    admin(&app, &h).await?;
    let who = |column: &str| format!("(SELECT public_id FROM identities WHERE uuid={column})");
    let sql = match what.as_str() {
        "topups" => format!("SELECT to_jsonb(t) - 'rzp_customer_id' || jsonb_build_object('by',{}) FROM topups t ORDER BY created_at DESC LIMIT $1", who("t.actor")),
        "payments" => format!("SELECT to_jsonb(p) || jsonb_build_object('buyer_id',{}) FROM payments p ORDER BY created_at DESC LIMIT $1", who("p.buyer")),
        "subscriptions" => format!("SELECT to_jsonb(s) - 'rzp_token_id' || jsonb_build_object('subscriber_id',{}) FROM subscriptions s ORDER BY created_at DESC LIMIT $1", who("s.subscriber")),
        "refunds" => format!("SELECT to_jsonb(r) || jsonb_build_object('description',p.description,'buyer_id',{}) FROM refunds r JOIN payments p ON p.id=r.payment_id ORDER BY r.created_at DESC LIMIT $1", who("p.buyer")),
        "requests" => format!("SELECT to_jsonb(r) || jsonb_build_object('silicon_id',{},'mode',(SELECT mode FROM balances WHERE id=r.balance_id)) FROM requests r ORDER BY created_at DESC LIMIT $1", who("r.silicon")),
        "payouts" => "SELECT to_jsonb(p) - 'details' FROM payouts p ORDER BY created_at DESC LIMIT $1".into(),
        "sellers" => "SELECT to_jsonb(s) - 'payout_details' || jsonb_build_object('sales_cents',(SELECT COALESCE(SUM(cents-refunded_cents),0) FROM payments WHERE app_id=s.app_id AND mode='live'),\
            'earnings_cents',(SELECT COALESCE(SUM(cents),0) FROM earnings WHERE app_id=s.app_id AND mode='live')) FROM sellers s WHERE app_id NOT LIKE 'demo:%' ORDER BY (status='requested') DESC, created_at DESC LIMIT $1".into(),
        "balances" => "SELECT to_jsonb(b) || jsonb_build_object('owner',COALESCE((SELECT public_id FROM identities WHERE uuid=b.owner_id),b.owner_id),\
            'set_aside_cents',(SELECT COALESCE(SUM(held_cents),0) FROM budgets WHERE balance_id=b.id)) FROM balances b ORDER BY cents DESC LIMIT $1".into(),
        "budgets" => format!("SELECT to_jsonb(b) || jsonb_build_object('holder_id',{},'mode',(SELECT mode FROM balances WHERE id=b.balance_id)) FROM budgets b WHERE status<>'removed' ORDER BY created_at DESC LIMIT $1", who("b.holder")),
        "history" => "SELECT to_jsonb(x) || jsonb_build_object('mode',(SELECT mode FROM balances WHERE id=x.balance_id)) FROM history x ORDER BY id DESC LIMIT $1".into(),
        "admin-actions" => "SELECT to_jsonb(x) || jsonb_build_object('mode',(SELECT mode FROM balances WHERE id=x.balance_id)) FROM history x WHERE admin ORDER BY id DESC LIMIT $1".into(),
        "reconciliations" => format!("SELECT to_jsonb(r) || jsonb_build_object('whole_day',{}) FROM reconciliations r ORDER BY id DESC LIMIT $1", worker::WHOLE_DAY),
        other => return Err(invalid(format!("'{other}' can't be listed."))),
    };
    let mut items = rows_json(&sqlx::query(sqlx::AssertSqlSafe(sql)).bind(limit_of(&q)).fetch_all(&app.db).await?);
    if what == "payouts" {
        // Admins pay by hand, so they need the bank details of each payout.
        for item in &mut items {
            let sealed: String = sqlx::query_scalar("SELECT details FROM payouts WHERE id=$1").bind(item["id"].as_str()).fetch_one(&app.db).await?;
            item["details"] = app.unseal(&sealed)?;
        }
    }
    Ok(Json(json!({"items":items})))
}

/// What a transaction really costs and what Team of Silicons takes: Razorpay's fee on the money coming in
/// against the fee kept on sales, for every kind of buyer.
async fn economics(State(app): State<App>, h: HeaderMap, Query(q): Q) -> Result<Json<Value>> {
    admin(&app, &h).await?;
    let mode = api::mode_of(&q)?;
    let rows = |sql: &'static str| {
        let db = app.db.clone();
        async move { Ok::<Vec<Value>, Error>(rows_json(&sqlx::query(sql).bind(mode).fetch_all(&db).await?)) }
    };
    let money_in = rows("SELECT jsonb_build_object('country',country,'currency',currency,'method',COALESCE(method,'?'),'international',COALESCE(international,false),\
        'card',NULLIF(CONCAT_WS(' ',card_network,card_type),''),'topups',COUNT(*),'credited_cents',SUM(cents),'cost_cents',SUM(cost_cents),'fx_loss_cents',COALESCE(SUM(fx_loss_cents*(cents-refunded_cents)/NULLIF(cents,0)),0),\
        'all_in_cost_bps',ROUND(SUM(cost_cents+COALESCE(fx_loss_cents*(cents-refunded_cents)/NULLIF(cents,0),0))*10000.0/NULLIF(SUM(cents),0)),\
        'gateway_fee_paise',SUM(rzp_fee_paise),'gateway_gst_paise',SUM(rzp_tax_paise),'buyer_gst_minor',SUM(tax_minor),'paid_minor',SUM(paid_minor),\
        'cost_bps',ROUND(SUM(cost_cents)*10000.0/NULLIF(SUM(cents),0)),\
        'cost_bps_without_gst',ROUND(SUM(cost_cents*(1-rzp_tax_paise::float8/NULLIF(rzp_fee_paise,0)))*10000.0/NULLIF(SUM(cents),0))) \
        FROM topups WHERE mode=$1 AND status='paid' GROUP BY country,currency,method,international,card_network,card_type ORDER BY SUM(cents) DESC").await?;
    let sales = rows("SELECT jsonb_build_object('region',CASE WHEN (country='IN') THEN 'India' ELSE 'Elsewhere' END,'fee_bps',fee_bps,'buyer_kind',buyer_kind,'kind',kind,\
        'payments',COUNT(*),'sold_cents',SUM(cents),'fee_cents',SUM(fee_cents),'refunded_cents',SUM(refunded_cents),'fee_returned_cents',SUM(fee_refunded_cents),\
        'fee_kept_cents',SUM(fee_cents-fee_refunded_cents),'seller_gets_cents',SUM((cents-refunded_cents)-(fee_cents-fee_refunded_cents))) \
        FROM payments WHERE mode=$1 GROUP BY (country='IN'),fee_bps,buyer_kind,kind ORDER BY (country='IN') DESC,fee_bps,buyer_kind,kind").await?;
    let totals: Value = sqlx::query_scalar(
        "SELECT jsonb_build_object(\
         'credited_cents',(SELECT COALESCE(SUM(cents),0) FROM topups WHERE mode=$1 AND status='paid'),\
         'gateway_cost_cents',(SELECT COALESCE(SUM(cost_cents),0) FROM topups WHERE mode=$1 AND status='paid'),\
         'gateway_gst_cents',(SELECT COALESCE(ROUND(SUM(cost_cents*rzp_tax_paise::float8/NULLIF(rzp_fee_paise,0))),0) FROM topups WHERE mode=$1 AND status='paid'),\
         'fx_loss_cents',(SELECT COALESCE(SUM(fx_loss_cents*(cents-refunded_cents)/NULLIF(cents,0)),0) FROM topups WHERE mode=$1 AND status='paid'),\
         'sold_cents',(SELECT COALESCE(SUM(cents-refunded_cents),0) FROM payments WHERE mode=$1),\
         'fee_kept_cents',(SELECT COALESCE(SUM(fee_cents-fee_refunded_cents),0) FROM payments WHERE mode=$1),\
         'refunded_cents',(SELECT COALESCE(SUM(refunded_cents),0) FROM payments WHERE mode=$1),\
         'unspent_cents',(SELECT COALESCE(SUM(cents),0) FROM balances WHERE mode=$1) + (SELECT COALESCE(SUM(b.held_cents),0) FROM budgets b JOIN balances x ON x.id=b.balance_id WHERE x.mode=$1)\
            + (SELECT COALESCE(SUM(f.cents),0) FROM app_funds f JOIN balances x ON x.id=f.balance_id WHERE x.mode=$1),\
         'sent_back_cents',(SELECT COALESCE(SUM(refunded_cents),0) FROM topups WHERE mode=$1))")
        .bind(mode)
        .fetch_one(&app.db)
        .await?;
    let n = |k: &str| totals[k].as_i64().unwrap_or(0);
    Ok(Json(json!({"mode":mode,"money_in":money_in,"sales":sales,"totals":totals,
        "margin_cents":n("fee_kept_cents") - n("gateway_cost_cents") - n("fx_loss_cents"),
        "margin_cents_if_gst_claimed":n("fee_kept_cents") - (n("gateway_cost_cents") - n("gateway_gst_cents")) - n("fx_loss_cents"),
        "notes":["Razorpay charges when money is added, on everything the buyer pays including GST. The fee is kept only when that money is spent on a sale.",
            "Money that is added and not spent yet has already cost its gateway fee and has earned nothing.",
            "A refunded sale gives the seller its fee back, and Razorpay keeps what it charged.",
            "For money paid in another currency Razorpay uses its own exchange rate. The exchange rate loss is what that cost against the day's rate, less the share sent back: a refund takes back the same rupees the payment brought in (measured in test mode), so only Razorpay's fee is lost on it."]})))
}

async fn seller_action(State(app): State<App>, h: HeaderMap, Path((app_id, action)): Path<(String, String)>, Json(body): Json<Value>) -> Result<Json<Value>> {
    let a = admin(&app, &h).await?;
    let why = reason(&body)?;
    let authors: Vec<String> = auth::authors(&app, &app_id).await?.iter().filter_map(|x| x["uuid"].as_str().map(str::to_owned)).collect();
    let mut tx = app.db.begin().await?;
    let status: String = sqlx::query_scalar("SELECT status FROM sellers WHERE app_id=$1 FOR UPDATE").bind(&app_id).fetch_optional(&mut *tx).await?
        .ok_or_else(|| Error::new(404, "seller_not_found", "That app has never opened its Payments page."))?;
    let (sql, said) = match action.as_str() {
        "approve" => ("UPDATE sellers SET status='approved',decided_by=$2,decided_at=$3,decline_reason=NULL WHERE app_id=$1", "approved to take payments"),
        "decline" => ("UPDATE sellers SET status='declined',decided_by=$2,decided_at=$3,decline_reason=$4 WHERE app_id=$1", "declined"),
        "pause" => ("UPDATE sellers SET status='paused',decided_by=$2,decided_at=$3 WHERE app_id=$1", "paused"),
        "resume" => ("UPDATE sellers SET status='approved',decided_by=$2,decided_at=$3 WHERE app_id=$1", "resumed"),
        "freeze-payouts" => ("UPDATE sellers SET payouts_frozen=true WHERE app_id=$1 AND $2<>'' AND $3>0", "frozen for payouts"),
        "unfreeze-payouts" => ("UPDATE sellers SET payouts_frozen=false WHERE app_id=$1 AND $2<>'' AND $3>0", "unfrozen for payouts"),
        other => return Err(invalid(format!("'{other}' is not something an admin does to a seller."))),
    };
    if matches!(action.as_str(), "pause") && status != "approved" || action == "resume" && status != "paused" {
        return Err(Error::new(409, "wrong_status", format!("'{app_id}' is '{status}', so it can't be {said}.")));
    }
    let mut query = sqlx::query(sql).bind(&app_id).bind(&a.uuid).bind(now());
    if action == "decline" {
        query = query.bind(why);
    }
    query.execute(&mut *tx).await?;
    let summary = format!("'{app_id}' was {said}");
    ledger::record(&mut tx, Entry { kind: "seller_decided", actor: &a.uuid, label: &a.id, app: Some(&app_id), summary: summary.clone(), reason: Some(why), admin: true, ..Default::default() }).await?;
    if matches!(action.as_str(), "approve" | "decline") {
        tell(&mut tx, &authors, "live", "sellerDecided", &format!("{app_id}:{action}:{}", now()),
            &format!("{summary}{}", if action == "decline" { format!(": {why}") } else { ". Accept the seller agreement to take real money.".into() }), json!({"app_id":app_id,"status":action})).await?;
    }
    tx.commit().await?;
    Ok(Json(json!({"app_id":app_id,"done":said})))
}

/// Reverses a payment: the buyer gets it back, it comes out of the seller's earnings, and the seller gets its fee back.
async fn reverse_payment(State(app): State<App>, h: HeaderMap, Path(id): Path<String>, Json(body): Json<Value>) -> Result<Json<Value>> {
    let a = admin(&app, &h).await?;
    let why = reason(&body)?;
    // Left out means all of it. A zero is a mistake, never "all".
    let amount = if body["cents"].is_null() { None } else { Some(crate::cents(&body, "cents")?) };
    let mut tx = app.db.begin().await?;
    let refund = ledger::refund(&mut tx, &id, amount, ledger::RefundBy { kind: "admin", id: &a.uuid, label: &a.id }, why, None).await?;
    tx.commit().await?;
    Ok(Json(json!({"refund":refund})))
}
/// Refunds a subscription's latest payment and ends it now.
async fn refund_subscription(State(app): State<App>, h: HeaderMap, Path(id): Path<String>, Json(body): Json<Value>) -> Result<Json<Value>> {
    let a = admin(&app, &h).await?;
    let why = reason(&body)?;
    let mut tx = app.db.begin().await?;
    let payment: String = sqlx::query_scalar("SELECT id FROM payments WHERE subscription_id=$1 AND refunded_cents<cents ORDER BY created_at DESC LIMIT 1").bind(&id).fetch_optional(&mut *tx).await?
        .ok_or_else(|| Error::new(404, "nothing_to_refund", "That subscription has no payment left to refund."))?;
    let refund = ledger::refund(&mut tx, &payment, None, ledger::RefundBy { kind: "admin", id: &a.uuid, label: &a.id }, why, None).await?;
    let subscription = ledger::cancel_subscription(&mut tx, &id, true, &a.uuid, &a.id, why).await?;
    tx.commit().await?;
    Ok(Json(json!({"refund":refund,"subscription":subscription})))
}

async fn balance_action(State(app): State<App>, h: HeaderMap, Path((id, action)): Path<(String, String)>, Json(body): Json<Value>) -> Result<Json<Value>> {
    let a = admin(&app, &h).await?;
    let why = reason(&body)?;
    let freeze = match action.as_str() {
        "freeze" => true,
        "unfreeze" => false,
        other => return Err(invalid(format!("'{other}' is not something an admin does to a balance."))),
    };
    let mut tx = app.db.begin().await?;
    let balance = ledger::balance_by_id(&mut tx, &id).await?;
    let owner = auth::label(&mut *tx, &balance.owner_id).await;
    sqlx::query("UPDATE balances SET frozen=$2 WHERE id=$1").bind(&id).bind(freeze).execute(&mut *tx).await?;
    ledger::record(&mut tx, Entry { kind: if freeze { "balance_frozen" } else { "balance_unfrozen" }, actor: &a.uuid, label: &a.id, balance: Some(&balance.id),
        summary: format!("The Silicon Balance of {owner} was {}", if freeze { "frozen" } else { "unfrozen" }), reason: Some(why), admin: true, ..Default::default() }).await?;
    tx.commit().await?;
    Ok(Json(json!({"balance_id":id,"frozen":freeze})))
}
async fn budget_action(State(app): State<App>, h: HeaderMap, Path((id, action)): Path<(String, String)>, Json(body): Json<Value>) -> Result<Json<Value>> {
    let a = admin(&app, &h).await?;
    let why = reason(&body)?;
    let freeze = match action.as_str() {
        "freeze" => true,
        "unfreeze" => false,
        other => return Err(invalid(format!("'{other}' is not something an admin does to a budget."))),
    };
    let mut tx = app.db.begin().await?;
    let row = sqlx::query("UPDATE budgets SET frozen=$2 WHERE id=$1 RETURNING balance_id,holder").bind(&id).bind(freeze).fetch_optional(&mut *tx).await?
        .ok_or_else(|| Error::new(404, "budget_not_found", "That budget does not exist."))?;
    let holder: String = row.get("holder");
    let label = auth::label(&mut *tx, &holder).await;
    ledger::record(&mut tx, Entry { kind: if freeze { "budget_frozen" } else { "budget_unfrozen" }, actor: &a.uuid, label: &a.id, balance: Some(row.get("balance_id")),
        subject: Some(&holder), reference: Some(&id), summary: format!("{label}'s budget was {}", if freeze { "frozen" } else { "unfrozen" }), reason: Some(why), admin: true, ..Default::default() }).await?;
    tx.commit().await?;
    Ok(Json(json!({"budget_id":id,"frozen":freeze})))
}

/// Unused balance goes back only to the payment method it was added with, and only through an admin.
/// They get back what they paid for it, in the currency they paid in.
async fn refund_unused(State(app): State<App>, h: HeaderMap, Path(id): Path<String>, Json(body): Json<Value>) -> Result<Json<Value>> {
    let a = admin(&app, &h).await?;
    let why = reason(&body)?.to_owned();
    let unused: i64 = sqlx::query_scalar("SELECT cents FROM balances WHERE id=$1").bind(&id).fetch_optional(&app.db).await?.ok_or_else(|| Error::new(404, "balance_not_found", "That balance does not exist."))?;
    let mut left = if body["cents"].is_null() { unused } else { crate::cents(&body, "cents")? };
    if left > unused {
        return Err(invalid(format!("Only {} of this balance is unused, so {} can't be sent back.", dollars(unused), dollars(left))));
    }
    let mut sent = Vec::new();
    while left > 0 {
        match send_back(&app, &a, &id, &why, left).await {
            Ok(Some((part, said))) => {
                sent.push(said);
                left -= part;
            }
            Ok(None) => break,
            Err(e) => {
                // Money has left already. After a 5xx the same key would send it once more, so this answer is one that is kept.
                let e = if e.status < 500 || sent.is_empty() { e } else {
                    Error::new(409, "refund_incomplete", format!("{} What is in 'sent' was sent back before that, the other {} was not.", e.message, dollars(left)))
                        .hint("Send back what is missing as a new change, with a new Idempotency-Key.")
                };
                let mut data = json!({"sent":sent,"not_sent_cents":left});
                if let (Some(data), Some(more)) = (data.as_object_mut(), e.data.as_object()) {
                    data.extend(more.clone());
                }
                return Err(e.data(data));
            }
        }
    }
    if sent.is_empty() {
        return Err(Error::new(409, "nothing_to_send_back", "This balance has no unused money that was added through a payment method."));
    }
    Ok(Json(json!({"sent":sent,"not_sent_cents":left})))
}

/// Sends back one part, of the newest payment that has something left: how many cents, and what the answer says about it.
/// `None` when nothing is left that can go back.
async fn send_back(app: &App, a: &Actor, id: &str, why: &str, left: i64) -> Result<Option<(i64, Value)>> {
    // The newest money first: what is left unspent is most likely what was added last.
    let mut tx = app.db.begin().await?;
    let balance = ledger::balance_by_id(&mut tx, id).await?;
    let t = sqlx::query("SELECT id,cents,refunded_cents,paid_minor,currency,rzp_payment_id FROM topups WHERE balance_id=$1 AND status='paid' AND mode='live' AND refunded_cents<cents \
        AND rzp_payment_id IS NOT NULL ORDER BY paid_at DESC LIMIT 1 FOR UPDATE").bind(id).fetch_optional(&mut *tx).await?;
    let Some(t) = t else { return Ok(None) };
    let part = left.min(t.get::<i64, _>("cents") - t.get::<i64, _>("refunded_cents")).min(balance.cents);
    if part <= 0 {
        return Ok(None);
    }
    let (topup, currency, payment): (String, String, String) = (t.get("id"), t.get("currency"), t.get("rzp_payment_id"));
    let minor = (t.get::<i64, _>("paid_minor") as i128 * part as i128 / t.get::<i64, _>("cents") as i128) as i64;
    let said = money::format_minor(minor, &currency);
    sqlx::query("UPDATE balances SET cents=cents-$2 WHERE id=$1").bind(id).bind(part).execute(&mut *tx).await?;
    sqlx::query("UPDATE topups SET refunded_cents=refunded_cents+$2 WHERE id=$1").bind(&topup).bind(part).execute(&mut *tx).await?;
    ledger::record(&mut tx, Entry { kind: "balance_refunded", actor: &a.uuid, label: &a.id, balance: Some(id), cents: -part, reference: Some(&topup),
        summary: format!("{} of unused balance was sent back to the payment method it was added with ({said})", dollars(part)), reason: Some(why), admin: true, ..Default::default() }).await?;
    tx.commit().await?;
    // The balance is taken first. If Razorpay then refuses, a new entry puts it back: nothing is ever edited.
    let reference = new_id("rbk");
    let sent = json!({"topup_id":topup,"cents":part,"sent_back":said});
    let Err(e) = app.rzp_refund(&payment, minor, json!({"topup_id":topup,"reason":why,"reference":reference})).await else { return Ok(Some((part, sent))) };
    // Without a clear answer the money may have gone, and putting it back too would pay them twice: Razorpay's own list decides.
    if e.code != "gateway_refused" {
        match app.rzp_refund_made(&payment, &reference).await {
            Ok(true) => return Ok(Some((part, sent))),
            Ok(false) => {}
            // shortcut: if it turns out not to have gone, the balance is put right by hand. The daily check names it.
            Err(_) => return Err(Error::new(409, "refund_unclear", format!("Razorpay stopped answering, so it is not known whether {said} was sent back. It stays taken from the balance."))
                .hint(format!("Look at {payment} in Razorpay before trying again. The daily check compares the two.")).data(json!({"payment_id":payment}))),
        }
    }
    let mut back = put_back(app, id, &topup, part, &said, &e.message, &reference).await;
    for wait in [1, 2, 4] {
        if back.is_ok() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
        back = put_back(app, id, &topup, part, &said, &e.message, &reference).await;
    }
    if let Err(lost) = back {
        tracing::error!(balance = id, topup, cents = part, code = lost.code, "Razorpay sent nothing back, and this part could not be returned to the balance; return it by hand");
        return Err(Error::new(409, "refund_not_returned", format!("{} {said} was not sent back, and {} is still missing from the balance.", e.message, dollars(part)))
            .hint("Return it to the balance by hand before trying again.").data(json!({"missing_cents":part,"topup_id":topup})));
    }
    Err(Error::new(502, "gateway_refused", format!("{} Nothing of this part was sent.", e.message)))
}
/// Returns to the balance what Razorpay refused to send back. Safe to try again when it is not known whether it worked:
/// `reference` is written down with it, and the second time nothing changes.
async fn put_back(app: &App, id: &str, topup: &str, part: i64, said: &str, refused: &str, reference: &str) -> Result<()> {
    let mut tx = app.db.begin().await?;
    ledger::balance_by_id(&mut tx, id).await?;
    let first = sqlx::query("INSERT INTO leases(name,holder,until) VALUES($1,'',extract(epoch FROM clock_timestamp())::bigint) ON CONFLICT(name) DO NOTHING")
        .bind(format!("returned:{reference}")).execute(&mut *tx).await?;
    if first.rows_affected() == 0 {
        return Ok(());
    }
    sqlx::query("UPDATE balances SET cents=cents+$2 WHERE id=$1").bind(id).bind(part).execute(&mut *tx).await?;
    sqlx::query("UPDATE topups SET refunded_cents=refunded_cents-$2 WHERE id=$1").bind(topup).bind(part).execute(&mut *tx).await?;
    ledger::record(&mut tx, Entry { kind: "balance_refund_reversed", actor: "system", label: "system", balance: Some(id), cents: part, reference: Some(topup),
        summary: format!("Razorpay refused to send back {said}, so {} returned to the balance", dollars(part)), reason: Some(refused), admin: true, ..Default::default() }).await?;
    tx.commit().await?;
    Ok(())
}

/// Payouts are paid by hand: approve, then mark paid with the bank reference, or decline with the reason.
async fn payout_action(State(app): State<App>, h: HeaderMap, Path((id, action)): Path<(String, String)>, Json(body): Json<Value>) -> Result<Json<Value>> {
    let a = admin(&app, &h).await?;
    // Asked before anything changes: once the payout is marked, its authors have to be told.
    let authors: Vec<String> = match sqlx::query_scalar::<_, String>("SELECT app_id FROM payouts WHERE id=$1").bind(&id).fetch_optional(&app.db).await? {
        Some(app_id) if action != "approve" => auth::authors(&app, &app_id).await?.iter().filter_map(|x| x["uuid"].as_str().map(str::to_owned)).collect(),
        _ => vec![],
    };
    let mut tx = app.db.begin().await?;
    let p = sqlx::query("SELECT app_id,cents,status,paid_minor,currency FROM payouts WHERE id=$1 FOR UPDATE").bind(&id).fetch_optional(&mut *tx).await?
        .ok_or_else(|| Error::new(404, "payout_not_found", "That payout does not exist."))?;
    let (app_id, amount, status): (String, i64, String) = (p.get("app_id"), p.get("cents"), p.get("status"));
    let wrong = |need: &str| Error::new(409, "wrong_status", format!("This payout is '{status}', and this needs it to be {need}."));
    let (new_status, said, why) = match action.as_str() {
        "approve" if status == "requested" => ("approved", "approved".to_owned(), body["reason"].as_str().unwrap_or("Approved").to_owned()),
        "approve" => return Err(wrong("requested")),
        "pay" if matches!(status.as_str(), "requested" | "approved") => {
            let reference = string(&body, "bank_reference").map_err(|_| invalid("bank_reference is required to mark a payout paid."))?;
            sqlx::query("UPDATE payouts SET bank_reference=$2 WHERE id=$1").bind(&id).bind(reference).execute(&mut *tx).await?;
            ("paid", format!("paid, bank reference {reference}"), format!("Paid by hand, bank reference {reference}"))
        }
        "pay" => return Err(wrong("requested or approved")),
        "decline" if matches!(status.as_str(), "requested" | "approved") => {
            let why = reason(&body)?.to_owned();
            // A declined payout returns to available earnings, with the reason.
            sqlx::query("INSERT INTO earnings(app_id,mode,kind,cents,payout_id,available_at,created_at) VALUES($1,'live','payout_returned',$2,$3,$4,$4)")
                .bind(&app_id).bind(amount).bind(&id).bind(now()).execute(&mut *tx).await?;
            ("declined", format!("declined: {why}"), why)
        }
        "decline" => return Err(wrong("requested or approved")),
        other => return Err(invalid(format!("'{other}' is not something an admin does to a payout."))),
    };
    sqlx::query("UPDATE payouts SET status=$2,decided_by=$3,decided_at=$4,reason=CASE WHEN $2='declined' THEN $5 ELSE reason END WHERE id=$1")
        .bind(&id).bind(new_status).bind(&a.uuid).bind(now()).bind(&why).execute(&mut *tx).await?;
    let summary = format!("The payout of {} for '{app_id}' was {said}", dollars(amount));
    ledger::record(&mut tx, Entry { kind: "payout_decided", actor: &a.uuid, label: &a.id, app: Some(&app_id), reference: Some(&id), summary: summary.clone(), reason: Some(&why), admin: true, ..Default::default() }).await?;
    if new_status != "approved" {
        tell(&mut tx, &authors, "live", "payoutChanged", &format!("{id}:{new_status}"), &summary, json!({"payout_id":id,"status":new_status,"cents":amount})).await?;
    }
    tx.commit().await?;
    Ok(Json(json!({"payout_id":id,"status":new_status})))
}

async fn reconcile_now(State(app): State<App>, h: HeaderMap, Json(body): Json<Value>) -> Result<Json<Value>> {
    admin(&app, &h).await?;
    let day = body["day"].as_str().map(str::to_owned).unwrap_or_else(|| money::day_of(now()));
    Ok(Json(worker::reconcile(&app, &day).await?))
}
