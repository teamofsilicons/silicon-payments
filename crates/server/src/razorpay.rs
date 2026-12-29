//! Razorpay: only used to bring money in, and to send refunds back.
use super::*;
use hmac::{Hmac, Mac};

fn hmac_hex(secret: &str, message: &[u8]) -> String {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length");
    mac.update(message);
    mac.finalize().into_bytes().iter().map(|b| format!("{b:02x}")).collect()
}
pub fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |acc, (x, y)| acc | (x ^ y)) == 0
}
/// Whether Razorpay refused an order because its receipt was used before ("Duplicate request").
fn repeated(why: &str) -> bool {
    let why = why.to_ascii_lowercase();
    why.contains("duplicate") || why.contains("receipt")
}
/// The `v1=` signature Silicon Payments webhooks carry: the Silicon Accounts scheme.
pub fn sign_webhook(secret: &str, timestamp: i64, body: &str) -> String {
    format!("v1={}", hmac_hex(secret, format!("{timestamp}.{body}").as_bytes()))
}

/// One charge to a card or UPI approval the Carbon gave earlier. `amount` is in the smallest unit of `currency`.
pub struct Recurring<'a> {
    pub order: &'a str,
    pub amount: i64,
    pub currency: &'a str,
    pub customer: &'a str,
    pub token: &'a str,
    pub email: &'a str,
    pub description: &'a str,
}

impl App {
    async fn rzp(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Result<Value> {
        if self.config.rzp_key_id.is_empty() {
            return Err(Error::new(503, "gateway_not_configured", "Adding money is not set up on this server.")
                .hint("Set RAZORPAY_KEY_ID and RAZORPAY_KEY_SECRET."));
        }
        let (mut status, mut value) = (reqwest::StatusCode::TOO_MANY_REQUESTS, Value::Null);
        // Razorpay did nothing with a request it answers 429, so sending it again is safe.
        for wait in [0, 1, 3] {
            tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
            let mut request = self
                .http
                .request(method.clone(), format!("{}/{path}", self.config.rzp_url))
                .basic_auth(&self.config.rzp_key_id, Some(&self.config.rzp_key_secret));
            if let Some(body) = &body {
                request = request.json(body);
            }
            let response = request.send().await?;
            status = response.status();
            value = response.json().await?;
            if status != reqwest::StatusCode::TOO_MANY_REQUESTS {
                break;
            }
        }
        // Its own trouble (5xx) doesn't say whether the request was done. Only a refusal below means it was not.
        if status.is_server_error() {
            tracing::warn!(%status, path, "Razorpay did not say whether it did a request");
            return Err(Error::new(503, "service_unavailable", "Razorpay did not answer clearly. Please retry in a moment."));
        }
        if !status.is_success() {
            let reason = value["error"]["description"].as_str().unwrap_or("It refused the request.");
            tracing::warn!(%status, path, reason, "Razorpay refused a request");
            let error = Error::new(502, "gateway_refused", format!("Razorpay said: {reason}"))
                .data(json!({"gateway_code": value["error"]["code"], "reason": value["error"]["reason"]}));
            // Outside rupees the per-payment limit is Razorpay's to say; the way past it is the same.
            return Err(if reason.contains("exceeds maximum amount") { error.hint("One payment can't be this large. Add the money in smaller parts.") } else { error });
        }
        Ok(value)
    }
    pub async fn rzp_order(&self, amount: i64, currency: &str, receipt: &str, extra: Value) -> Result<Value> {
        let mut body = json!({"amount":amount,"currency":currency,"receipt":receipt,"payment_capture":true});
        if let (Some(body), Some(extra)) = (body.as_object_mut(), extra.as_object()) {
            body.extend(extra.clone());
        }
        self.rzp(reqwest::Method::POST, "orders", Some(body)).await
    }
    /// The order of a charge nobody is there to confirm. Its receipt is made from what the charge is for, and Razorpay
    /// refuses a receipt it has seen: the second line of defence behind our own `charge_key`. `None`: it was already asked.
    pub async fn rzp_order_once(&self, amount: i64, currency: &str, charge_key: &str, notes: Value) -> Result<Option<Value>> {
        // Razorpay takes 40 characters.
        match self.rzp_order(amount, currency, &hash(charge_key)[..40], json!({"notes":notes})).await {
            Ok(order) => Ok(Some(order)),
            Err(e) if e.code == "gateway_refused" && repeated(&e.message) => {
                tracing::warn!(charge = charge_key, "Razorpay already has an order for this charge, so it is not asked for again");
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }
    pub async fn rzp_payment(&self, id: &str) -> Result<Value> {
        self.rzp(reqwest::Method::GET, &format!("payments/{id}?expand[]=card"), None).await
    }
    pub async fn rzp_order_payments(&self, order: &str) -> Result<Vec<Value>> {
        let v = self.rzp(reqwest::Method::GET, &format!("orders/{order}/payments"), None).await?;
        Ok(v["items"].as_array().cloned().unwrap_or_default())
    }
    pub async fn rzp_capture(&self, id: &str, amount: i64, currency: &str) -> Result<Value> {
        self.rzp(reqwest::Method::POST, &format!("payments/{id}/capture"), Some(json!({"amount":amount,"currency":currency})))
            .await
    }
    pub async fn rzp_refund(&self, id: &str, amount: i64, notes: Value) -> Result<Value> {
        self.rzp(reqwest::Method::POST, &format!("payments/{id}/refund"), Some(json!({"amount":amount,"notes":notes}))).await
    }
    /// Whether the refund carrying this reference was made, for when Razorpay's answer to it never arrived.
    pub async fn rzp_refund_made(&self, payment: &str, reference: &str) -> Result<bool> {
        for wait in [0, 3, 6] {
            tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
            let v = self.rzp(reqwest::Method::GET, &format!("payments/{payment}/refunds?count=100"), None).await?;
            if v["items"].as_array().is_some_and(|all| all.iter().any(|r| r["notes"]["reference"] == reference)) {
                return Ok(true);
            }
        }
        Ok(false)
    }
    /// Banks need a phone number on every approval for repeated charges, so a customer always has one.
    pub async fn rzp_customer(&self, name: &str, email: &str, contact: &str) -> Result<String> {
        let v = self
            .rzp(reqwest::Method::POST, "customers", Some(json!({"name":name,"email":email,"contact":contact,"fail_existing":"0"})))
            .await?;
        Ok(string(&v, "id")?.to_owned())
    }
    /// Charge a card or UPI approval the Carbon gave earlier. Never more than that approval allows.
    pub async fn rzp_recurring(&self, charge: Recurring<'_>) -> Result<Value> {
        let Recurring { order, amount, currency, customer, token, email, description } = charge;
        // Nothing is charged yet here, so failing to read the phone number is a plain failure of the charge.
        let found = self.rzp(reqwest::Method::GET, &format!("customers/{customer}"), None).await.map_err(|e| Error { code: "gateway_refused".into(), ..e })?;
        let contact = found["contact"].as_str().unwrap_or_default();
        self.rzp(
            reqwest::Method::POST,
            "payments/create/recurring",
            Some(json!({"email":email,"contact":contact,"amount":amount,"currency":currency,"order_id":order,
                "customer_id":customer,"token":token,"recurring":"1","description":description})),
        )
        .await
    }
    /// Ends an approval at Razorpay, and so at the bank.
    pub async fn rzp_delete_token(&self, customer: &str, token: &str) -> Result<Value> {
        self.rzp(reqwest::Method::DELETE, &format!("customers/{customer}/tokens/{token}"), None).await
    }
    /// Everything of one kind (`payments` or `refunds`) made in that time.
    pub async fn rzp_between(&self, kind: &str, from: i64, to: i64) -> Result<Vec<Value>> {
        let mut all = Vec::new();
        loop {
            let v = self
                .rzp(reqwest::Method::GET, &format!("{kind}?from={from}&to={to}&count=100&skip={}", all.len()), None)
                .await?;
            let items = v["items"].as_array().cloned().unwrap_or_default();
            let done = items.len() < 100;
            all.extend(items);
            if done || all.len() >= 5_000 {
                return Ok(all);
            }
        }
    }
    /// Checkout's answer is only trusted when Razorpay signed it with our secret.
    pub fn rzp_signed(&self, order: &str, payment: &str, signature: &str) -> bool {
        same(&hmac_hex(&self.config.rzp_key_secret, format!("{order}|{payment}").as_bytes()), signature)
    }
    pub fn rzp_webhook_signed(&self, body: &[u8], signature: &str) -> bool {
        !self.config.rzp_webhook_secret.is_empty() && same(&hmac_hex(&self.config.rzp_webhook_secret, body), signature)
    }

    /// Currency units per dollar at today's rate. Kept per day, so a day's top-ups all use one rate.
    pub async fn fx(&self, currency: &str) -> Result<f64> {
        if currency == "USD" {
            return Ok(1.0);
        }
        let day = money::day_of(now());
        if let Some(rate) = sqlx::query_scalar::<_, f64>("SELECT rate FROM fx_rates WHERE day=$1 AND currency=$2")
            .bind(&day)
            .bind(currency)
            .fetch_optional(&self.db)
            .await?
        {
            return Ok(rate);
        }
        let fetched: Result<Value> = async { Ok(self.http.get(&self.config.fx_url).send().await?.json().await?) }.await;
        if let Ok(v) = fetched
            && let Some(rates) = v["rates"].as_object()
        {
            for (code, rate) in rates {
                if let Some(rate) = rate.as_f64().filter(|r| *r > 0.0) {
                    sqlx::query("INSERT INTO fx_rates(day,currency,rate) VALUES($1,$2,$3) ON CONFLICT DO NOTHING")
                        .bind(&day)
                        .bind(code)
                        .bind(rate)
                        .execute(&self.db)
                        .await?;
                }
            }
        }
        // If today's rates can't be fetched, the latest known rate is used rather than refusing the payment.
        sqlx::query_scalar::<_, f64>("SELECT rate FROM fx_rates WHERE currency=$1 ORDER BY day DESC LIMIT 1")
            .bind(currency)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(|| {
                Error::new(503, "rate_unavailable", format!("Today's {currency} rate could not be fetched."))
                    .hint("Retry in a moment, or pay in USD.")
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_used_receipt_is_not_a_failed_charge() {
        assert!(repeated("Razorpay said: Duplicate request") && repeated("The receipt was already used"));
        assert!(!repeated("Razorpay said: Order amount less than minimum amount allowed"));
        assert_eq!(hash("renewal:sub_1:1767225600")[..40].len(), 40);
    }
    #[test]
    fn signatures() {
        // Razorpay's documented scheme: HMAC-SHA256 of "order|payment" with the key secret.
        assert_eq!(hmac_hex("secret", b"order_1|pay_1").len(), 64);
        assert!(same("abc", "abc") && !same("abc", "abd") && !same("abc", "ab"));
        assert!(sign_webhook("whsec_x", 1, "{}").starts_with("v1="));
    }
}
