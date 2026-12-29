//! Where money moves. Every function here runs inside one database transaction, locks the balance
//! first, and writes the history in the same transaction, so nothing is ever half done.
use super::*;
use crate::auth::Actor;
use crate::notify::{owners, tell, webhook};

#[derive(sqlx::FromRow, Clone, Debug, serde::Serialize)]
pub struct Balance {
    pub id: String,
    pub owner_kind: String,
    pub owner_id: String,
    pub mode: String,
    pub cents: i64,
    pub country: Option<String>,
    pub gstin: Option<String>,
    pub frozen: bool,
    pub max_payment_cents: Option<i64>,
    pub approval_above_cents: Option<i64>,
    pub allow_passing: bool,
}
#[derive(sqlx::FromRow, Clone, Debug, serde::Serialize)]
pub struct Budget {
    pub id: String,
    pub balance_id: String,
    pub holder: String,
    pub kind: String,
    pub cadence: String,
    pub amount_cents: i64,
    pub spent_cents: i64,
    pub held_cents: i64,
    pub status: String,
    pub frozen: bool,
    pub max_payment_cents: Option<i64>,
    pub approval_above_cents: Option<i64>,
    pub scope: String,
    pub scope_apps: Value,
    pub period: String,
}
impl Budget {
    pub fn set_aside(&self) -> bool {
        self.kind == "set_aside"
    }
    /// What the holder can still spend from this budget.
    pub fn left(&self) -> i64 {
        if self.set_aside() { self.held_cents } else { (self.amount_cents - self.spent_cents).max(0) }
    }
    pub fn allows(&self, app_id: &str) -> bool {
        let listed = self.scope_apps.as_array().is_some_and(|apps| apps.iter().any(|a| a == app_id));
        match self.scope.as_str() {
            "only" => listed,
            "except" => !listed,
            _ => true,
        }
    }
}
const BALANCE: &str = "id,owner_kind,owner_id,mode,cents,country,gstin,frozen,max_payment_cents,approval_above_cents,allow_passing";
const BUDGET: &str = "id,balance_id,holder,kind,cadence,amount_cents,spent_cents,held_cents,status,frozen,max_payment_cents,approval_above_cents,scope,scope_apps,period";

/// The balance of a Carbon or an org, created empty the first time, and locked until the transaction ends.
pub async fn balance(tx: &mut Tx<'_>, owner_kind: &str, owner_id: &str, mode: &str) -> Result<Balance> {
    if !matches!(mode, "live" | "test") {
        return Err(invalid("mode must be 'live' or 'test'."));
    }
    let made = sqlx::query("INSERT INTO balances(id,owner_kind,owner_id,mode,created_at) VALUES($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING")
        .bind(new_id("bal"))
        .bind(owner_kind)
        .bind(owner_id)
        .bind(mode)
        .bind(now())
        .execute(&mut **tx)
        .await?;
    if made.rows_affected() > 0 {
        auth::before_changing()?;
    }
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {BALANCE} FROM balances WHERE owner_kind=$1 AND owner_id=$2 AND mode=$3 FOR UPDATE")))
        .bind(owner_kind)
        .bind(owner_id)
        .bind(mode)
        .fetch_one(&mut **tx)
        .await?)
}
pub async fn balance_by_id(tx: &mut Tx<'_>, id: &str) -> Result<Balance> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {BALANCE} FROM balances WHERE id=$1 FOR UPDATE")))
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| Error::new(404, "balance_not_found", "That balance does not exist."))
}
async fn move_balance(tx: &mut Tx<'_>, balance: &mut Balance, delta: i64) -> Result<()> {
    balance.cents += delta;
    debug_assert!(balance.cents >= 0, "callers check before they take money");
    sqlx::query("UPDATE balances SET cents=cents+$2 WHERE id=$1").bind(&balance.id).bind(delta).execute(&mut **tx).await?;
    Ok(())
}
async fn save_budget(tx: &mut Tx<'_>, b: &Budget) -> Result<()> {
    sqlx::query(
        "UPDATE budgets SET kind=$2,cadence=$3,amount_cents=$4,spent_cents=$5,held_cents=$6,status=$7,frozen=$8,\
         max_payment_cents=$9,approval_above_cents=$10,scope=$11,scope_apps=$12,period=$13,updated_at=$14 WHERE id=$1",
    )
    .bind(&b.id)
    .bind(&b.kind)
    .bind(&b.cadence)
    .bind(b.amount_cents)
    .bind(b.spent_cents)
    .bind(b.held_cents)
    .bind(&b.status)
    .bind(b.frozen)
    .bind(b.max_payment_cents)
    .bind(b.approval_above_cents)
    .bind(&b.scope)
    .bind(&b.scope_apps)
    .bind(&b.period)
    .bind(now())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// One line of the history. Nothing in the history is ever changed or deleted.
#[derive(Default)]
pub struct Entry<'a> {
    pub kind: &'a str,
    pub actor: &'a str,
    pub label: &'a str,
    pub balance: Option<&'a str>,
    pub app: Option<&'a str>,
    pub subject: Option<&'a str>,
    pub cents: i64,
    pub reference: Option<&'a str>,
    pub summary: String,
    pub reason: Option<&'a str>,
    pub data: Value,
    pub admin: bool,
}
pub async fn record(tx: &mut Tx<'_>, e: Entry<'_>) -> Result<()> {
    sqlx::query(
        "INSERT INTO history(at,kind,actor,actor_label,balance_id,app_id,subject,cents,ref,summary,reason,data,admin) \
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)",
    )
    .bind(now())
    .bind(e.kind)
    .bind(e.actor)
    .bind(e.label)
    .bind(e.balance)
    .bind(e.app)
    .bind(e.subject)
    .bind(e.cents)
    .bind(e.reference)
    .bind(e.summary)
    .bind(e.reason)
    .bind(if e.data.is_null() { json!({}) } else { e.data })
    .bind(e.admin)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The budget of a holder on a balance, filled for this month if it is a monthly one.
pub async fn budget(tx: &mut Tx<'_>, balance: &mut Balance, holder: &str) -> Result<Option<Budget>> {
    let found: Option<Budget> =
        sqlx::query_as(sqlx::AssertSqlSafe(format!("SELECT {BUDGET} FROM budgets WHERE balance_id=$1 AND holder=$2 AND status<>'removed' FOR UPDATE")))
            .bind(&balance.id)
            .bind(holder)
            .fetch_optional(&mut **tx)
            .await?;
    let Some(mut b) = found else { return Ok(None) };
    fill(tx, balance, &mut b).await?;
    Ok(Some(b))
}
/// On the first of every month a monthly budget goes back to the full amount. What wasn't spent doesn't
/// carry over. For a set aside budget the money to fill it comes out of the custodian's balance.
pub async fn fill(tx: &mut Tx<'_>, balance: &mut Balance, b: &mut Budget) -> Result<()> {
    let month = money::month_of(now());
    if b.cadence != "monthly" || b.period == month || b.status == "removed" {
        return Ok(());
    }
    auth::before_changing()?;
    b.period = month;
    b.spent_cents = 0;
    let mut moved = 0;
    if b.set_aside() && b.status == "active" && !balance.frozen {
        // If the balance can't cover it, the budget gets what is there.
        moved = (b.amount_cents - b.held_cents).clamp(0, balance.cents);
        b.held_cents += moved;
        move_balance(tx, balance, -moved).await?;
    }
    save_budget(tx, b).await?;
    let label = auth::label(&mut **tx, &b.holder).await;
    record(tx, Entry {
        kind: "budget_filled", actor: "system", label: "system", balance: Some(&balance.id), subject: Some(&b.holder),
        cents: -moved, reference: Some(&b.id),
        summary: format!("{label}'s monthly budget was filled to {}", dollars(b.left())),
        ..Default::default()
    })
    .await
}

/// What a payment is paid from.
pub struct Source {
    pub balance: Balance,
    pub budget: Option<Budget>,
    /// Silicons and org members only spend through a budget. A Carbon, and an org's owners and admins, spend the balance itself.
    pub needs_budget: bool,
}
/// A Silicon spends from its custodian's balance, a work account from its org's balance, a Carbon from their own.
pub async fn source(tx: &mut Tx<'_>, actor: &Actor, mode: &str) -> Result<Source> {
    let (kind, owner, needs_budget) = match (&actor.org, actor.silicon, &actor.custodian) {
        (Some(org), silicon, _) => ("org", org.id.clone(), silicon || !org.admin),
        (None, true, Some(custodian)) => ("carbon", custodian.clone(), true),
        (None, true, None) => {
            return Err(Error::new(403, "no_custodian", format!("{} has no custodian yet, so it has no balance to spend from.", actor.id))
                .hint("A Carbon must accept being this Silicon's custodian in Silicon Accounts first."));
        }
        (None, false, _) => ("carbon", actor.uuid.clone(), false),
    };
    let mut balance = balance(tx, kind, &owner, mode).await?;
    if needs_budget {
        end_stale_budgets(tx, &actor.uuid, &balance.id).await?;
    }
    let budget = if needs_budget { budget(tx, &mut balance, &actor.uuid).await? } else { None };
    Ok(Source { balance, budget, needs_budget })
}
/// If a Silicon moved to another custodian, its old budget ends and anything set aside returns to the old custodian.
pub async fn end_stale_budgets(tx: &mut Tx<'_>, holder: &str, current_balance: &str) -> Result<()> {
    let stale: Vec<(String, String)> = sqlx::query_as(
        "SELECT b.id,b.balance_id FROM budgets b JOIN balances x ON x.id=b.balance_id JOIN balances c ON c.id=$2 \
         WHERE b.holder=$1 AND b.status<>'removed' AND b.balance_id<>$2 AND x.mode=c.mode",
    )
    .bind(holder)
    .bind(current_balance)
    .fetch_all(&mut **tx)
    .await?;
    for (_, old_balance) in stale {
        let mut old = balance_by_id(tx, &old_balance).await?;
        remove_budget(tx, &mut old, holder, "system", "system", Some("The Silicon moved to another custodian")).await?;
    }
    Ok(())
}
pub async fn remove_budget(tx: &mut Tx<'_>, balance: &mut Balance, holder: &str, actor: &str, label: &str, reason: Option<&str>) -> Result<()> {
    auth::before_changing()?;
    let Some(mut b) = budget(tx, balance, holder).await? else {
        return Err(Error::new(404, "no_budget", "There is no budget to remove."));
    };
    let back = b.held_cents;
    move_balance(tx, balance, back).await?;
    b.held_cents = 0;
    b.status = "removed".into();
    save_budget(tx, &b).await?;
    let who = auth::label(&mut **tx, holder).await;
    record(tx, Entry {
        kind: "budget_removed", actor, label, balance: Some(&balance.id), subject: Some(holder), cents: back, reference: Some(&b.id),
        summary: if back > 0 { format!("{who}'s budget was removed and {} returned to the balance", dollars(back)) } else { format!("{who}'s budget was removed") },
        reason, ..Default::default()
    })
    .await?;
    tell(tx, &[holder.to_owned()], &balance.mode, "budgetChanged", &format!("{}:removed:{}", b.id, now()),
        "Your budget was removed. Your subscriptions stay, and become past due at their next renewal unless you get a new budget.",
        json!({"budget_id":b.id,"left_cents":0})).await
}

pub struct Buyer<'a> {
    pub uuid: &'a str,
    pub kind: &'a str,
    pub label: &'a str,
}
pub struct Sale<'a> {
    pub app_id: &'a str,
    pub mode: &'a str,
    pub cents: i64,
    pub description: &'a str,
    pub kind: &'a str,
    pub checkout_id: Option<&'a str>,
    pub product_id: Option<&'a str>,
    pub subscription_id: Option<&'a str>,
    pub topup_id: Option<&'a str>,
    pub metadata: Value,
}
fn short(code: &str, message: String, hint: &str, have: i64, need: i64) -> Error {
    Error::new(402, code, message).hint(hint).data(json!({"have_cents":have,"need_cents":need,"short_cents":need-have}))
}

/// Takes `sale.cents` from the balance and gives the seller its earnings, or says exactly why it can't:
/// not enough budget, not enough balance, the budget is paused, the payment is over its limit, or the app isn't allowed.
pub async fn pay(tx: &mut Tx<'_>, buyer: &Buyer<'_>, paid_by: &str, src: &mut Source, limits: bool, sale: Sale<'_>) -> Result<Value> {
    let seller = sqlx::query("SELECT status,COALESCE(NULLIF(checkout->>'name',''),name) FROM sellers WHERE app_id=$1 FOR UPDATE").bind(sale.app_id).fetch_optional(&mut **tx).await?;
    let (status, name) = seller.map(|r| (r.get::<String, _>(0), r.get::<String, _>(1))).unwrap_or(("none".into(), String::new()));
    let seller_name = if name.is_empty() { sale.app_id.to_owned() } else { name };
    if status == "paused" {
        return Err(Error::new(403, "seller_paused", format!("{seller_name} can't take payments right now. Nothing was charged.")));
    }
    if sale.mode == "live" && status != "approved" {
        return Err(Error::new(403, "seller_not_approved", format!("{seller_name} is not approved to take real money yet. Nothing was charged."))
            .hint("It can use test mode until an admin approves it."));
    }
    if src.balance.frozen {
        return Err(Error::new(403, "balance_frozen", "This Silicon Balance is frozen by Team of Silicons. Nothing was charged.")
            .hint("Write to Team of Silicons to find out why."));
    }
    let (cents, have) = (sale.cents, src.balance.cents);
    if src.needs_budget {
        let ask = "Ask your custodian with `silicon-payments requests money AMOUNT --note WHY`.";
        let Some(b) = src.budget.as_mut() else {
            return Err(Error::new(402, "no_budget", format!("{} has no budget, so it can't spend. Nothing was charged.", buyer.label))
                .hint(ask)
                .data(json!({"need_cents":cents,"have_cents":0,"short_cents":cents})));
        };
        if b.frozen {
            return Err(Error::new(403, "budget_frozen", format!("{}'s budget is frozen by Team of Silicons. Nothing was charged.", buyer.label)));
        }
        if b.status == "paused" {
            return Err(Error::new(403, "budget_paused", format!("{}'s budget is paused by its custodian. Nothing was charged.", buyer.label))
                .hint("The custodian can resume it on the Silicon Payments site or with `silicon-payments budgets resume`."));
        }
        if !b.allows(sale.app_id) {
            return Err(Error::new(403, "app_not_allowed", format!("{}'s budget can't be spent in {seller_name}. Nothing was charged.", buyer.label))
                .hint("The org chooses where this budget can be spent."));
        }
        if limits {
            if let Some(max) = b.max_payment_cents.or(src.balance.max_payment_cents).filter(|max| cents > *max) {
                return Err(Error::new(403, "over_limit", format!("This payment of {} is over {}'s limit of {} for one payment. Nothing was charged.", dollars(cents), buyer.label, dollars(max)))
                    .hint("The custodian can raise the limit, or buy it for you: `silicon-payments requests payment CHECKOUT`.")
                    .data(json!({"limit_cents":max,"need_cents":cents})));
            }
            if let Some(above) = b.approval_above_cents.or(src.balance.approval_above_cents).filter(|above| cents > *above) {
                return Err(Error::new(202, "needs_approval", format!("A payment above {} needs the custodian's approval.", dollars(above)))
                    .data(json!({"approval_above_cents":above,"need_cents":cents})));
            }
        }
        if b.left() < cents {
            return Err(short("not_enough_budget", format!("{} has {} of budget left and this costs {}. Nothing was charged.", buyer.label, dollars(b.left()), dollars(cents)), ask, b.left(), cents));
        }
        if b.set_aside() {
            b.held_cents -= cents;
        } else if have < cents {
            // A shared budget is only a limit: the money also has to be in the custodian's balance.
            return Err(short("not_enough_balance", format!("{}'s budget covers this, but the balance it draws from has {} and this costs {}. Nothing was charged.", buyer.label, dollars(have), dollars(cents)),
                "The custodian needs to add money to their Silicon Balance.", have, cents));
        } else {
            move_balance(tx, &mut src.balance, -cents).await?;
        }
        b.spent_cents += cents;
        save_budget(tx, b).await?;
    } else if have < cents {
        return Err(short("not_enough_balance", format!("The Silicon Balance has {} and this costs {}. Nothing was charged.", dollars(have), dollars(cents)),
            "Pay the missing amount at the checkout, or add money on the Silicon Payments site.", have, cents));
    } else {
        move_balance(tx, &mut src.balance, -cents).await?;
    }

    // The 2000$ is counted for each app on its own, over all the time it has been selling. Refunded sales don't count.
    let sales_before: i64 = sqlx::query_scalar("SELECT COALESCE(SUM(cents-refunded_cents),0)::bigint FROM payments WHERE app_id=$1 AND mode=$2")
        .bind(sale.app_id)
        .bind(sale.mode)
        .fetch_one(&mut **tx)
        .await?;
    let fee_bps = money::fee_bps(src.balance.country.as_deref(), sales_before);
    let fee = money::bps_of(cents, fee_bps);
    let (id, at) = (new_id("pay"), now());
    let available_at = at + money::HOLD_SECONDS;
    let budget_id = src.budget.as_ref().map(|b| b.id.clone());
    sqlx::query(
        "INSERT INTO payments(id,app_id,mode,checkout_id,product_id,subscription_id,description,kind,buyer,buyer_kind,paid_by,balance_id,budget_id,\
         cents,fee_bps,fee_cents,country,topup_id,available_at,metadata,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21)",
    )
    .bind(&id)
    .bind(sale.app_id)
    .bind(sale.mode)
    .bind(sale.checkout_id)
    .bind(sale.product_id)
    .bind(sale.subscription_id)
    .bind(sale.description)
    .bind(sale.kind)
    .bind(buyer.uuid)
    .bind(buyer.kind)
    .bind(paid_by)
    .bind(&src.balance.id)
    .bind(&budget_id)
    .bind(cents)
    .bind(fee_bps as i32)
    .bind(fee)
    .bind(&src.balance.country)
    .bind(sale.topup_id)
    .bind(available_at)
    .bind(if sale.metadata.is_null() { json!({}) } else { sale.metadata.clone() })
    .bind(at)
    .execute(&mut **tx)
    .await?;
    sqlx::query("INSERT INTO earnings(app_id,mode,kind,cents,payment_id,available_at,created_at) VALUES($1,$2,'sale',$3,$4,$5,$6)")
        .bind(sale.app_id)
        .bind(sale.mode)
        .bind(cents - fee)
        .bind(&id)
        .bind(available_at)
        .bind(at)
        .execute(&mut **tx)
        .await?;
    let paid_by_label = auth::label(&mut **tx, paid_by).await;
    let verb = match sale.kind {
        "subscription" => "subscribed to",
        "renewal" => "renewed",
        _ => "paid for",
    };
    record(tx, Entry {
        kind: if sale.kind == "renewal" { "renewal" } else { "payment" },
        actor: paid_by, label: &paid_by_label, balance: Some(&src.balance.id), app: Some(sale.app_id), subject: Some(buyer.uuid),
        cents: if src.budget.as_ref().is_some_and(Budget::set_aside) { 0 } else { -cents }, reference: Some(&id),
        summary: format!("{} {verb} {}, {} ({seller_name})", buyer.label, sale.description, dollars(cents)),
        data: json!({"fee_cents":fee,"fee_bps":fee_bps,"mode":sale.mode,"from_set_aside":src.budget.as_ref().is_some_and(Budget::set_aside)}),
        ..Default::default()
    })
    .await?;
    let payment = payment_json(tx, &id).await?;
    webhook(tx, sale.app_id, sale.mode, if sale.kind == "renewal" { "subscription.renewed" } else { "payment.paid" }, json!({"payment":payment})).await?;
    Ok(payment)
}
pub async fn payment_json(tx: &mut Tx<'_>, id: &str) -> Result<Value> {
    sqlx::query_scalar(
        "SELECT to_jsonb(p) || jsonb_build_object('status', CASE WHEN refunded_cents=0 THEN 'paid' WHEN refunded_cents<cents THEN 'partly_refunded' ELSE 'refunded' END,\
         'earning_cents', cents-fee_cents, 'buyer_id', (SELECT public_id FROM identities WHERE uuid=p.buyer), 'sold_by','Team of Silicons') FROM payments p WHERE id=$1",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| Error::new(404, "payment_not_found", "That payment does not exist."))
}

/// Who sends a payment back. `kind` is "seller" or "admin".
pub struct RefundBy<'a> {
    pub kind: &'a str,
    pub id: &'a str,
    pub label: &'a str,
}
/// A refund goes back to the balance it was paid from and comes out of the seller's earnings. The seller gets
/// its fee back too: nothing is cut from the buyer or the seller.
pub async fn refund(tx: &mut Tx<'_>, payment_id: &str, amount: Option<i64>, by: RefundBy<'_>, reason: &str, app_scope: Option<&str>) -> Result<Value> {
    let RefundBy { kind: by_kind, id: by, label: by_label } = by;
    let p = sqlx::query("SELECT app_id,mode,balance_id,budget_id,buyer,cents,fee_cents,refunded_cents,fee_refunded_cents,available_at,description FROM payments WHERE id=$1 FOR UPDATE")
        .bind(payment_id)
        .fetch_optional(&mut **tx)
        .await?
        .filter(|p| app_scope.is_none_or(|app| p.get::<String, _>("app_id") == app))
        .ok_or_else(|| Error::new(404, "payment_not_found", "That payment does not exist for this app."))?;
    let (paid, already, fee, fee_back_already): (i64, i64, i64, i64) = (p.get("cents"), p.get("refunded_cents"), p.get("fee_cents"), p.get("fee_refunded_cents"));
    if paid == already {
        return Err(Error::new(404, "nothing_to_refund", format!("This payment of {} is already refunded in full.", dollars(paid))));
    }
    let cents = amount.unwrap_or(paid - already);
    if cents <= 0 || cents > paid - already {
        return Err(Error::new(409, "refund_too_large", format!("This payment was {} and {} is already refunded, so at most {} can be refunded.", dollars(paid), dollars(already), dollars(paid - already)))
            .data(json!({"refundable_cents":paid-already})));
    }
    // The last refund returns whatever fee is left, so the parts always add up to the whole fee.
    let fee_back = if cents + already == paid { fee - fee_back_already } else { (fee * cents + paid / 2) / paid };
    let (app_id, mode, buyer): (String, String, String) = (p.get("app_id"), p.get("mode"), p.get("buyer"));
    let mut balance = balance_by_id(tx, p.get("balance_id")).await?;
    // Money that came from a set aside budget goes back to it while it still exists.
    let mut to_budget = false;
    if let Some(mut b) = budget(tx, &mut balance, &buyer).await?.filter(|b| Some(&b.id) == p.get::<Option<String>, _>("budget_id").as_ref()) {
        b.spent_cents = (b.spent_cents - cents).max(0);
        if b.set_aside() {
            b.held_cents += cents;
            to_budget = true;
        }
        save_budget(tx, &b).await?;
    }
    if !to_budget {
        move_balance(tx, &mut balance, cents).await?;
    }
    let (id, at) = (new_id("ref"), now());
    sqlx::query("UPDATE payments SET refunded_cents=refunded_cents+$2,fee_refunded_cents=fee_refunded_cents+$3 WHERE id=$1")
        .bind(payment_id)
        .bind(cents)
        .bind(fee_back)
        .execute(&mut **tx)
        .await?;
    sqlx::query("INSERT INTO refunds(id,payment_id,app_id,mode,cents,fee_cents,by_kind,by,reason,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)")
        .bind(&id)
        .bind(payment_id)
        .bind(&app_id)
        .bind(&mode)
        .bind(cents)
        .bind(fee_back)
        .bind(by_kind)
        .bind(by)
        .bind(reason)
        .bind(at)
        .execute(&mut **tx)
        .await?;
    // It comes out of the earnings still on hold, or, if those were paid out, out of what the seller earns next.
    sqlx::query("INSERT INTO earnings(app_id,mode,kind,cents,payment_id,available_at,created_at) VALUES($1,$2,'refund',$3,$4,$5,$6)")
        .bind(&app_id)
        .bind(&mode)
        .bind(-(cents - fee_back))
        .bind(payment_id)
        .bind(p.get::<i64, _>("available_at").max(at))
        .bind(at)
        .execute(&mut **tx)
        .await?;
    let buyer_label = auth::label(&mut **tx, &buyer).await;
    let seller_name: String = sqlx::query_scalar("SELECT COALESCE(NULLIF(name,''),app_id) FROM sellers WHERE app_id=$1").bind(&app_id).fetch_optional(&mut **tx).await?.unwrap_or_else(|| app_id.clone());
    let summary = format!("{} was refunded to {buyer_label} for {} ({seller_name})", dollars(cents), p.get::<String, _>("description"));
    record(tx, Entry {
        kind: "refund", actor: by, label: by_label, balance: Some(&balance.id), app: Some(&app_id), subject: Some(&buyer),
        cents: if to_budget { 0 } else { cents }, reference: Some(&id), summary: summary.clone(),
        reason: Some(reason).filter(|r| !r.is_empty()), data: json!({"payment_id":payment_id,"fee_returned_cents":fee_back,"by":by_kind}),
        admin: by_kind == "admin",
    })
    .await?;
    let mut to = owners(tx, &balance.owner_kind, &balance.owner_id).await?;
    to.push(buyer.clone());
    tell(tx, &to, &mode, "paymentRefunded", &id, &summary, json!({"refund_id":id,"payment_id":payment_id,"cents":cents,"app_id":app_id})).await?;
    let refund: Value = sqlx::query_scalar("SELECT to_jsonb(r) FROM refunds r WHERE id=$1").bind(&id).fetch_one(&mut **tx).await?;
    let payment = payment_json(tx, payment_id).await?;
    webhook(tx, &app_id, &mode, "payment.refunded", json!({"refund":refund,"payment":payment})).await?;
    Ok(refund)
}

/// Money shows in the balance only after Razorpay confirms the payment, and the same payment is never added twice.
/// `gateway` is Razorpay's own record of the payment; `None` is test mode's pretend money.
pub async fn credit_topup(tx: &mut Tx<'_>, topup_id: &str, gateway: Option<&Value>, inr_rate: f64) -> Result<(Value, bool)> {
    let t = sqlx::query("SELECT status,balance_id,cents,currency,country,paid_minor,rzp_order_id,actor,purpose,mandate FROM topups WHERE id=$1 FOR UPDATE")
        .bind(topup_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| Error::new(404, "topup_not_found", "That top-up does not exist."))?;
    if t.get::<String, _>("status") == "paid" {
        return Ok((topup_json(tx, topup_id).await?, false));
    }
    let (cents, currency): (i64, String) = (t.get("cents"), t.get("currency"));
    if let Some(g) = gateway {
        let fits = g["status"] == "captured"
            && g["order_id"].as_str() == t.get::<Option<String>, _>("rzp_order_id").as_deref()
            && g["amount"].as_i64() == Some(t.get("paid_minor"))
            && g["currency"] == currency.as_str();
        if !fits {
            return Err(Error::new(409, "payment_not_confirmed", "Razorpay has not confirmed this payment for this top-up, so no money was added.")
                .data(json!({"gateway_status":g["status"],"gateway_error":g["error_description"]})));
        }
        let fee = g["fee"].as_i64().unwrap_or(0);
        // Razorpay turns other currencies into rupees at its own rate, which is lower than the day's rate. That gap is a cost too.
        let settled = if currency == "INR" { t.get::<i64, _>("paid_minor") } else { g["base_amount"].as_i64().unwrap_or(0) };
        let fx_loss = if currency == "INR" || settled == 0 { 0 } else { cents - money::paise_to_cents(settled, inr_rate) };
        sqlx::query(
            "UPDATE topups SET status='paid',paid_at=$2,rzp_payment_id=$3,method=$4,international=$5,card_network=$6,card_type=$7,\
             rzp_fee_paise=$8,rzp_tax_paise=$9,cost_cents=$10,settled_paise=$11,fx_loss_cents=$12 WHERE id=$1",
        )
        .bind(topup_id)
        .bind(now())
        .bind(g["id"].as_str())
        .bind(g["method"].as_str())
        .bind(g["international"].as_bool())
        .bind(g["card"]["network"].as_str())
        .bind(g["card"]["type"].as_str())
        .bind(fee)
        .bind(g["tax"].as_i64().unwrap_or(0))
        .bind(money::paise_to_cents(fee, inr_rate))
        .bind(settled)
        .bind(fx_loss)
        .execute(&mut **tx)
        .await?;
    } else {
        sqlx::query("UPDATE topups SET status='paid',paid_at=$2,method='test',cost_cents=0,fx_loss_cents=0 WHERE id=$1 AND mode='test'")
            .bind(topup_id)
            .bind(now())
            .execute(&mut **tx)
            .await?;
    }
    let mut balance = balance_by_id(tx, t.get("balance_id")).await?;
    move_balance(tx, &mut balance, cents).await?;
    // Where they pay from is where they last paid from: it decides the seller's fee.
    sqlx::query("UPDATE balances SET country=$2 WHERE id=$1").bind(&balance.id).bind(t.get::<String, _>("country")).execute(&mut **tx).await?;
    if t.get::<String, _>("purpose") == "auto_topup" {
        sqlx::query("UPDATE auto_topups SET last_error=NULL WHERE balance_id=$1").bind(&balance.id).execute(&mut **tx).await?;
    }
    let actor: String = t.get("actor");
    let label = auth::label(&mut **tx, &actor).await;
    let paid = money::format_minor(t.get("paid_minor"), &currency);
    let summary = format!("{} was added to the Silicon Balance ({paid} paid)", dollars(cents));
    record(tx, Entry {
        kind: "topup", actor: &actor, label: &label, balance: Some(&balance.id), cents, reference: Some(topup_id),
        summary: summary.clone(), data: json!({"paid":paid,"purpose":t.get::<String,_>("purpose")}), ..Default::default()
    })
    .await?;
    let to = owners(tx, &balance.owner_kind, &balance.owner_id).await?;
    tell(tx, &to, &balance.mode, "moneyAdded", topup_id, &summary, json!({"topup_id":topup_id,"cents":cents,"balance_cents":balance.cents})).await?;
    Ok((topup_json(tx, topup_id).await?, true))
}
pub async fn topup_json(tx: &mut Tx<'_>, id: &str) -> Result<Value> {
    Ok(sqlx::query_scalar("SELECT to_jsonb(t) FROM topups t WHERE id=$1").bind(id).fetch_one(&mut **tx).await?)
}

/// Pays an open checkout. For a subscription the buyer agrees to its mandate: this amount, every period, until cancelled.
pub async fn pay_checkout(tx: &mut Tx<'_>, buyer: &Buyer<'_>, paid_by: &str, src: &mut Source, limits: bool, checkout_id: &str, topup_id: Option<&str>) -> Result<Value> {
    let c = sqlx::query("SELECT app_id,mode,product_id,name,cents,kind,period,customer,status,payment_id,expires_at,metadata FROM checkouts WHERE id=$1 FOR UPDATE")
        .bind(checkout_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| Error::new(404, "checkout_not_found", "That checkout does not exist.").hint("Ask the app for a new checkout."))?;
    let (status, mode): (String, String) = (c.get("status"), c.get("mode"));
    if status == "paid" {
        return Err(Error::new(409, "checkout_already_paid", "This checkout is already paid. Nothing was charged again.")
            .data(json!({"payment_id":c.get::<Option<String>,_>("payment_id")})));
    }
    if status != "open" || c.get::<i64, _>("expires_at") < now() {
        return Err(Error::new(410, "checkout_expired", "This checkout is no longer open. Nothing was charged.").hint("Ask the app for a new checkout."));
    }
    if c.get::<Option<String>, _>("customer").is_some_and(|only| only != buyer.uuid) {
        return Err(Error::new(403, "checkout_for_someone_else", "This checkout was opened for a different account. Nothing was charged."));
    }
    if mode != src.balance.mode {
        return Err(internal());
    }
    let (app_id, name, kind, cents): (String, String, String, i64) = (c.get("app_id"), c.get("name"), c.get("kind"), c.get("cents"));
    let (product, period): (Option<String>, Option<String>) = (c.get("product_id"), c.get("period"));
    let subscription_id = (kind == "subscription").then(|| new_id("sub"));
    let via_budget = src.needs_budget;
    let payment = pay(tx, buyer, paid_by, src, limits, Sale {
        app_id: &app_id, mode: &mode, cents, description: &name, kind: &kind, checkout_id: Some(checkout_id),
        product_id: product.as_deref(), subscription_id: subscription_id.as_deref(), topup_id, metadata: c.get("metadata"),
    })
    .await?;
    let mut subscription = Value::Null;
    if let Some(sub) = &subscription_id {
        let period = period.unwrap_or_else(|| "month".into());
        sqlx::query(
            "INSERT INTO subscriptions(id,app_id,mode,product_id,name,cents,period,subscriber,subscriber_kind,via_budget,balance_id,status,period_start,period_end,metadata,created_at) \
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,'active',$12,$13,$14,$12)",
        )
        .bind(sub)
        .bind(&app_id)
        .bind(&mode)
        .bind(&product)
        .bind(&name)
        .bind(cents)
        .bind(&period)
        .bind(buyer.uuid)
        .bind(buyer.kind)
        .bind(via_budget)
        .bind(&src.balance.id)
        .bind(now())
        .bind(money::period_end(now(), &period))
        .bind(c.get::<Value, _>("metadata"))
        .execute(&mut **tx)
        .await?;
        subscription = subscription_json(tx, sub).await?;
        if buyer.kind == "silicon" {
            let to = owners(tx, &src.balance.owner_kind, &src.balance.owner_id).await?;
            let summary = format!("{} subscribed to {name}, {} a {period}", buyer.label, dollars(cents));
            tell(tx, &to, &mode, "siliconSubscribed", sub, &summary, json!({"subscription_id":sub,"silicon":buyer.label,"cents":cents,"period":period,"app_id":app_id})).await?;
        }
        let sold = subscription_for_seller(tx, sub).await?;
        webhook(tx, &app_id, &mode, "subscription.created", sold).await?;
    }
    sqlx::query("UPDATE checkouts SET status='paid',payment_id=$2,subscription_id=$3,paid_at=$4 WHERE id=$1")
        .bind(checkout_id)
        .bind(payment["id"].as_str())
        .bind(&subscription_id)
        .bind(now())
        .execute(&mut **tx)
        .await?;
    Ok(json!({"paid":true,"payment":payment,"subscription":subscription,"balance_cents":src.balance.cents,
        "budget_left_cents":src.budget.as_ref().map(Budget::left)}))
}
/// A row `s` of subscriptions as its seller gets it, in webhooks and in its own reads alike. Every field is named, so what
/// belongs to the buyer (the balance, a card's or UPI's approval, reminders) never goes along.
pub const FOR_SELLER: &str = "jsonb_build_object('id',s.id,'app_id',s.app_id,'mode',s.mode,'product_id',s.product_id,'name',s.name,'cents',s.cents,'period',s.period,\
    'subscriber',s.subscriber,'subscriber_id',(SELECT public_id FROM identities WHERE uuid=s.subscriber),'subscriber_kind',s.subscriber_kind,'via_budget',s.via_budget,\
    'status',s.status,'cancel_at_period_end',s.cancel_at_period_end,'period_start',s.period_start,'period_end',s.period_end,'past_due_since',s.past_due_since,\
    'cancelled_at',s.cancelled_at,'cancel_reason',s.cancel_reason,'metadata',s.metadata,'created_at',s.created_at)";
pub async fn subscription_for_seller(tx: &mut Tx<'_>, id: &str) -> Result<Value> {
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT {FOR_SELLER} FROM subscriptions s WHERE id=$1"))).bind(id).fetch_one(&mut **tx).await?)
}
/// The same for the subscriber and whoever manages the balance it is paid from.
pub async fn subscription_json(tx: &mut Tx<'_>, id: &str) -> Result<Value> {
    sqlx::query_scalar(
        "SELECT to_jsonb(s) - 'rzp_customer_id' - 'rzp_token_id' || jsonb_build_object('subscriber_id',(SELECT public_id FROM identities WHERE uuid=s.subscriber),\
         'renews_from_card_or_upi', s.rzp_token_id IS NOT NULL) FROM subscriptions s WHERE id=$1",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| Error::new(404, "subscription_not_found", "That subscription does not exist."))
}

/// Cancels a subscription. Unless `now` it stays active until the end of the period already paid for.
pub async fn cancel_subscription(tx: &mut Tx<'_>, id: &str, immediately: bool, by: &str, by_label: &str, reason: &str) -> Result<Value> {
    let s = sqlx::query("SELECT status,app_id,mode,name,subscriber,balance_id,period_end FROM subscriptions WHERE id=$1 FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| Error::new(404, "subscription_not_found", "That subscription does not exist."))?;
    let status: String = s.get("status");
    if status == "cancelled" {
        return subscription_json(tx, id).await;
    }
    // A past due subscription has no paid period left, so it ends now. Cancelling ends its card or UPI approval too.
    let ends_now = immediately || status == "past_due";
    // Ended at the bank too (the worker does it), so it stops showing as active in the buyer's card or UPI app.
    sqlx::query("INSERT INTO rzp_revocations(token_id,customer_id,created_at) SELECT rzp_token_id,rzp_customer_id,$2 FROM subscriptions \
        WHERE id=$1 AND rzp_token_id IS NOT NULL AND rzp_customer_id IS NOT NULL ON CONFLICT DO NOTHING").bind(id).bind(now()).execute(&mut **tx).await?;
    if ends_now {
        sqlx::query("UPDATE subscriptions SET status='cancelled',cancelled_at=$2,cancel_reason=$3,rzp_token_id=NULL WHERE id=$1")
            .bind(id).bind(now()).bind(reason).execute(&mut **tx).await?;
    } else {
        sqlx::query("UPDATE subscriptions SET cancel_at_period_end=true,cancel_reason=$2,rzp_token_id=NULL WHERE id=$1")
            .bind(id).bind(reason).execute(&mut **tx).await?;
    }
    let (app_id, mode, name, subscriber): (String, String, String, String) = (s.get("app_id"), s.get("mode"), s.get("name"), s.get("subscriber"));
    let who = auth::label(&mut **tx, &subscriber).await;
    let summary = if ends_now {
        format!("{who}'s subscription to {name} was cancelled")
    } else {
        format!("{who}'s subscription to {name} was cancelled and stays active until the end of the time already paid for")
    };
    let balance = balance_by_id(tx, s.get("balance_id")).await?;
    record(tx, Entry {
        kind: "subscription_cancelled", actor: by, label: by_label, balance: Some(&balance.id), app: Some(&app_id), subject: Some(&subscriber),
        reference: Some(id), summary: summary.clone(), reason: Some(reason).filter(|r| !r.is_empty()), ..Default::default()
    })
    .await?;
    let mut to = owners(tx, &balance.owner_kind, &balance.owner_id).await?;
    to.push(subscriber);
    tell(tx, &to, &mode, "subscriptionCancelled", &format!("{id}:{ends_now}"), &summary, json!({"subscription_id":id,"app_id":app_id,"ends_now":ends_now})).await?;
    let subscription = subscription_for_seller(tx, id).await?;
    webhook(tx, &app_id, &mode, "subscription.cancelled", subscription).await?;
    subscription_json(tx, id).await
}

/// Gives, raises, lowers or changes a budget. It applies straight away.
#[allow(clippy::too_many_arguments)]
pub async fn set_budget(tx: &mut Tx<'_>, balance: &mut Balance, holder: &str, body: &Value, actor: &str, label: &str) -> Result<Budget> {
    let existing = budget(tx, balance, holder).await?;
    let pick = |key: &str, old: Option<&str>, allowed: &[&str], default: &str| -> Result<String> {
        let value = body[key].as_str().or(old).unwrap_or(default);
        if allowed.contains(&value) { Ok(value.to_owned()) } else { Err(invalid(format!("{key} must be one of: {}.", allowed.join(", ")))) }
    };
    let kind = pick("kind", existing.as_ref().map(|b| b.kind.as_str()), &["shared", "set_aside"], "shared")?;
    let cadence = pick("cadence", existing.as_ref().map(|b| b.cadence.as_str()), &["once", "monthly"], "once")?;
    let scope = pick("scope", existing.as_ref().map(|b| b.scope.as_str()), &["everywhere", "only", "except"], "everywhere")?;
    if scope != "everywhere" && balance.owner_kind != "org" {
        return Err(invalid("Only an org chooses where a member's budget can be spent."));
    }
    let amount = match (body.get("cents"), &existing) {
        (Some(v), _) if !v.is_null() => v.as_i64().filter(|c| (0..=100_000_000).contains(c)).ok_or_else(|| invalid("cents must be a whole number of cents, 0 or more."))?,
        (_, Some(b)) => b.amount_cents,
        _ => return Err(invalid("cents is required: the amount of the budget in cents.")),
    };
    let limit = |key: &str, old: Option<i64>| -> Result<Option<i64>> {
        match body.get(key) {
            None => Ok(old),
            Some(Value::Null) => Ok(None),
            Some(v) => v.as_i64().filter(|c| *c > 0).map(Some).ok_or_else(|| invalid(format!("{key} must be a positive number of cents, or null to remove it."))),
        }
    };
    let created = existing.is_none();
    let mut b = match existing {
        Some(b) => b,
        None => {
            let id = new_id("bud");
            sqlx::query("INSERT INTO budgets(id,balance_id,holder,kind,cadence,amount_cents,period,created_at,updated_at) VALUES($1,$2,$3,'shared','once',0,$4,$5,$5)")
                .bind(&id).bind(&balance.id).bind(holder).bind(money::month_of(now())).bind(now()).execute(&mut **tx).await?;
            budget(tx, balance, holder).await?.ok_or_else(internal)?
        }
    };
    // What is left moves by the same amount the budget does, and never below nothing.
    let left = (b.left() + amount - b.amount_cents).max(0).min(amount);
    let balance_before = balance.cents;
    if b.set_aside() {
        move_balance(tx, balance, b.held_cents).await?;
        b.held_cents = 0;
    }
    if kind == "set_aside" {
        if balance.cents < left {
            return Err(short("not_enough_balance", format!("Setting aside {} needs that much in the balance, which has {}.", dollars(left), dollars(balance.cents)),
                "Add money first, or give a shared budget, which is only a limit.", balance.cents, left));
        }
        move_balance(tx, balance, -left).await?;
        b.held_cents = left;
    }
    b.spent_cents = amount - left;
    b.kind = kind;
    b.cadence = cadence;
    b.amount_cents = amount;
    b.scope = scope;
    if let Some(apps) = body.get("scope_apps") {
        if !apps.as_array().is_some_and(|a| a.iter().all(Value::is_string)) {
            return Err(invalid("scope_apps must be a list of app ids."));
        }
        b.scope_apps = apps.clone();
    }
    b.max_payment_cents = limit("max_payment_cents", b.max_payment_cents)?;
    b.approval_above_cents = limit("approval_above_cents", b.approval_above_cents)?;
    save_budget(tx, &b).await?;
    let who = auth::label(&mut **tx, holder).await;
    let how = format!("{}{}", if b.set_aside() { "set aside" } else { "shared" }, if b.cadence == "monthly" { ", every month" } else { "" });
    let summary = format!("{who} {} a budget of {} ({how}), {} left", if created { "was given" } else { "now has" }, dollars(amount), dollars(b.left()));
    record(tx, Entry {
        kind: if created { "budget_given" } else { "budget_changed" }, actor, label, balance: Some(&balance.id), subject: Some(holder),
        cents: balance.cents - balance_before, reference: Some(&b.id), summary: summary.clone(), data: json!({"kind":b.kind,"cadence":b.cadence,"amount_cents":amount,"left_cents":b.left()}),
        ..Default::default()
    })
    .await?;
    tell(tx, &[holder.to_owned()], &balance.mode, "budgetChanged", &format!("{}:{}", b.id, now()), &summary,
        json!({"budget_id":b.id,"amount_cents":amount,"left_cents":b.left(),"kind":b.kind,"cadence":b.cadence})).await?;
    Ok(b)
}
/// Takes back whatever is unspent of a set aside budget. It returns to the balance.
pub async fn take_back(tx: &mut Tx<'_>, balance: &mut Balance, holder: &str, actor: &str, label: &str) -> Result<Budget> {
    let mut b = budget(tx, balance, holder).await?.ok_or_else(|| Error::new(404, "no_budget", "There is no budget to take back from."))?;
    if !b.set_aside() {
        return Err(Error::new(409, "not_set_aside", "This is a shared budget: the money never left the balance, so there is nothing to take back.")
            .hint("Lower or remove the budget instead."));
    }
    let back = b.held_cents;
    move_balance(tx, balance, back).await?;
    b.held_cents = 0;
    b.amount_cents = b.spent_cents;
    save_budget(tx, &b).await?;
    let who = auth::label(&mut **tx, holder).await;
    let summary = format!("{} set aside for {who} was taken back", dollars(back));
    record(tx, Entry {
        kind: "budget_taken_back", actor, label, balance: Some(&balance.id), subject: Some(holder), cents: back,
        reference: Some(&b.id), summary: summary.clone(), ..Default::default()
    })
    .await?;
    tell(tx, &[holder.to_owned()], &balance.mode, "budgetChanged", &format!("{}:back:{}", b.id, now()), &summary, json!({"budget_id":b.id,"left_cents":0})).await?;
    Ok(b)
}
pub async fn set_budget_status(tx: &mut Tx<'_>, balance: &mut Balance, holder: &str, status: &str, actor: &str, label: &str) -> Result<Budget> {
    let mut b = budget(tx, balance, holder).await?.ok_or_else(|| Error::new(404, "no_budget", "There is no budget to change."))?;
    b.status = status.to_owned();
    save_budget(tx, &b).await?;
    let who = auth::label(&mut **tx, holder).await;
    let summary = format!("{who}'s budget was {}", if status == "paused" { "paused" } else { "resumed" });
    record(tx, Entry {
        kind: if status == "paused" { "budget_paused" } else { "budget_resumed" }, actor, label, balance: Some(&balance.id),
        subject: Some(holder), reference: Some(&b.id), summary: summary.clone(), ..Default::default()
    })
    .await?;
    tell(tx, &[holder.to_owned()], &balance.mode, "budgetChanged", &format!("{}:{status}:{}", b.id, now()), &summary, json!({"budget_id":b.id,"status":status,"left_cents":b.left()})).await?;
    Ok(b)
}
/// A Silicon gives part of its own budget to another Silicon of the same custodian, when the custodian allows it.
pub async fn pass_budget(tx: &mut Tx<'_>, src: &mut Source, from: &Buyer<'_>, to: &str, cents: i64) -> Result<Value> {
    if !src.balance.allow_passing {
        return Err(Error::new(403, "passing_not_allowed", "Your custodian has not let their Silicons pass budget to each other.")
            .hint("The custodian turns it on with `silicon-payments budgets limits --allow-passing true`."));
    }
    let Some(mine) = src.budget.as_mut() else { return Err(Error::new(402, "no_budget", format!("{} has no budget to pass on.", from.label))) };
    if mine.status != "active" || mine.frozen {
        return Err(Error::new(403, "budget_paused", format!("{}'s budget is paused, so it can't be passed on.", from.label)));
    }
    if mine.left() < cents {
        return Err(short("not_enough_budget", format!("{} has {} of budget left and wants to pass on {}.", from.label, dollars(mine.left()), dollars(cents)), "Pass a smaller amount.", mine.left(), cents));
    }
    let set_aside = mine.set_aside();
    mine.amount_cents -= cents;
    if set_aside {
        mine.held_cents -= cents;
        // Back through the balance, then set aside again for the other Silicon.
        sqlx::query("UPDATE balances SET cents=cents+$2 WHERE id=$1").bind(&src.balance.id).bind(cents).execute(&mut **tx).await?;
        src.balance.cents += cents;
    }
    let mine = mine.clone();
    save_budget(tx, &mine).await?;
    let theirs = budget(tx, &mut src.balance, to).await?;
    let body = json!({"cents": theirs.as_ref().map_or(0, |b| b.amount_cents) + cents,
        "kind": theirs.as_ref().map_or(mine.kind.clone(), |b| b.kind.clone())});
    // The receiving budget keeps its own kind; money for a set aside one is set aside again.
    let given = set_budget(tx, &mut src.balance, to, &body, from.uuid, from.label).await?;
    let to_label = auth::label(&mut **tx, to).await;
    record(tx, Entry {
        kind: "budget_passed", actor: from.uuid, label: from.label, balance: Some(&src.balance.id), subject: Some(to),
        cents: if set_aside { cents } else { 0 }, reference: Some(&given.id), summary: format!("{} passed {} of its budget to {to_label}", from.label, dollars(cents)), ..Default::default()
    })
    .await?;
    Ok(json!({"passed_cents":cents,"your_budget_left_cents":mine.left(),"their_budget_left_cents":given.left()}))
}
