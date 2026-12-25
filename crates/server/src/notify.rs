//! Everything people are told. All of it goes through Silicon Ting, and Carbons also get it by email.
//! Rows are written in the same transaction as the change, so a change is never made without its notice.
use super::*;

/// Every ting type, as `silicon-payments.<name>`, with what it means.
pub const TYPES: &[(&str, &str)] = &[
    ("moneyAdded", "Money was added to a Silicon Balance."),
    ("topupFailed", "Adding money failed."),
    ("autoTopupTomorrow", "An auto top-up will be taken tomorrow."),
    ("budgetChanged", "A Silicon was given a budget, or it changed."),
    ("requestMade", "A Silicon asked its custodian for money, a subscription or a payment."),
    ("requestAnswered", "A custodian answered a Silicon's request."),
    ("siliconSubscribed", "A Silicon subscribed to something."),
    ("renewalTomorrow", "A subscription renews tomorrow, with how much will be taken or how much is short."),
    ("subscriptionRenewed", "A subscription renewed."),
    ("subscriptionPastDue", "A subscription could not be renewed and is past due."),
    ("subscriptionCancelled", "A subscription was cancelled."),
    ("paymentRefunded", "A payment was refunded."),
    ("paymentNotCompleted", "Money was added but the app was not paid."),
    ("sellerDecided", "A request to take payments was approved or declined."),
    ("payoutChanged", "A payout was requested, paid or declined."),
    ("payoutDetailsChanged", "A seller's bank details changed, which holds payouts for 48 hours."),
    ("bugReport", "A bug report sent with `silicon-payments report`."),
];
pub const REPORT_TO: &[&str] = &["saketdev12@gmail.com", "shubhastro2@gmail.com", "bugs@teamofsilicons.com"];

/// Tells each account once. `key` makes a retried change tell nobody twice. What happens to pretend money says so,
/// and sends no email.
pub async fn tell(tx: &mut Tx<'_>, to: &[String], mode: &str, kind: &str, key: &str, summary: &str, mut data: Value) -> Result<()> {
    debug_assert!(TYPES.iter().any(|(name, _)| *name == kind), "unknown notification type {kind}");
    let test = mode == "test";
    data["summary"] = json!(if test { format!("Test mode: {summary}") } else { summary.to_owned() });
    let mut seen = std::collections::HashSet::new();
    for uuid in to.iter().filter(|u| !u.is_empty()) {
        if !seen.insert(uuid) {
            continue;
        }
        sqlx::query(
            "INSERT INTO outbox(event_key,channel,recipient,type,data,next_at,created_at) VALUES($1,'ting',$2,$3,$4,$5,$5) ON CONFLICT DO NOTHING",
        )
        .bind(format!("ting:{kind}:{key}:{uuid}"))
        .bind(uuid)
        .bind(format!("{APP_ID}.{kind}"))
        .bind(&data)
        .bind(now())
        .execute(&mut **tx)
        .await?;
        if test {
            continue;
        }
        // Carbons also get each of them by email.
        let email: Option<String> =
            sqlx::query_scalar("SELECT email FROM identities WHERE uuid=$1 AND kind='carbon'").bind(uuid).fetch_optional(&mut **tx).await?.flatten();
        if let Some(email) = email {
            mail(tx, &email, kind, &format!("{key}:{uuid}"), data.clone()).await?;
        }
    }
    Ok(())
}
pub async fn mail(tx: &mut Tx<'_>, email: &str, kind: &str, key: &str, data: Value) -> Result<()> {
    sqlx::query(
        "INSERT INTO outbox(event_key,channel,recipient,type,data,next_at,created_at) VALUES($1,'email',$2,$3,$4,$5,$5) ON CONFLICT DO NOTHING",
    )
    .bind(format!("email:{kind}:{key}:{email}"))
    .bind(email)
    .bind(format!("{APP_ID}.{kind}"))
    .bind(data)
    .bind(now())
    .execute(&mut **tx)
    .await?;
    Ok(())
}
/// Who is told about a balance: the Carbon, or the org's owners and admins.
pub async fn owners(tx: &mut Tx<'_>, owner_kind: &str, owner_id: &str) -> Result<Vec<String>> {
    if owner_kind == "carbon" {
        return Ok(vec![owner_id.to_owned()]);
    }
    Ok(sqlx::query_scalar("SELECT uuid FROM identities WHERE org_id=$1 AND org_admin").bind(owner_id).fetch_all(&mut **tx).await?)
}
/// A seller's webhook event: paid, renewed, past due, cancelled, refunded. Delivered like Silicon Accounts webhooks.
pub async fn webhook(tx: &mut Tx<'_>, app_id: &str, mode: &str, kind: &str, data: Value) -> Result<()> {
    let registered: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM webhooks WHERE app_id=$1 AND mode=$2)")
        .bind(app_id)
        .bind(mode)
        .fetch_one(&mut **tx)
        .await?;
    // A demo shop has no server of its own: its events are kept, to be shown to its owner, and never sent.
    let demo = seller::is_demo(app_id);
    if !registered && !demo {
        return Ok(());
    }
    let event_id = new_id("evt");
    let occurred = chrono::DateTime::from_timestamp(now(), 0).unwrap_or_default().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let body = json!({"event_id":event_id,"type":kind,"occurred_at":occurred,"app_id":app_id,"mode":mode,"data":data});
    sqlx::query("INSERT INTO deliveries(id,app_id,mode,event_id,type,body,next_at,created_at,status) VALUES($1,$2,$3,$4,$5,$6,$7,$7,$8)")
        .bind(new_id("dlv"))
        .bind(app_id)
        .bind(mode)
        .bind(event_id)
        .bind(kind)
        .bind(body.to_string())
        .bind(now())
        .bind(if demo { "demo" } else { "pending" })
        .execute(&mut **tx)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn type_names_are_unique_and_alphanumeric() {
        let mut names: Vec<_> = super::TYPES.iter().map(|(n, _)| *n).collect();
        assert!(names.iter().all(|n| n.chars().all(|c| c.is_ascii_alphanumeric())));
        names.sort();
        names.dedup();
        assert_eq!(names.len(), super::TYPES.len());
    }
}
