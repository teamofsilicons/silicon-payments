//! What happens on its own: renewals and their reminders, monthly budgets, auto top-ups, requests that close,
//! webhooks, notifications, and the daily check that our records match Razorpay's.
//!
//! Every copy of the server runs this. One lock lets one copy do a pass at a time, but that only saves work: a copy
//! that loses its database connection loses the lock and goes on. So each step here is safe when two copies do it at
//! once, and every step that takes money or sends something claims it in the database first.
use super::*;
use crate::ledger::{self, Buyer, Entry, Sale, Source};
use crate::notify::{owners, tell, webhook};
use crate::razorpay::Recurring;
use silicon_accounts_client::types::IssueAppVerification;

pub async fn run(app: App) {
    if app.config.delivery == "live" {
        // The same names and texts from every copy, so it does not matter how often it is done.
        tokio::select! { _ = register_ting_types(&app) => {}, _ = app.life.stopped() => {} }
    }
    while !app.life.stopping() {
        let running = app.life.running();
        if let Err(e) = alone(&app).await {
            tracing::warn!(code=%e.code, message=%e.message, "Worker pass failed; it runs again shortly");
        }
        drop(running);
        tokio::select! { _ = tokio::time::sleep(std::time::Duration::from_secs(30)) => {}, _ = app.life.stopped() => {} }
    }
}
/// "payments" on a phone's keys: the lock of a pass.
const PASS: i64 = 72_963_687;
/// A pass, unless another copy is in the middle of one.
async fn alone(app: &App) -> Result<()> {
    // The lock ends with this transaction, however that ends.
    let mut lock = app.db.begin().await?;
    if sqlx::query_scalar::<_, bool>("SELECT pg_try_advisory_xact_lock($1)").bind(PASS).fetch_one(&mut *lock).await? {
        tick(app).await?;
    }
    Ok(())
}

/// One pass over everything that is due. Each step is safe to run again, and to run in two copies at once. When this copy
/// is stopping, what was begun is finished and nothing new begins.
pub async fn tick(app: &App) -> Result<Value> {
    let mut done = serde_json::Map::new();
    let mut count = |name: &str, n: u64| {
        done.insert(name.into(), json!(n));
    };
    count("checkouts_expired", sqlx::query("UPDATE checkouts SET status='expired' WHERE status='open' AND expires_at<$1").bind(now()).execute(&app.db).await?.rows_affected());
    count("sign_ins_forgotten", sqlx::query("DELETE FROM oauth_flows WHERE created_at<$1").bind(now() - DAY).execute(&app.db).await?.rows_affected());
    sqlx::query("DELETE FROM leases WHERE until<extract(epoch FROM clock_timestamp())::bigint-$1").bind(DAY).execute(&app.db).await?;
    count("requests_closed", close_requests(app).await?);
    count("budgets_filled", fill_budgets(app).await?);
    count("renewal_reminders", remind_renewals(app).await?);
    count("renewals", renew_due(app).await?);
    count("auto_topups", auto_topups(app).await?);
    count("topups_recovered", recover_topups(app).await?);
    count("approvals_ended", revoke_approvals(app).await?);
    count("webhooks_sent", deliver_webhooks(app).await?);
    count("notifications_sent", deliver_outbox(app).await?);
    // Every day, check that our records match Razorpay's.
    let yesterday = money::day_of(now() - DAY);
    if !app.config.rzp_key_id.is_empty() && !checked(app, &yesterday).await? && !app.life.stopping()
        && let Some(lease) = app.lease(&format!("reconcile:{yesterday}"), 3_600).await?
    {
        // Looked at again with the lease in hand: another copy may have finished it just before.
        let result = if checked(app, &yesterday).await? {
            Ok(false)
        } else {
            // It only reads, and adds what `settle` can add any number of times, so a copy that stops can leave it to another.
            tokio::select! { done = reconcile(app, &yesterday) => done.map(|_| true), _ = app.life.stopped() => Ok(false) }
        };
        app.give_back(lease).await;
        if result? {
            count("reconciled", 1);
        }
    }
    Ok(Value::Object(done))
}
/// Whether a row `r` of `reconciliations` is about its whole day: that check began after the day was over. An admin can also
/// check a day that still goes on, which says nothing about what is paid later that day. Rows from before `whole_day` was
/// written down count when they were made on a later day.
pub const WHOLE_DAY: &str = "COALESCE((r.report->>'whole_day')::boolean,to_char(to_timestamp(r.created_at) AT TIME ZONE 'UTC','YYYY-MM-DD')>r.day)";
/// Rows `r` of `reconciliations` for the admin pages, without the ids of the payments each of them counted.
pub fn checks_shown(rest: &str) -> String {
    format!("SELECT to_jsonb(r) #- '{{report,counted}}' || jsonb_build_object('whole_day',{WHOLE_DAY}) FROM reconciliations r {rest}")
}
async fn checked(app: &App, day: &str) -> Result<bool> {
    let whole = format!("SELECT EXISTS(SELECT 1 FROM reconciliations r WHERE r.day=$1 AND {WHOLE_DAY})");
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(whole)).bind(day).fetch_one(&app.db).await?)
}

/// A request that isn't answered in 2 weeks closes.
async fn close_requests(app: &App) -> Result<u64> {
    let mut tx = app.db.begin().await?;
    let closed: Vec<(String, String, String)> =
        sqlx::query_as("UPDATE requests r SET status='closed',answered_at=$1 FROM balances b WHERE b.id=r.balance_id AND r.status='open' AND r.expires_at<$1 RETURNING r.id,r.silicon,b.mode").bind(now()).fetch_all(&mut *tx).await?;
    for (id, silicon, mode) in &closed {
        tell(&mut tx, std::slice::from_ref(silicon), mode, "requestAnswered", &format!("{id}:closed"), "Your request was not answered in 2 weeks, so it closed.", json!({"request_id":id,"answer":"closed"})).await?;
    }
    tx.commit().await?;
    Ok(closed.len() as u64)
}
async fn fill_budgets(app: &App) -> Result<u64> {
    let due: Vec<(String, String)> = sqlx::query_as("SELECT balance_id,holder FROM budgets WHERE cadence='monthly' AND status<>'removed' AND period<>$1 LIMIT 500")
        .bind(money::month_of(now())).fetch_all(&app.db).await?;
    // With the balance locked, `budget` looks at the month again, so a second copy finds it already filled.
    for (balance_id, holder) in &due {
        if app.life.stopping() {
            break;
        }
        let mut tx = app.db.begin().await?;
        let mut balance = ledger::balance_by_id(&mut tx, balance_id).await?;
        ledger::budget(&mut tx, &mut balance, holder).await?;
        tx.commit().await?;
    }
    Ok(due.len() as u64)
}

/// A day before every renewal the subscriber is told, and for a Silicon its custodian too: how much will be
/// taken and from where, or how much they are short.
async fn remind_renewals(app: &App) -> Result<u64> {
    let due: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM subscriptions WHERE status='active' AND app_id NOT LIKE 'demo:%' AND NOT cancel_at_period_end AND period_end>$1 AND period_end<=$2 AND reminded_for IS DISTINCT FROM period_end LIMIT 500")
        .bind(now()).bind(now() + DAY).fetch_all(&app.db).await?;
    for id in &due {
        if app.life.stopping() {
            break;
        }
        let mut tx = app.db.begin().await?;
        // Asked again with the row locked: another copy may have told them, or the subscription changed.
        let Some(s) = sqlx::query("SELECT name,cents,subscriber,via_budget,balance_id,period_end,app_id,rzp_token_id FROM subscriptions \
            WHERE id=$1 AND status='active' AND NOT cancel_at_period_end AND period_end>$2 AND period_end<=$3 AND reminded_for IS DISTINCT FROM period_end FOR UPDATE")
            .bind(id).bind(now()).bind(now() + DAY).fetch_optional(&mut *tx).await? else { continue };
        let (name, cents, subscriber): (String, i64, String) = (s.get("name"), s.get("cents"), s.get("subscriber"));
        let mut balance = ledger::balance_by_id(&mut tx, s.get("balance_id")).await?;
        let who = auth::label(&mut *tx, &subscriber).await;
        let (have, from) = if s.get::<bool, _>("via_budget") {
            let b = ledger::budget(&mut tx, &mut balance, &subscriber).await?;
            let left = b.as_ref().map_or(0, |b| if b.status == "active" && !b.frozen { b.left() } else { 0 });
            (if b.as_ref().is_some_and(|b| b.set_aside()) { left } else { left.min(balance.cents) }, format!("{who}'s budget"))
        } else {
            (balance.cents, "the Silicon Balance".to_owned())
        };
        let summary = if have >= cents {
            format!("Tomorrow {} will be taken for {name} from {from}.", dollars(cents))
        } else if s.get::<Option<String>, _>("rzp_token_id").is_some() {
            format!("{name} renews tomorrow for {}. {from} is short by {}. That is taken from the card or UPI approved for it if the approval covers it, and otherwise the renewal fails unless it is added.", dollars(cents), dollars(cents - have))
        } else {
            format!("{name} renews tomorrow for {}, and {from} is short by {}. The renewal will fail unless that is added.", dollars(cents), dollars(cents - have))
        };
        let mut to = owners(&mut tx, &balance.owner_kind, &balance.owner_id).await?;
        to.push(subscriber);
        tell(&mut tx, &to, &balance.mode, "renewalTomorrow", &format!("{id}:{}", s.get::<i64, _>("period_end")), &summary,
            json!({"subscription_id":id,"app_id":s.get::<String,_>("app_id"),"cents":cents,"covered":have >= cents,"short_cents":(cents-have).max(0)})).await?;
        sqlx::query("UPDATE subscriptions SET reminded_for=period_end WHERE id=$1").bind(id).execute(&mut *tx).await?;
        tx.commit().await?;
    }
    Ok(due.len() as u64)
}

async fn renew_due(app: &App) -> Result<u64> {
    // A demo shop's subscription renews when its owner asks, and otherwise ends quietly after the time paid for.
    sqlx::query("UPDATE subscriptions SET status='cancelled',cancelled_at=$1,cancel_reason='A demo subscription ends by itself' WHERE app_id LIKE 'demo:%' AND status='active' AND period_end<=$1")
        .bind(now()).execute(&app.db).await?;
    // Live before test, so a pile of failed demo renewals never holds up a real one.
    let due: Vec<String> = sqlx::query_scalar("SELECT id FROM subscriptions WHERE status IN ('active','past_due') AND period_end<=$1 ORDER BY mode,period_end LIMIT 200")
        .bind(now()).fetch_all(&app.db).await?;
    for id in &due {
        if app.life.stopping() {
            break;
        }
        let mut tx = app.db.begin().await?;
        let outcome = renew(&mut tx, id).await?;
        tx.commit().await?;
        if outcome["status"] == "charge" {
            // The balance is short and the subscriber approved their card or UPI for this subscription:
            // only the missing amount is taken, and never more than the subscription's price.
            if let Err(e) = charge_approval(app, id, outcome["short_cents"].as_i64().unwrap_or(0)).await {
                let mut tx = app.db.begin().await?;
                // Another copy, or Razorpay's own message to one, may have renewed it since.
                let due: Option<bool> = sqlx::query_scalar("SELECT status<>'cancelled' AND period_end<=$2 FROM subscriptions WHERE id=$1 FOR UPDATE").bind(id).bind(now()).fetch_optional(&mut *tx).await?;
                if due == Some(true) {
                    past_due(&mut tx, id, &format!("The card or UPI approved for it could not be charged: {}", e.message)).await?;
                }
                tx.commit().await?;
            }
        }
    }
    Ok(due.len() as u64)
}
/// Renews one subscription if it is due. A renewal is always paid from the balance first; a Silicon's only ever from its budget.
pub async fn renew(tx: &mut Tx<'_>, id: &str) -> Result<Value> {
    let Some(s) = sqlx::query("SELECT app_id,mode,product_id,name,cents,period,subscriber,subscriber_kind,via_budget,balance_id,status,cancel_at_period_end,period_end,past_due_since,rzp_token_id,metadata,test_fails \
        FROM subscriptions WHERE id=$1 FOR UPDATE").bind(id).fetch_optional(&mut **tx).await? else {
        return Ok(json!({"status":"gone"}));
    };
    let (status, period_end): (String, i64) = (s.get("status"), s.get("period_end"));
    if status == "cancelled" || period_end > now() {
        return Ok(json!({"status":"not_due"}));
    }
    let subscriber: String = s.get("subscriber");
    let who = auth::label(&mut **tx, &subscriber).await;
    if s.get::<bool, _>("cancel_at_period_end") {
        // Cancelled earlier: it stayed active until the end of the period already paid for, which is now.
        sqlx::query("UPDATE subscriptions SET status='cancelled',cancelled_at=$2 WHERE id=$1").bind(id).bind(now()).execute(&mut **tx).await?;
        let subscription = ledger::subscription_for_seller(tx, id).await?;
        webhook(tx, s.get("app_id"), s.get("mode"), "subscription.cancelled", subscription).await?;
        return Ok(json!({"status":"ended"}));
    }
    if s.get::<bool, _>("test_fails") {
        return past_due(tx, id, "Test mode was asked to make this renewal fail.").await;
    }
    let mut balance = ledger::balance_by_id(tx, s.get("balance_id")).await?;
    let via_budget: bool = s.get("via_budget");
    let budget = if via_budget { ledger::budget(tx, &mut balance, &subscriber).await? } else { None };
    let mut src = Source { balance, budget, needs_budget: via_budget };
    let (name, cents, period): (String, i64, String) = (s.get("name"), s.get("cents"), s.get("period"));
    let kind: String = s.get("subscriber_kind");
    let mut inner = tx.begin().await?;
    let paid = ledger::pay(&mut inner, &Buyer { uuid: &subscriber, kind: &kind, label: &who }, &subscriber, &mut src, false, Sale {
        app_id: s.get("app_id"), mode: s.get("mode"), cents, description: &name, kind: "renewal", checkout_id: None,
        product_id: s.get::<Option<String>, _>("product_id").as_deref(), subscription_id: Some(id), topup_id: None, metadata: s.get("metadata"),
    })
    .await;
    match paid {
        Ok(payment) => {
            sqlx::query("UPDATE subscriptions SET status='active',past_due_since=NULL,period_start=period_end,period_end=$2 WHERE id=$1")
                .bind(id).bind(money::period_end(period_end, &period)).execute(&mut *inner).await?;
            inner.commit().await?;
            let mut to = owners(tx, &src.balance.owner_kind, &src.balance.owner_id).await?;
            to.push(subscriber.clone());
            tell(tx, &to, &src.balance.mode, "subscriptionRenewed", &format!("{id}:{period_end}"), &format!("{who}'s subscription to {name} renewed for {}.", dollars(cents)),
                json!({"subscription_id":id,"payment_id":payment["id"],"cents":cents})).await?;
            Ok(json!({"status":"renewed","payment_id":payment["id"]}))
        }
        Err(e) => {
            inner.rollback().await?;
            if e.code == "not_enough_balance" && !via_budget && status == "active" && s.get::<Option<String>, _>("rzp_token_id").is_some() {
                return Ok(json!({"status":"charge","short_cents":e.data["short_cents"]}));
            }
            past_due(tx, id, &e.message).await
        }
    }
}
/// Test mode only: renews a subscription now instead of on its day, or pretends that its renewal could not be paid.
pub async fn renew_early(tx: &mut Tx<'_>, id: &str, fail: bool) -> Result<Value> {
    let moved = sqlx::query("UPDATE subscriptions SET period_end=LEAST(period_end,$2),test_fails=$3 WHERE id=$1 AND mode='test' AND status<>'cancelled'")
        .bind(id).bind(now()).bind(fail).execute(&mut **tx).await?;
    if moved.rows_affected() == 0 {
        return Err(Error::new(409, "not_renewable", "Only a test mode subscription that is still running can be renewed early.")
            .hint("A live subscription renews by itself on its day."));
    }
    renew(tx, id).await
}
/// A renewal that can't be paid makes the subscription past due. Still unpaid after 3 days, it is cancelled.
async fn past_due(tx: &mut Tx<'_>, id: &str, why: &str) -> Result<Value> {
    let s = sqlx::query("SELECT app_id,mode,name,subscriber,balance_id,status,past_due_since FROM subscriptions WHERE id=$1 FOR UPDATE").bind(id).fetch_one(&mut **tx).await?;
    let since: Option<i64> = s.get("past_due_since");
    if s.get::<String, _>("status") == "past_due" {
        if since.is_some_and(|at| now() - at >= 3 * DAY) {
            ledger::cancel_subscription(tx, id, true, "system", "system", "Still unpaid 3 days after it was due").await?;
            return Ok(json!({"status":"cancelled"}));
        }
        return Ok(json!({"status":"past_due"}));
    }
    sqlx::query("UPDATE subscriptions SET status='past_due',past_due_since=$2 WHERE id=$1").bind(id).bind(now()).execute(&mut **tx).await?;
    let (name, subscriber): (String, String) = (s.get("name"), s.get("subscriber"));
    let who = auth::label(&mut **tx, &subscriber).await;
    let balance = ledger::balance_by_id(tx, s.get("balance_id")).await?;
    let summary = format!("{who}'s subscription to {name} could not be renewed and is past due. {why} It is cancelled if it is still unpaid in 3 days.");
    ledger::record(tx, Entry { kind: "subscription_past_due", actor: "system", label: "system", balance: Some(&balance.id), app: Some(s.get("app_id")),
        subject: Some(&subscriber), reference: Some(id), summary: summary.clone(), ..Default::default() }).await?;
    // The seller, the subscriber and, for a Silicon, its custodian are told.
    let mut to = owners(tx, &balance.owner_kind, &balance.owner_id).await?;
    to.push(subscriber);
    tell(tx, &to, &balance.mode, "subscriptionPastDue", &format!("{id}:{}", now()), &summary, json!({"subscription_id":id,"reason":why})).await?;
    let subscription = ledger::subscription_for_seller(tx, id).await?;
    webhook(tx, s.get("app_id"), s.get("mode"), "subscription.past_due", subscription).await?;
    Ok(json!({"status":"past_due"}))
}
/// What became of the charge of this renewal, if it was asked: `Ok` while it is waited for. Banks warn the customer
/// first, so Razorpay takes the money 25 to 36 hours after it is asked, and allows one debit per cycle: a charge that
/// was asked is waited for, up to 3 days, and never asked again.
async fn asked(db: impl sqlx::PgExecutor<'_>, sub: &str, period_end: i64) -> Result<Option<Result<()>>> {
    let asked: Option<(String, i64, Option<String>)> = sqlx::query_as("SELECT status,created_at,failure FROM topups WHERE subscription_id=$1 AND purpose='renewal' AND created_at>=$2 ORDER BY created_at DESC LIMIT 1")
        .bind(sub).bind(period_end).fetch_optional(db).await?;
    Ok(asked.map(|(status, at, failure)| match status.as_str() {
        "created" if now() - at < 3 * DAY => Ok(()),
        "created" => Err(Error::new(402, "charge_not_confirmed", "Razorpay did not confirm the charge within 3 days.")),
        "failed" => Err(Error::new(402, "charge_failed", failure.unwrap_or_else(|| "The payment failed.".into()))),
        _ => Err(Error::new(402, "already_charged", "It was already charged once for this renewal, and the balance is still short.")),
    }))
}
async fn charge_approval(app: &App, sub: &str, short: i64) -> Result<()> {
    let s = sqlx::query("SELECT s.name,s.subscriber,s.balance_id,s.rzp_customer_id,s.rzp_token_id,s.mandate_currency,s.mandate_max_minor,s.period_end,b.country,i.email FROM subscriptions s \
        JOIN balances b ON b.id=s.balance_id LEFT JOIN identities i ON i.uuid=s.subscriber WHERE s.id=$1").bind(sub).fetch_one(&app.db).await?;
    let period_end: i64 = s.get("period_end");
    if let Some(answer) = asked(&app.db, sub, period_end).await? {
        return answer;
    }
    let currency: String = s.get::<Option<String>, _>("mandate_currency").unwrap_or_else(|| "INR".into());
    let country: String = s.get::<Option<String>, _>("country").unwrap_or_else(|| "IN".into());
    let cents = short.max(money::MIN_CHARGE_CENTS);
    let rate = app.fx(&currency).await?;
    let (minor, tax) = money::charge(cents, rate, &currency, &country);
    if minor > s.get::<Option<i64>, _>("mandate_max_minor").unwrap_or(0) {
        return Err(Error::new(402, "over_approval", "The missing amount is more than the approval for this subscription allows."));
    }
    if currency == "INR" && minor > money::INDIA_MANDATE_LIMIT_PAISE {
        return Err(Error::new(402, "needs_bank_approval", "By Indian bank rules a renewal above 15,000 rupees has to be approved by the Carbon each time."));
    }
    // One charge per renewal, whatever happens. Looking whether it was asked and writing down that it is are one step
    // with the subscription locked, done before Razorpay hears anything. `charge_key` is unique on top of that. So a row
    // that was saved is never charged a second time, also when the copy that saved it dies right here.
    let (id, charge_key) = (new_id("top"), format!("renewal:{sub}:{period_end}"));
    let mut tx = app.db.begin().await?;
    let still = sqlx::query("SELECT 1 FROM subscriptions WHERE id=$1 AND status='active' AND period_end=$2 AND rzp_token_id IS NOT DISTINCT FROM $3 FOR UPDATE")
        .bind(sub).bind(period_end).bind(s.get::<Option<String>, _>("rzp_token_id")).fetch_optional(&mut *tx).await?;
    if still.is_none() {
        // Renewed, cancelled or changed since we looked: nothing is charged, and the next pass sees what is true then.
        return Ok(());
    }
    if let Some(answer) = asked(&mut *tx, sub, period_end).await? {
        return answer;
    }
    let mine = sqlx::query("INSERT INTO topups(id,balance_id,mode,actor,cents,currency,paid_minor,tax_minor,fx_rate,country,purpose,subscription_id,status,created_at,charge_key) VALUES($1,$2,'live',$3,$4,$5,$6,$7,$8,$9,'renewal',$10,'created',$11,$12) \
        ON CONFLICT(charge_key) DO NOTHING")
        .bind(&id).bind(s.get::<String, _>("balance_id")).bind(s.get::<String, _>("subscriber")).bind(cents).bind(&currency).bind(minor).bind(tax).bind(rate).bind(&country).bind(sub).bind(now()).bind(&charge_key)
        .execute(&mut *tx).await?;
    if mine.rows_affected() == 0 {
        return Ok(());
    }
    tx.commit().await?;
    let Some(order) = app.rzp_order_once(minor, &currency, &charge_key, json!({"topup_id":id,"purpose":"renewal","subscription_id":sub})).await? else {
        // Already asked: waited for like any charge without a clear answer.
        return Ok(());
    };
    let order_id = string(&order, "id")?;
    sqlx::query("UPDATE topups SET rzp_order_id=$2 WHERE id=$1").bind(&id).bind(order_id).execute(&app.db).await?;
    let charged = match app.rzp_recurring(Recurring {
        order: order_id, amount: minor, currency: &currency,
        customer: s.get::<Option<String>, _>("rzp_customer_id").as_deref().unwrap_or_default(),
        token: s.get::<Option<String>, _>("rzp_token_id").as_deref().unwrap_or_default(),
        email: s.get::<Option<String>, _>("email").as_deref().unwrap_or("billing@teamofsilicons.com"),
        description: &format!("Renewal of {}", s.get::<String, _>("name")),
    }).await {
        Ok(charged) => charged,
        // Without a clear refusal the card may have been charged: it is waited for like any other charge.
        Err(e) if e.code != "gateway_refused" => return Ok(()),
        Err(e) => return Err(e),
    };
    // Adding the money renews the subscription in the same step. Not confirmed yet is not a failure: see above.
    let Ok(settled) = api::settle(app, &id, charged["razorpay_payment_id"].as_str()).await else { return Ok(()) };
    if settled["paid"] != true && settled["waiting"].is_null() {
        return Err(Error::new(402, "charge_not_confirmed", settled["failure"].as_str().unwrap_or("Razorpay has not confirmed the charge yet.")));
    }
    Ok(())
}

/// Auto top-up adds a fixed amount every month, and tells them the amount a day ahead.
async fn auto_topups(app: &App) -> Result<u64> {
    let remind: Vec<(String, i64, i64)> = sqlx::query_as("SELECT a.balance_id,a.cents,a.next_at FROM auto_topups a JOIN balances b ON b.id=a.balance_id WHERE a.status='active' AND NOT b.frozen AND a.next_at>$1 AND a.next_at<=$2 AND a.reminded_for IS DISTINCT FROM a.next_at")
        .bind(now()).bind(now() + DAY).fetch_all(&app.db).await?;
    for (balance_id, cents, next_at) in &remind {
        if app.life.stopping() {
            break;
        }
        let mut tx = app.db.begin().await?;
        let balance = ledger::balance_by_id(&mut tx, balance_id).await?;
        let to = owners(&mut tx, &balance.owner_kind, &balance.owner_id).await?;
        tell(&mut tx, &to, "live", "autoTopupTomorrow", &format!("{balance_id}:{next_at}"), &format!("Tomorrow your auto top-up adds {} to your Silicon Balance.", dollars(*cents)), json!({"cents":cents})).await?;
        sqlx::query("UPDATE auto_topups SET reminded_for=$2 WHERE balance_id=$1 AND next_at=$2").bind(balance_id).bind(next_at).execute(&mut *tx).await?;
        tx.commit().await?;
    }
    let due = sqlx::query("SELECT a.balance_id,a.cents,a.currency,a.country,a.rzp_customer_id,a.rzp_token_id,a.max_minor,a.next_at,b.owner_id,b.frozen,i.email FROM auto_topups a \
        JOIN balances b ON b.id=a.balance_id LEFT JOIN identities i ON i.uuid=b.owner_id WHERE a.status='active' AND a.next_at<=$1 LIMIT 100").bind(now()).fetch_all(&app.db).await?;
    for a in &due {
        if app.life.stopping() {
            break;
        }
        let (balance_id, was_due): (String, i64) = (a.get("balance_id"), a.get("next_at"));
        // Move the date first, so a failed charge is not tried again every pass. If it was changed or stopped meanwhile, nothing is charged.
        // Of two copies one moves it: the other then finds another date and charges nothing.
        let still = sqlx::query("UPDATE auto_topups SET next_at=$2 WHERE balance_id=$1 AND status='active' AND next_at=$3 AND cents=$4")
            .bind(&balance_id).bind(money::period_end(a.get("next_at"), "month")).bind(a.get::<i64, _>("next_at")).bind(a.get::<i64, _>("cents")).execute(&app.db).await?;
        // No money is taken for a frozen balance: its owner could not spend it.
        if still.rows_affected() == 0 || a.get::<bool, _>("frozen") {
            continue;
        }
        let attempt = async {
            let (currency, country): (String, String) = (a.get("currency"), a.get("country"));
            let rate = app.fx(&currency).await?;
            let (minor, tax) = money::charge(a.get("cents"), rate, &currency, &country);
            if minor > a.get::<Option<i64>, _>("max_minor").unwrap_or(0) {
                return Err(Error::new(402, "over_approval", format!("This month's amount, {}, is more than the {} you approved. Approve the auto top-up again.",
                    money::format_minor(minor, &currency), money::format_minor(a.get::<Option<i64>, _>("max_minor").unwrap_or(0), &currency))));
            }
            if currency == "INR" && minor > money::INDIA_MANDATE_LIMIT_PAISE {
                return Err(Error::new(402, "needs_bank_approval", "By Indian bank rules a charge above 15,000 rupees has to be approved by you each time, so it can't be automatic."));
            }
            // As for a renewal: written down with a unique key before Razorpay hears anything.
            let (id, charge_key) = (new_id("top"), format!("auto:{balance_id}:{was_due}"));
            let mine = sqlx::query("INSERT INTO topups(id,balance_id,mode,actor,cents,currency,paid_minor,tax_minor,fx_rate,country,purpose,status,created_at,charge_key) VALUES($1,$2,'live',$3,$4,$5,$6,$7,$8,$9,'auto_topup','created',$10,$11) \
                ON CONFLICT(charge_key) DO NOTHING")
                .bind(&id).bind(&balance_id).bind(a.get::<String, _>("owner_id")).bind(a.get::<i64, _>("cents")).bind(&currency).bind(minor).bind(tax).bind(rate).bind(&country).bind(now()).bind(&charge_key)
                .execute(&app.db).await?;
            if mine.rows_affected() == 0 {
                return Ok(());
            }
            let Some(order) = app.rzp_order_once(minor, &currency, &charge_key, json!({"topup_id":id,"purpose":"auto_topup"})).await? else { return Ok(()) };
            let order_id = string(&order, "id")?;
            sqlx::query("UPDATE topups SET rzp_order_id=$2 WHERE id=$1").bind(&id).bind(order_id).execute(&app.db).await?;
            let charged = match app.rzp_recurring(Recurring {
                order: order_id, amount: minor, currency: &currency,
                customer: a.get::<Option<String>, _>("rzp_customer_id").as_deref().unwrap_or_default(),
                token: a.get::<Option<String>, _>("rzp_token_id").as_deref().unwrap_or_default(),
                email: a.get::<Option<String>, _>("email").as_deref().unwrap_or("billing@teamofsilicons.com"),
                description: "Monthly auto top-up",
            }).await {
                Ok(charged) => charged,
                // Without a clear refusal the card may have been charged: the money is added when Razorpay confirms it.
                Err(e) if e.code != "gateway_refused" => return Ok(()),
                Err(e) => return Err(e),
            };
            let _ = api::settle(app, &id, charged["razorpay_payment_id"].as_str()).await;
            Ok(())
        };
        if let Err(e) = attempt.await {
            let mut tx = app.db.begin().await?;
            let balance = ledger::balance_by_id(&mut tx, &balance_id).await?;
            let to = owners(&mut tx, &balance.owner_kind, &balance.owner_id).await?;
            tell(&mut tx, &to, "live", "topupFailed", &format!("auto:{balance_id}:{}", now()), &format!("This month's auto top-up failed: {} Nothing was added.", e.message), json!({"reason":e.message})).await?;
            sqlx::query("UPDATE auto_topups SET last_error=$2 WHERE balance_id=$1").bind(&balance_id).bind(&e.message).execute(&mut *tx).await?;
            tx.commit().await?;
        }
    }
    Ok(due.len() as u64)
}
/// A payment that Razorpay confirmed but whose confirmation never reached us is found here.
async fn recover_topups(app: &App) -> Result<u64> {
    let real = chrono::Utc::now().timestamp();
    // A charge on an approval is taken 25 to 36 hours after it is asked, so those are looked for for 3 days.
    // In random order, so many that were never paid don't keep a paid one waiting.
    let waiting: Vec<String> = sqlx::query_scalar("SELECT id FROM topups WHERE status IN ('created','failed') AND mode='live' AND rzp_order_id IS NOT NULL AND created_at<$1 \
        AND (created_at>$2 OR (purpose IN ('renewal','auto_topup') AND created_at>$3)) ORDER BY random() LIMIT 20")
        .bind(real - 120).bind(real - DAY).bind(real - 3 * DAY).fetch_all(&app.db).await?;
    let mut recovered = 0;
    // `settle` adds the money of a top-up once, however many copies ask for it at once.
    for id in &waiting {
        if app.life.stopping() {
            break;
        }
        if api::settle(app, id, None).await.is_ok_and(|v| v["newly_added"] == true) {
            recovered += 1;
        }
    }
    Ok(recovered)
}

/// An approval ended here (a cancelled subscription, auto top-up turned off or approved again) is ended at Razorpay too.
/// Tried again every hour for 3 days, then given up: we never charge it either way, since we forgot the token.
async fn revoke_approvals(app: &App) -> Result<u64> {
    let (started, mut ended) = (now(), 0);
    for _ in 0..20 {
        if app.life.stopping() {
            break;
        }
        // Taken by moving its time ahead: another copy passes over it, and gets it back if this one dies.
        let mine: Option<(String, String, i64)> = sqlx::query_as("WITH mine AS (SELECT token_id FROM rzp_revocations WHERE next_at<=$1 ORDER BY next_at LIMIT 1 FOR UPDATE SKIP LOCKED) \
            UPDATE rzp_revocations r SET next_at=$2 FROM mine WHERE r.token_id=mine.token_id RETURNING r.token_id,r.customer_id,r.created_at")
            .bind(started).bind(now() + CLAIM).fetch_optional(&app.db).await?;
        let Some((token, customer, created_at)) = mine else { break };
        match app.rzp_delete_token(&customer, &token).await {
            Ok(_) => ended += 1,
            Err(e) if now() - created_at < 3 * DAY => {
                tracing::warn!(code=%e.code, message=%e.message, "An approval could not be ended at Razorpay; it is tried again in an hour");
                sqlx::query("UPDATE rzp_revocations SET next_at=$2 WHERE token_id=$1").bind(&token).bind(now() + 3_600).execute(&app.db).await?;
                continue;
            }
            Err(e) => tracing::error!(code=%e.code, message=%e.message, customer=%customer, "An approval of this Razorpay customer was never ended at Razorpay; end it by hand"),
        }
        sqlx::query("DELETE FROM rzp_revocations WHERE token_id=$1").bind(&token).execute(&app.db).await?;
    }
    Ok(ended)
}

/// What is sent is claimed first, by moving its `next_at` this many seconds ahead. Longer than one try can take, so
/// nobody else tries meanwhile. A copy that dies gives it back when they are over: then, and only then, something may be
/// sent twice (sellers see the same event id, Silicon Ting knows the key, an email has neither).
const CLAIM: i64 = 120;
/// Retries after 10s, 30s, 1m, 5m, 15m, 30m, then hourly until 72 hours: the Silicon Accounts schedule.
fn retry_delay(attempts: i32) -> i64 {
    [10, 30, 60, 300, 900, 1_800].get(attempts as usize - 1).copied().unwrap_or(3_600)
}
async fn deliver_webhooks(app: &App) -> Result<u64> {
    let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(10)).redirect(reqwest::redirect::Policy::none()).build()?;
    let (started, mut sent) = (now(), 0);
    for _ in 0..50 {
        if app.life.stopping() {
            break;
        }
        let mine = sqlx::query("WITH mine AS (SELECT d.id,w.url,w.secret FROM deliveries d JOIN webhooks w ON w.app_id=d.app_id AND w.mode=d.mode \
                WHERE d.status='pending' AND d.next_at<=$1 ORDER BY d.next_at,d.seq LIMIT 1 FOR UPDATE OF d SKIP LOCKED) \
            UPDATE deliveries d SET next_at=$2 FROM mine WHERE d.id=mine.id RETURNING d.id,d.event_id,d.type,d.body,d.attempts,d.created_at,mine.url,mine.secret")
            .bind(started).bind(now() + CLAIM).fetch_optional(&app.db).await?;
        let Some(d) = mine else { break };
        let (id, body): (String, String) = (d.get("id"), d.get("body"));
        // It waits, and is tried again when its claim is over. The others go out.
        let Ok(secret) = app.unseal(d.get("secret")) else { continue };
        let at = chrono::Utc::now().timestamp();
        let result = client.post(d.get::<String, _>("url"))
            .header("content-type", "application/json")
            .header("user-agent", "SiliconPayments-Webhooks/1")
            .header("x-payments-event-id", d.get::<String, _>("event_id"))
            .header("x-payments-event-type", d.get::<String, _>("type"))
            .header("x-payments-delivery-id", &id)
            .header("x-payments-timestamp", at.to_string())
            .header("x-payments-signature", razorpay::sign_webhook(secret.as_str().unwrap_or_default(), at, &body))
            .body(body).send().await;
        let attempts = d.get::<i32, _>("attempts") + 1;
        let (status, error) = match &result {
            Ok(r) => (Some(r.status().as_u16() as i32), None),
            Err(e) => (None, Some(e.to_string())),
        };
        if result.is_ok_and(|r| r.status().is_success()) {
            pod::write_down(|| sqlx::query("UPDATE deliveries SET status='delivered',attempts=$2,last_status=$3,last_error=NULL WHERE id=$1").bind(&id).bind(attempts).bind(status).execute(&app.db)).await?;
            sent += 1;
        } else {
            let next = now() + retry_delay(attempts);
            let failed = next > d.get::<i64, _>("created_at") + 72 * 3_600;
            sqlx::query("UPDATE deliveries SET status=$2,attempts=$3,next_at=$4,last_status=$5,last_error=$6 WHERE id=$1")
                .bind(&id).bind(if failed { "failed" } else { "pending" }).bind(attempts).bind(next).bind(status).bind(error).execute(&app.db).await?;
        }
    }
    Ok(sent)
}

async fn ting_proof(app: &App, scope: &str) -> Result<String> {
    let ask = IssueAppVerification { receiving_app: "ting".into(), scopes: vec![scope.into()], access_ttl_seconds: Some(300) };
    let proof = serde_json::to_value(app.app().issue_app_verification(&ask, None).await?).map_err(|_| internal())?;
    Ok(proof["proof_token"].as_str().or(proof["token"].as_str()).ok_or_else(internal)?.to_owned())
}
async fn register_ting_types(app: &App) {
    if app.config.endpoints.ting_backend.is_empty() {
        return;
    }
    let Ok(proof) = ting_proof(app, "types.manage").await else {
        tracing::warn!("Could not get a proof to register ting types; notifications will retry");
        return;
    };
    for (name, description) in notify::TYPES {
        let _ = app.http.post(format!("{}/v1/apps/{APP_ID}/types", app.config.endpoints.ting_backend)).bearer_auth(&proof)
            .json(&json!({"type":format!("{APP_ID}.{name}"),"description":description,"schema":{"type":"object"}})).send().await;
    }
}
/// With PAYMENTS_DELIVERY=local nothing leaves the machine: notifications are only recorded (see GET /v1/dev/outbox).
async fn deliver_outbox(app: &App) -> Result<u64> {
    if app.config.delivery != "live" {
        return Ok(sqlx::query("UPDATE outbox SET sent_at=$1 WHERE sent_at IS NULL").bind(now()).execute(&app.db).await?.rows_affected());
    }
    // Without a Postmark token emails wait, and must not take the places of tings.
    let (started, mut proof, mut sent) = (now(), None, 0);
    for _ in 0..100 {
        if app.life.stopping() {
            break;
        }
        let mine = sqlx::query("WITH mine AS (SELECT id FROM outbox WHERE sent_at IS NULL AND next_at<=$1 AND (channel<>'email' OR $2) ORDER BY (data->>'summary' LIKE 'Test mode:%'),id LIMIT 1 FOR UPDATE SKIP LOCKED) \
            UPDATE outbox o SET next_at=$3 FROM mine WHERE o.id=mine.id RETURNING o.id,o.channel,o.recipient,o.type,o.data,o.event_key,o.attempts")
            .bind(started).bind(!app.config.postmark_token.is_empty()).bind(now() + CLAIM).fetch_optional(&app.db).await?;
        let Some(row) = mine else { break };
        let (id, channel, recipient, kind, data): (i64, String, String, String, Value) = (row.get("id"), row.get("channel"), row.get("recipient"), row.get("type"), row.get("data"));
        let attempt: Result<bool> = async {
            // Without Silicon Ting there is nobody to tell that way.
            if channel == "ting" && app.config.endpoints.ting_backend.is_empty() {
                Ok(true)
            } else if channel == "ting" {
                if proof.is_none() {
                    proof = Some(ting_proof(app, "tings.send").await?);
                }
                let r = app.http.post(format!("{}/v1/tings", app.config.endpoints.ting_backend)).bearer_auth(proof.as_deref().unwrap_or_default())
                    .json(&json!({"type":kind,"for":recipient,"key":hash(row.get("event_key")),"data":data,"metadata":{}})).send().await?;
                let status = r.status();
                // Someone who never turned on tings for Silicon Payments simply doesn't get one.
                Ok(status.is_success() || matches!(status.as_u16(), 404 | 409) || (status.as_u16() == 403 && r.text().await?.contains("recipient_not_registered")))
            } else {
                let summary = data["summary"].as_str().unwrap_or("Silicon Payments");
                let text = format!("{summary}\n\n{}\n\n{}", data["message"].as_str().unwrap_or_default(), app.config.endpoints.pages);
                let r = app.http.post(&app.config.postmark_url).header("x-postmark-server-token", &app.config.postmark_token)
                    .json(&json!({"From":"Silicon Payments <payments@teamofsilicons.com>","To":recipient,"Subject":summary,"TextBody":text,"MessageStream":"outbound"})).send().await?;
                Ok(r.status().is_success())
            }
        }
        .await;
        if matches!(attempt, Ok(true)) {
            let at = now();
            pod::write_down(|| sqlx::query("UPDATE outbox SET sent_at=$2 WHERE id=$1").bind(id).bind(at).execute(&app.db)).await?;
            sent += 1;
        } else {
            let attempts = row.get::<i32, _>("attempts") + 1;
            sqlx::query("UPDATE outbox SET attempts=$2,next_at=$3,last_error=$4 WHERE id=$1")
                .bind(id).bind(attempts).bind(now() + (1i64 << attempts.min(8)).min(300)).bind(attempt.err().map(|e| e.message)).execute(&app.db).await?;
        }
    }
    Ok(sent)
}

/// Razorpay captures some payments only days after they began. It gives up after 3 days, and some of its guides say 5.
const LATE_DAYS: i64 = 5;
/// Checks that our records match Razorpay's for one day (UTC), and that the money adds up. A day that still goes on is
/// checked up to now, and the report says so: `whole_day` is false.
///
/// Razorpay lists a payment under the day it began, and doesn't say when it was captured. So a check also looks at the days
/// before, and takes from them each captured payment that no check of another day has `counted`.
pub async fn reconcile(app: &App, day: &str) -> Result<Value> {
    let date = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").map_err(|_| invalid("day must be YYYY-MM-DD."))?;
    // Always written the same way, also when somebody asks for 2026-1-5: days are compared as text.
    let day = &date.format("%Y-%m-%d").to_string();
    let start = date.and_hms_opt(0, 0, 0).ok_or_else(internal)?.and_utc().timestamp();
    // Before Razorpay is asked anything. A check that begins just before midnight and ends after it has not seen the whole day.
    let began = now();
    let whole_day = began >= start + DAY;
    let mut theirs = Vec::new();
    for before in 0..=LATE_DAYS {
        let from = start - before * DAY;
        theirs.extend(app.rzp_between("payments", from, from + DAY - 1).await?);
    }
    let refunds = app.rzp_between("refunds", start, start + DAY - 1).await?;
    // Only checks of a whole day count: what somebody saw at noon is still looked at in the night.
    let elsewhere: std::collections::HashSet<String> =
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT jsonb_array_elements_text(r.report->'counted') FROM reconciliations r WHERE r.day<>$1 AND r.day>=$2 AND {WHOLE_DAY}")))
            .bind(day).bind(money::day_of(start - LATE_DAYS * DAY)).fetch_all(&app.db).await?.into_iter().collect();
    let ours = sqlx::query("SELECT id,rzp_payment_id,rzp_order_id,cents,refunded_cents,paid_minor,currency,status FROM topups WHERE mode='live' AND rzp_order_id IS NOT NULL").fetch_all(&app.db).await?;
    let by_order: std::collections::HashMap<String, &sqlx::postgres::PgRow> = ours.iter().map(|t| (t.get::<String, _>("rzp_order_id"), t)).collect();
    let mut problems = Vec::new();
    let (mut counted, mut late, mut matched, mut fixed) = (Vec::new(), 0, 0, 0);
    // A payment that was sent back was captured first.
    for p in theirs.iter().filter(|p| p["status"] == "captured" || p["status"] == "refunded") {
        let Some(id) = p["id"].as_str().filter(|id| !elsewhere.contains(*id)) else { continue };
        counted.push(id);
        late += i64::from(p["created_at"].as_i64().is_some_and(|at| at < start));
        match p["order_id"].as_str().and_then(|o| by_order.get(o)) {
            None => problems.push(json!({"problem":"Razorpay has a payment we have no top-up for","payment_id":p["id"],"amount":p["amount"],"currency":p["currency"]})),
            Some(t) if t.get::<String, _>("status") != "paid" => {
                // Razorpay took the money and the balance never got it: add it now.
                let id: String = t.get("id");
                match api::settle(app, &id, p["id"].as_str()).await {
                    Ok(v) if v["paid"] == true => fixed += 1,
                    _ => problems.push(json!({"problem":"Razorpay captured a payment that could not be added to the balance","topup_id":id,"payment_id":p["id"]})),
                }
            }
            Some(t) if p["amount"].as_i64() != Some(t.get("paid_minor")) || p["currency"] != t.get::<String, _>("currency").as_str() =>
                problems.push(json!({"problem":"The amount at Razorpay is not the amount of the top-up","topup_id":t.get::<String,_>("id"),"payment_id":p["id"]})),
            Some(t) if t.get::<Option<String>, _>("rzp_payment_id").as_deref() != p["id"].as_str() =>
                problems.push(json!({"problem":"Razorpay took two payments for one top-up, and only one was added","topup_id":t.get::<String,_>("id"),"payment_id":p["id"]})),
            Some(_) => matched += 1,
        }
    }
    // What was sent back that day, by us or in Razorpay's dashboard: both sides have to show the same amount.
    let mut sent_back: std::collections::BTreeSet<String> = sqlx::query_scalar("SELECT t.rzp_payment_id FROM history h JOIN topups t ON t.id=h.ref WHERE h.kind='balance_refunded' AND h.at>=$1 AND h.at<$2 AND t.rzp_payment_id IS NOT NULL")
        .bind(start).bind(start + DAY).fetch_all(&app.db).await?.into_iter().collect();
    for r in &refunds {
        sent_back.extend(r["payment_id"].as_str().map(str::to_owned));
        if r["status"] == "failed" {
            problems.push(json!({"problem":"A refund failed at the bank, so they did not get their money","refund_id":r["id"],"payment_id":r["payment_id"]}));
        }
    }
    for payment in &sent_back {
        let Some(t) = ours.iter().find(|t| t.get::<Option<String>, _>("rzp_payment_id").as_ref() == Some(payment)) else { continue };
        let at_razorpay = app.rzp_payment(payment).await?["amount_refunded"].as_i64().unwrap_or(0);
        let recorded = (t.get::<i64, _>("paid_minor") as i128 * t.get::<i64, _>("refunded_cents") as i128 / t.get::<i64, _>("cents") as i128) as i64;
        // Each part sent back is rounded down, so several parts can be a few paise under.
        if (at_razorpay - recorded).abs() > 20 {
            problems.push(json!({"problem":"Razorpay and we don't show the same amount sent back","topup_id":t.get::<String,_>("id"),"payment_id":payment,"at_razorpay":at_razorpay,"recorded":recorded}));
        }
    }
    let their_ids: std::collections::HashSet<&str> = theirs.iter().filter(|p| p["status"] == "captured" || p["status"] == "refunded").filter_map(|p| p["id"].as_str()).collect();
    let day_paid: Vec<(String, String)> = sqlx::query_as("SELECT id,rzp_payment_id FROM topups WHERE mode='live' AND status='paid' AND rzp_payment_id IS NOT NULL AND paid_at>=$1 AND paid_at<$2")
        .bind(start).bind(start + DAY).fetch_all(&app.db).await?;
    for (id, payment) in &day_paid {
        // Clocks differ by seconds around midnight, so a payment only we have is confirmed with Razorpay directly.
        if !their_ids.contains(payment.as_str()) && app.rzp_payment(payment).await.map(|p| p["status"] != "captured" && p["status"] != "refunded").unwrap_or(true) {
            problems.push(json!({"problem":"We added money for a payment Razorpay does not show as captured","topup_id":id,"payment_id":payment}));
        }
    }
    // Everything ever added is either still held, was spent, or was sent back. Nothing else.
    let books: Value = sqlx::query_scalar(
        "SELECT jsonb_build_object(\
         'added',(SELECT COALESCE(SUM(cents),0) FROM topups WHERE mode='live' AND status='paid'),\
         'sent_back',(SELECT COALESCE(SUM(refunded_cents),0) FROM topups WHERE mode='live'),\
         'balances',(SELECT COALESCE(SUM(cents),0) FROM balances WHERE mode='live'),\
         'set_aside',(SELECT COALESCE(SUM(b.held_cents),0) FROM budgets b JOIN balances x ON x.id=b.balance_id WHERE x.mode='live'),\
         'app_funds',(SELECT COALESCE(SUM(f.cents),0) FROM app_funds f JOIN balances x ON x.id=f.balance_id WHERE x.mode='live'),\
         'spent',(SELECT COALESCE(SUM(cents-refunded_cents),0) FROM payments WHERE mode='live'),\
         'balances_off_from_history',(SELECT COUNT(*) FROM balances b WHERE b.cents <> (SELECT COALESCE(SUM(h.cents),0) FROM history h WHERE h.balance_id=b.id)))")
        .fetch_one(&app.db).await?;
    let n = |k: &str| books[k].as_i64().unwrap_or(0);
    let off = n("added") - n("sent_back") - n("balances") - n("set_aside") - n("app_funds") - n("spent");
    if off != 0 {
        problems.push(json!({"problem":"The money does not add up","off_by_cents":off}));
    }
    if n("balances_off_from_history") != 0 {
        problems.push(json!({"problem":"Some balances differ from their history","balances":n("balances_off_from_history")}));
    }
    let mut report = json!({"day":day,"whole_day":whole_day,"began_at":began,"razorpay_captured":counted.len(),"late":late,"counted":counted,"matched":matched,"fixed":fixed,"our_topups_that_day":day_paid.len(),"books":books,"problems":problems});
    sqlx::query("INSERT INTO reconciliations(day,ok,report,created_at) VALUES($1,$2,$3,$4)").bind(day).bind(problems.is_empty()).bind(&report).bind(now()).execute(&app.db).await?;
    if !problems.is_empty() {
        tracing::error!(day, problems = problems.len(), "Our records do not match Razorpay's");
    }
    // Only the next checks need them.
    report.as_object_mut().map(|r| r.remove("counted"));
    Ok(json!({"ok":problems.is_empty(),"report":report}))
}
