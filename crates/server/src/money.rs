//! The money rules that need no database: fees, currencies, periods.
use chrono::{Datelike, Months, TimeZone, Utc};

/// Sales an app or interface makes before Team of Silicons adds its 2%.
pub const FEE_THRESHOLD_CENTS: i64 = 200_000;
/// New earnings wait this long before they can be paid out.
pub const HOLD_SECONDS: i64 = 3 * 86_400;
pub const MIN_PAYOUT_CENTS: i64 = 5_000;
pub const MIN_TOPUP_CENTS: i64 = 100;
/// The gateway refuses very small charges, so a checkout shortfall is never charged below this.
pub const MIN_CHARGE_CENTS: i64 = 50;
pub const GST_BPS: i64 = 1_800;
/// A wire outside India: the bank's fee and the CA certificate, taken out of that payout.
pub const WIRE_FEE_CENTS: i64 = 2_500;
pub const CA_CERTIFICATE_CENTS: i64 = 1_500;
/// Indian bank rules: a renewal above this from an Indian card or UPI is approved by the Carbon each time.
pub const INDIA_MANDATE_LIMIT_PAISE: i64 = 1_500_000;
/// The most Razorpay takes in one rupee payment on this account.
// shortcut: read off Razorpay on 2026-12-10 (an order of 5,00,000.00 is accepted, 5,00,000.01 refused); change it when Razorpay raises the account's limit.
pub const RAZORPAY_MAX_PAISE: i64 = 50_000_000;

/// The fee on a sale, in basis points. It follows Razorpay's rates: 2.5% for a buyer in India, 5% anywhere
/// else, and 2% more once the app has made 2000$ (`sales_before` excludes refunded sales and this sale).
pub fn fee_bps(country: Option<&str>, sales_before: i64) -> i64 {
    let base = if country == Some("IN") { 250 } else { 500 };
    base + if sales_before >= FEE_THRESHOLD_CENTS { 200 } else { 0 }
}
/// Whole cents, half a cent rounds up.
pub fn bps_of(cents: i64, bps: i64) -> i64 {
    (cents * bps + 5_000) / 10_000
}

const EURO: &[&str] = &[
    "AT", "BE", "CY", "DE", "EE", "ES", "FI", "FR", "GR", "HR", "IE", "IT", "LT", "LU", "LV", "MT", "NL", "PT", "SI", "SK",
];
/// What a buyer in `country` is charged in: their own currency where Razorpay supports it, dollars where it doesn't.
pub fn currency_for(country: &str) -> &'static str {
    match country {
        "IN" => "INR",
        "GB" => "GBP",
        "AE" => "AED",
        "SG" => "SGD",
        "AU" => "AUD",
        "CA" => "CAD",
        "JP" => "JPY",
        "CH" => "CHF",
        "HK" => "HKD",
        "NZ" => "NZD",
        "SE" => "SEK",
        "NO" => "NOK",
        "DK" => "DKK",
        "MY" => "MYR",
        "SA" => "SAR",
        "ZA" => "ZAR",
        c if EURO.contains(&c) => "EUR",
        _ => "USD",
    }
}
/// Smallest units in one unit of the currency.
pub fn minor_per_unit(currency: &str) -> f64 {
    if currency == "JPY" { 1.0 } else { 100.0 }
}
pub fn format_minor(minor: i64, currency: &str) -> String {
    match currency {
        "JPY" => format!("{minor} JPY"),
        "INR" => format!("{}.{:02} INR", indian_grouping(minor / 100), minor % 100),
        _ => format!("{}.{:02} {currency}", minor / 100, minor % 100),
    }
}
/// Rupees are grouped the Indian way: the last three digits, then twos (10,93,169).
fn indian_grouping(rupees: i64) -> String {
    let digits = rupees.to_string();
    let (head, tail) = digits.split_at(digits.len().saturating_sub(3));
    let mut out = String::new();
    for (i, c) in head.chars().enumerate() {
        out.push(c);
        if (head.len() - i - 1) % 2 == 0 {
            out.push(',');
        }
    }
    out + tail
}

/// What the buyer is charged for `cents` dollars: (total, tax inside it), in the currency's smallest unit.
/// The amount rounds up so the balance is never worth more than what was paid. India adds GST.
pub fn charge(cents: i64, rate: f64, currency: &str, country: &str) -> (i64, i64) {
    let base = (cents as f64 / 100.0 * rate * minor_per_unit(currency) - 1e-6).ceil() as i64;
    let tax = if country == "IN" { bps_of(base, GST_BPS) } else { 0 };
    (base + tax, tax)
}
/// Paise to cents at that day's rupee rate.
pub fn paise_to_cents(paise: i64, inr_rate: f64) -> i64 {
    (paise as f64 / inr_rate).round() as i64
}

/// The end of a period that starts at `start`: the same day next month or next year.
pub fn period_end(start: i64, period: &str) -> i64 {
    let from = Utc.timestamp_opt(start, 0).single().unwrap_or_else(Utc::now);
    from.checked_add_months(Months::new(if period == "year" { 12 } else { 1 })).unwrap_or(from).timestamp()
}
/// `YYYY-MM`: monthly budgets fill again when this changes, on the first of every month.
pub fn month_of(at: i64) -> String {
    let t = Utc.timestamp_opt(at, 0).single().unwrap_or_else(Utc::now);
    format!("{:04}-{:02}", t.year(), t.month())
}
pub fn day_of(at: i64) -> String {
    Utc.timestamp_opt(at, 0).single().unwrap_or_else(Utc::now).format("%Y-%m-%d").to_string()
}
/// What a payout costs to send, and how it is sent.
pub fn payout_cost(country: &str) -> (i64, &'static str, &'static str) {
    if country == "IN" { (0, "bank_transfer", "INR") } else { (WIRE_FEE_CENTS + CA_CERTIFICATE_CENTS, "wire", "USD") }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fees_follow_the_understanding() {
        assert_eq!(fee_bps(Some("IN"), 0), 250);
        assert_eq!(fee_bps(Some("US"), 0), 500);
        assert_eq!(fee_bps(None, 0), 500);
        // The sale that crosses 2000$ still pays the starting fee; every sale after pays 2% more.
        assert_eq!(fee_bps(Some("IN"), 199_999), 250);
        assert_eq!(fee_bps(Some("IN"), 200_000), 450);
        assert_eq!(fee_bps(Some("DE"), 200_000), 700);
        assert_eq!(bps_of(3_000, 250), 75);
        assert_eq!(bps_of(3_000, 500), 150);
        assert_eq!(bps_of(1, 250), 0);
        assert_eq!(bps_of(20, 250), 1); // half a cent rounds up
        assert_eq!(bps_of(999, 700), 70);
    }
    #[test]
    fn dollars_are_grouped_in_thousands() {
        assert_eq!([5, 99_900, 100_000, -123_456_789].map(crate::dollars), ["$0.05", "$999.00", "$1,000.00", "-$1,234,567.89"]);
    }
    #[test]
    fn rupees_are_grouped_the_indian_way() {
        assert_eq!(format_minor(109_316_972, "INR"), "10,93,169.72 INR");
        assert_eq!(format_minor(10_931_698, "INR"), "1,09,316.98 INR");
        assert_eq!(format_minor(99_999, "INR"), "999.99 INR");
        assert_eq!(format_minor(100_000, "INR"), "1,000.00 INR");
        assert_eq!(format_minor(5, "INR"), "0.05 INR");
        assert_eq!(format_minor(123_456, "USD"), "1234.56 USD");
    }
    #[test]
    fn charges_round_up_and_india_adds_gst() {
        // 10$ at 84.5 rupees: 845.00 plus 18% GST.
        assert_eq!(charge(1_000, 84.5, "INR", "IN"), (99_710, 15_210));
        assert_eq!(charge(1_000, 1.0, "USD", "US"), (1_000, 0));
        assert_eq!(charge(1_000, 0.9234, "EUR", "DE"), (924, 0));
        assert_eq!(charge(1_000, 151.3, "JPY", "JP"), (1_513, 0));
        assert_eq!(charge(1, 84.5, "INR", "IN"), (100, 15)); // 0.845 rupees rounds up to 85 paise, plus GST
    }
    #[test]
    fn periods() {
        let jan31 = Utc.with_ymd_and_hms(2026, 1, 31, 10, 0, 0).unwrap().timestamp();
        assert_eq!(day_of(period_end(jan31, "month")), "2026-02-28");
        assert_eq!(day_of(period_end(jan31, "year")), "2027-01-31");
        assert_eq!(month_of(jan31), "2026-01");
        assert_eq!(currency_for("FR"), "EUR");
        assert_eq!(currency_for("BR"), "USD");
        assert_eq!(payout_cost("IN").0, 0);
        assert_eq!(payout_cost("US").0, 4_000);
    }
}
