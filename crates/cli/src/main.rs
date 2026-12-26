//! `silicon-payments`: everything a Carbon, a Silicon, an org or a seller does with Silicon Payments.
//! Built on the `silicon-payments-client` package only. It keeps a session in `{home}/.payments/`.
use clap::{Args as ClapArgs, Parser, Subcommand};
use serde_json::{Value, json};
use silicon_payments_client::{APP_ID, BACKEND_URL, Client, Error, PAGES_URL};
use std::path::{Path, PathBuf};

const DOCS: &[(&str, &str, &str)] = &[
    ("start", "Where to begin, and every other page", include_str!("../../../docs/README.md")),
    ("add-payments", "How to add payments to an app", include_str!("../../../docs/add-payments-to-an-app.md")),
    ("subscriptions", "How to sell a subscription", include_str!("../../../docs/sell-a-subscription.md")),
    ("silicon-pays", "How a Silicon pays", include_str!("../../../docs/how-a-silicon-pays.md")),
    ("budgets", "How to give a Silicon a budget", include_str!("../../../docs/give-a-silicon-a-budget.md")),
    ("payouts", "How to ask for a payout", include_str!("../../../docs/ask-for-a-payout.md")),
    ("orgs", "How an org pays for its members", include_str!("../../../docs/orgs.md")),
    ("why", "Why it works the way it does", include_str!("../../../docs/why-it-works-this-way.md")),
    ("fees", "Fees, and what a payment costs", include_str!("../../../docs/fees.md")),
    ("webhooks", "Webhooks and how to check them", include_str!("../../../docs/webhooks.md")),
    ("errors", "Every error and what to do about it", include_str!("../../../docs/errors.md")),
    ("api", "The HTTP API", include_str!("../../../docs/api.md")),
    ("cli", "This command line", include_str!("../../../docs/cli.md")),
];

#[derive(Parser)]
#[command(
    name = "silicon-payments",
    version,
    about = "Pay, sell and manage a Silicon Balance from the command line.",
    long_about = "Pay, sell and manage a Silicon Balance from the command line.\n\n\
A Silicon Balance holds dollars a Carbon or an org added. A Silicon never has one of its own: it spends through\n\
the budget its custodian gives it. Apps sell through checkouts; Team of Silicons is the seller on every receipt.\n\n\
Start here:\n\
  silicon-payments login --slt TOKEN     sign in (TOKEN from: silicon-accounts login --app silicon-payments)\n\
  silicon-payments balance               a Carbon's balance, or a Silicon's budget\n\
  silicon-payments pay chk_...           pay a checkout an app gave you\n\
  silicon-payments requests money 20     a Silicon asks its custodian for $20\n\
  silicon-payments docs                  the docs, bundled\n\n\
Every command has --help. Amounts are dollars, like 12.50. Add --json to any command for the raw answer.\n\
Add --test to use test mode: pretend money that never mixes with real money.\n\n\
Docs: https://payments.teamofsilicons.com/docs   Code: https://github.com/teamofsilicons/silicon-payments\n\
Rust package: silicon-payments-client (this CLI has nothing the package doesn't)."
)]
struct Args {
    /// Where the session is kept: {home}/.payments/. Defaults to SILICON_HOME, then `config home`, then ~.
    #[arg(long, global = true, env = "SILICON_HOME")]
    home: Option<PathBuf>,
    /// The Silicon Payments server. Kept with `config payments-backend-url`.
    #[arg(long, global = true, value_name = "URL", env = "SILICON_PAYMENTS_BACKEND_URL")]
    payments_backend_url: Option<String>,
    /// Print the raw JSON answer.
    #[arg(long, global = true)]
    json: bool,
    /// Use test mode (pretend money) for this command. Make it the default with `config mode test`.
    #[arg(long, global = true)]
    test: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// The app id, the server, and where the session is kept. No secrets.
    Accounts,
    /// Sign in with a single-use token from Silicon Accounts, or see who is signed in.
    ///
    /// Get the token with `silicon-accounts login --app silicon-payments`. It works once and for 2 minutes.
    Login {
        /// The single-use token. Prefer --slt-stdin so it isn't in your shell history.
        #[arg(long)]
        slt: Option<String>,
        /// Read the single-use token from stdin.
        #[arg(long)]
        slt_stdin: bool,
        #[command(subcommand)]
        action: Option<LoginAction>,
    },
    /// Sign out and forget the session.
    Logout,
    /// Settings: where the session lives, which server, and the default mode.
    #[command(subcommand)]
    Config(Config),
    /// Report a bug to Team of Silicons. Add --pr if you also patched it.
    Report {
        /// What went wrong, what you expected, and how to see it again.
        message: String,
        /// A pull request that fixes it.
        #[arg(long)]
        pr: Option<String>,
    },
    /// The bundled docs. `docs` lists the pages; `docs budgets` prints one.
    Docs { topic: Option<String> },

    /// A Carbon's or org's Silicon Balance, or a Silicon's budget. Often followed by `history` or `add-money`.
    Balance,
    /// Everything that happened to the balance, newest first. Nothing in it is ever edited or deleted.
    History {
        #[arg(long, default_value_t = 30)]
        limit: u32,
        /// Continue after this entry id.
        #[arg(long)]
        before: Option<String>,
    },
    /// What adding an amount costs in your currency, with tax. See also `add-money`.
    Quote {
        amount: String,
        /// Where you pay from: two letters, like IN or US. It decides the currency and the tax.
        #[arg(long)]
        country: String,
    },
    /// Start adding money. Money needs a bank or a card, so this gives a link to finish in a browser.
    ///
    /// Only Carbons add money. A Silicon asks with `requests money`.
    AddMoney {
        amount: String,
        #[arg(long)]
        country: Option<String>,
        /// Add what a checkout is missing and pay it in the same step.
        #[arg(long)]
        checkout: Option<String>,
    },
    /// Top-ups: money added to the balance.
    #[command(subcommand)]
    Topups(Topups),
    /// A fixed amount added every month. It never adds money because the balance is low.
    #[command(subcommand)]
    AutoTopup(AutoTopup),
    /// Budgets for Silicons (and for an org's members): give, change, pause, take back, pass.
    #[command(subcommand)]
    Budgets(Budgets),
    /// Requests from Silicons to their custodian: ask for money, or for something to be bought.
    #[command(subcommand)]
    Requests(Requests),
    /// Look at a checkout before paying: what it is, who sells it, and whether you can cover it.
    Checkout { id: String },
    /// Pay a checkout from your balance, or as a Silicon from your budget.
    ///
    /// For a subscription this agrees to its price every period until cancelled.
    /// If it fails it says exactly why: not enough budget, not enough balance, the budget is paused,
    /// the payment is over its limit, or the app isn't allowed. A payment above your approval limit becomes a request.
    Pay { checkout: String },
    /// Payments you made, with receipts.
    #[command(subcommand)]
    Payments(Payments),
    /// Your subscriptions. Renewals come from the balance (a Silicon's from its budget).
    #[command(subcommand)]
    Subscriptions(Subscriptions),
    /// For an org's owners and admins: members, spending, GSTIN, and money given to apps.
    #[command(subcommand)]
    Org(Org),

    /// For app authors: whether the app can sell, its fees, and how its checkout looks.
    Seller {
        app: String,
        #[command(subcommand)]
        action: Option<SellerAction>,
    },
    /// For app authors: what the app sells. Prices never change; make a new product instead.
    Products {
        app: String,
        #[command(subcommand)]
        action: Products,
    },
    /// For app authors: checkouts. Make one per purchase and send the buyer to it.
    Checkouts {
        app: String,
        #[command(subcommand)]
        action: Checkouts,
    },
    /// For app authors: sales, their cost breakdown, refunds, customers and analytics.
    Sales {
        app: String,
        #[command(subcommand)]
        action: Sales,
    },
    /// For app authors: who is subscribed, and ending a subscription.
    Subscribers {
        app: String,
        #[command(subcommand)]
        action: Subscribers,
    },
    /// For app authors: what the app earned: pending (3 day hold), available and paid out.
    Earnings { app: String },
    /// For app authors: payouts. From $50 available; an admin pays them by hand.
    Payouts {
        app: String,
        #[command(subcommand)]
        action: Payouts,
    },
    /// For app authors: the webhook Silicon Payments calls when something happens.
    Webhooks {
        app: String,
        #[command(subcommand)]
        action: Webhooks,
    },
    /// For app authors: money orgs gave the app to use for their members.
    OrgFunds {
        app: String,
        #[command(subcommand)]
        action: OrgFunds,
    },
}
#[derive(Subcommand)]
enum LoginAction {
    /// Whether this home is signed in, and as which Carbon or Silicon.
    Status,
}
#[derive(Subcommand)]
enum Config {
    /// Show or set the home: the session is kept in {home}/.payments/. SILICON_HOME wins over this.
    Home { location: Option<PathBuf> },
    /// Show or set the server.
    PaymentsBackendUrl {
        #[arg(value_name = "URL")]
        address: Option<String>,
    },
    /// Show or set the default mode: live or test.
    Mode { mode: Option<String> },
    /// Everything that is set.
    Show,
}
#[derive(Subcommand)]
enum Topups {
    List,
    /// Ask whether a top-up was paid, and add the money if it was. Safe to repeat.
    Check { id: String },
}
#[derive(Subcommand)]
enum AutoTopup {
    Show,
    /// Set the monthly amount. The first time it has to be approved once in a browser.
    Set {
        amount: String,
        #[arg(long)]
        country: Option<String>,
    },
    Stop,
}
#[derive(ClapArgs)]
struct BudgetOptions {
    /// Move the money out of the spendable balance so it waits for them. Default: shared, only a limit.
    #[arg(long)]
    set_aside: bool,
    /// Back to a shared budget.
    #[arg(long, conflicts_with = "set_aside")]
    shared: bool,
    /// Fill it again every month. Nothing carries over.
    #[arg(long)]
    monthly: bool,
    /// Once, not every month.
    #[arg(long, conflicts_with = "monthly")]
    once: bool,
    /// The most one payment may be. `none` removes it.
    #[arg(long)]
    max_payment: Option<String>,
    /// Payments above this become a request to approve. `none` removes it.
    #[arg(long)]
    approval_above: Option<String>,
    /// Orgs only: the budget works only in these apps (comma separated).
    #[arg(long, value_delimiter = ',')]
    only: Vec<String>,
    /// Orgs only: the budget works everywhere except these apps.
    #[arg(long, value_delimiter = ',', conflicts_with = "only")]
    except: Vec<String>,
}
#[derive(Subcommand)]
enum Budgets {
    /// Every budget you gave, and who has none yet.
    List,
    /// Give a budget, or change one. HOLDER is si:name (or a member of your org).
    ///
    /// Example: budgets give si:nova 50 --monthly --approval-above 10
    Give {
        holder: String,
        /// The whole budget in dollars. Omit to change only the options.
        amount: Option<String>,
        #[command(flatten)]
        options: BudgetOptions,
    },
    /// Stop a budget from spending without changing it.
    Pause { holder: String },
    Resume { holder: String },
    /// Return what is left of a set aside budget to the spendable balance.
    TakeBack { holder: String },
    /// Remove a budget. Set aside money returns to the balance.
    Remove { holder: String },
    /// As a Silicon: pass some of your budget to another Silicon of your custodian. Off unless they allow it.
    Pass { to: String, amount: String },
    /// Limits for every Silicon of this balance, and whether they may pass budget to each other.
    Limits {
        #[arg(long)]
        max_payment: Option<String>,
        #[arg(long)]
        approval_above: Option<String>,
        #[arg(long)]
        allow_passing: Option<bool>,
    },
}
#[derive(Subcommand)]
enum Requests {
    /// Requests you made, or as a custodian the requests waiting for you.
    List {
        /// open, approved, declined or closed
        #[arg(long)]
        status: Option<String>,
    },
    /// As a Silicon: ask for money. Unanswered requests close after 2 weeks.
    Money {
        amount: String,
        #[arg(long)]
        note: Option<String>,
    },
    /// As a Silicon: ask for a checkout to be paid.
    Payment {
        checkout: String,
        #[arg(long)]
        note: Option<String>,
    },
    /// As a Silicon: ask for a subscription checkout to be paid.
    Subscription {
        checkout: String,
        #[arg(long)]
        note: Option<String>,
    },
    /// As a custodian: answer. buy = pay it from your balance; give = give the money as budget;
    /// approve = let it be paid from their budget; decline.
    Answer {
        id: String,
        /// buy, give, approve or decline
        answer: String,
        #[arg(long)]
        note: Option<String>,
        /// With give: a different amount than was asked for.
        #[arg(long)]
        amount: Option<String>,
        /// With give: set the money aside for them.
        #[arg(long)]
        set_aside: bool,
    },
}
#[derive(Subcommand)]
enum Payments {
    List,
    /// One payment with its receipt.
    Show { id: String },
}
#[derive(Subcommand)]
enum Subscriptions {
    List,
    /// It stays active until the end of the period already paid for, then ends. No refund, no further charge.
    Cancel { id: String },
}
#[derive(Subcommand)]
enum Org {
    Members,
    /// What every member spent, by member, by app and by day.
    Spending {
        #[arg(long, default_value_t = 30)]
        days: u32,
    },
    /// Save the org's GSTIN so it shows on invoices.
    Gstin { gstin: String },
    /// Give an app money to use for the org's members.
    Fund { app: String, amount: String },
    /// Take back what an app hasn't used.
    TakeBack { app: String },
}
#[derive(Subcommand)]
enum SellerAction {
    /// Ask Team of Silicons to let this app take real payments. Test mode works meanwhile.
    Request {
        /// What the app sells.
        #[arg(long)]
        sells: String,
    },
    /// Accept the seller agreement, once the app is approved.
    Agree,
    /// Change the checkout's text, logo, button label or colours. FILE is JSON.
    Style { file: PathBuf },
}
#[derive(Subcommand)]
enum Products {
    List,
    /// Example: products my-app create --name "Pro plan" --price 10 --monthly
    Create {
        #[arg(long)]
        name: String,
        #[arg(long)]
        price: String,
        #[arg(long)]
        description: Option<String>,
        /// A subscription renewed every month.
        #[arg(long)]
        monthly: bool,
        /// A subscription renewed every year.
        #[arg(long, conflicts_with = "monthly")]
        yearly: bool,
    },
    /// Rename it or stop selling it. The price never changes.
    Update {
        id: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        description: Option<String>,
        #[arg(long)]
        active: Option<bool>,
    },
}
#[derive(Subcommand)]
enum Checkouts {
    List,
    /// Make a checkout for a product, or for a one time amount with --name and --price.
    Create {
        #[arg(long)]
        product: Option<String>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        price: Option<String>,
        /// Only this Carbon or Silicon can pay it.
        #[arg(long)]
        customer: Option<String>,
        #[arg(long)]
        success_url: Option<String>,
        #[arg(long)]
        cancel_url: Option<String>,
        /// Your own key=value notes; they come back on the payment and in webhooks.
        #[arg(long, value_parser = key_value)]
        metadata: Vec<(String, String)>,
    },
    Show { id: String },
}
#[derive(Subcommand)]
enum Sales {
    List {
        #[arg(long)]
        customer: Option<String>,
    },
    /// One sale with its cost breakdown: paid, fee, earned, refunded, and when it can be paid out.
    Show { id: String },
    /// Refund a sale, or part of it with --amount. The buyer has it back at once; you get that share of the fee back.
    Refund {
        id: String,
        #[arg(long)]
        amount: Option<String>,
        #[arg(long)]
        reason: String,
    },
    Refunds,
    Customers,
    Customer { account: String },
    /// Gross, fees, refunds, net, by day, country, product and kind of buyer, conversion, and subscriptions.
    Analytics {
        #[arg(long, default_value_t = 30)]
        days: u32,
    },
}
#[derive(Subcommand)]
enum Subscribers {
    List {
        /// active, past_due or cancelled
        #[arg(long)]
        status: Option<String>,
    },
    /// End a subscription at the end of its paid period, or with --now at once.
    End {
        id: String,
        #[arg(long)]
        now: bool,
        #[arg(long)]
        reason: String,
    },
}
#[derive(Subcommand)]
enum Payouts {
    List,
    /// What a payout would be now, in which currency, and what sending it costs.
    Quote {
        #[arg(long)]
        country: Option<String>,
    },
    /// Ask for everything available. The first time add --details FILE (JSON: legal_name, country, bank, tax).
    Request {
        #[arg(long)]
        details: Option<PathBuf>,
        /// Outside India: the cost from `payouts quote`, to confirm you saw it.
        #[arg(long)]
        confirm_cost: Option<String>,
    },
    /// The saved payout details, masked.
    Details,
    /// Change the payout details. This holds payouts for 48 hours and tells every author.
    SetDetails { file: PathBuf },
}
#[derive(Subcommand)]
enum Webhooks {
    Show,
    /// Set the URL. The secret is shown once; --rotate makes a new one.
    Set {
        #[arg(value_name = "URL")]
        endpoint: String,
        #[arg(long)]
        rotate: bool,
    },
    Remove,
    /// Send a ping event.
    Test,
    /// What was sent, and whether your server took it.
    Deliveries,
    Replay { id: String },
}
#[derive(Subcommand)]
enum OrgFunds {
    List,
    /// Charge an org's fund for something one of its members used.
    Charge {
        org: String,
        amount: String,
        #[arg(long)]
        description: String,
        #[arg(long)]
        member: Option<String>,
    },
}

fn key_value(s: &str) -> Result<(String, String), String> {
    s.split_once('=').map(|(k, v)| (k.to_owned(), v.to_owned())).ok_or_else(|| format!("'{s}' is not key=value"))
}
fn fail(code: &str, message: impl Into<String>, hint: &str) -> Error {
    Error { status: 0, code: code.into(), message: message.into(), hint: (!hint.is_empty()).then(|| hint.to_owned()), data: Value::Null }
}
/// Dollars as typed (`12`, `12.5`, `$12.50`) into whole cents. Never through a float.
fn cents(amount: &str) -> Result<i64, Error> {
    let bad = || fail("invalid_amount", format!("'{amount}' is not an amount of dollars."), "Write it like 12 or 12.50. There are no fractions of a cent.");
    let text = amount.trim().trim_start_matches('$').replace(',', "");
    let (whole, part) = text.split_once('.').unwrap_or((&text, ""));
    if whole.is_empty() || part.len() > 2 || !whole.chars().chain(part.chars()).all(|c| c.is_ascii_digit()) {
        return Err(bad());
    }
    let whole: i64 = whole.parse().map_err(|_| bad())?;
    let part: i64 = format!("{part:0<2}").parse().map_err(|_| bad())?;
    whole.checked_mul(100).and_then(|c| c.checked_add(part)).ok_or_else(bad)
}
/// A limit: an amount, or `none` to remove it.
fn limit(text: &Option<String>) -> Result<Option<Value>, Error> {
    Ok(match text.as_deref() {
        None => None,
        Some("none") => Some(Value::Null),
        Some(amount) => Some(json!(cents(amount)?)),
    })
}
fn dollars(cents: i64) -> String {
    format!("{}${}.{:02}", if cents < 0 { "-" } else { "" }, cents.abs() / 100, cents.abs() % 100)
}
fn read_json(path: &Path) -> Result<Value, Error> {
    let text = std::fs::read_to_string(path).map_err(|e| fail("file_unreadable", format!("{} could not be read: {e}.", path.display()), ""))?;
    serde_json::from_str(&text).map_err(|e| fail("invalid_json", format!("{} is not JSON: {e}.", path.display()), ""))
}
fn write_private(path: &Path, value: &Value) -> Result<(), Error> {
    let io = |e: std::io::Error| fail("store_unwritable", format!("{} could not be written: {e}.", path.display()), "Check the folder's permissions, or choose another with `silicon-payments config home`.");
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(io)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(io)?;
        }
    }
    std::fs::write(path, serde_json::to_vec_pretty(value).unwrap_or_default()).map_err(io)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(io)?;
    }
    Ok(())
}
fn stored(path: &Path) -> Value {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| json!({}))
}
fn must_be_directory(path: &Path) -> Result<(), Error> {
    if path.is_dir() { Ok(()) } else { Err(fail("not_a_directory", format!("{}: not a directory", path.display()), "Give a folder that exists.")) }
}
/// Where `config home` is remembered: beside nothing else, in the default home, so it can be found before the home is known.
fn pointer() -> Option<PathBuf> {
    std::env::home_dir().map(|h| h.join(".payments").join("home"))
}
fn home_of(args: &Args) -> Result<PathBuf, Error> {
    let home = match &args.home {
        Some(home) => home.clone(),
        None => pointer()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|s| PathBuf::from(s.trim()))
            .or_else(std::env::home_dir)
            .ok_or_else(|| fail("no_home", "No home directory could be found.", "Set SILICON_HOME or pass --home."))?,
    };
    must_be_directory(&home)?;
    Ok(home)
}

/// The saved setting for the server, in config.json.
const BACKEND_SETTING: &str = "payments-backend-url";

#[tokio::main]
async fn main() {
    let args = Args::parse();
    let as_json = args.json;
    match run(args).await {
        Ok(Some(value)) => println!("{}", serde_json::to_string_pretty(&value).unwrap_or_default()),
        Ok(None) => {}
        Err(e) => {
            if as_json {
                eprintln!("{}", json!({"error":{"code":e.code,"message":e.message,"hint":e.hint,"data":e.data}}));
            } else {
                eprintln!("error: {e}");
            }
            std::process::exit(1);
        }
    }
}

/// Runs one command. `Some(value)` is printed as JSON; `None` means the command already printed for people.
async fn run(args: Args) -> Result<Option<Value>, Error> {
    if let Command::Docs { topic } = &args.command {
        return docs(topic.as_deref());
    }
    let home = home_of(&args)?;
    let dir = home.join(".payments");
    let (config_path, session_path) = (dir.join("config.json"), dir.join("session.json"));
    let mut config = stored(&config_path);
    let url = args.payments_backend_url.clone().filter(|u| !u.trim().is_empty()).or(config[BACKEND_SETTING].as_str().map(str::to_owned))
        .unwrap_or_else(|| BACKEND_URL.to_owned()).trim_end_matches('/').to_owned();
    let mode = if args.test { "test" } else { config["mode"].as_str().unwrap_or("live") }.to_owned();
    let mode = mode.as_str();
    let session = stored(&session_path);
    let token = session["session_token"].as_str().filter(|_| session["url"] == url.as_str());
    let base = Client::new(&url)?;

    match &args.command {
        Command::Accounts => {
            let who = match token {
                Some(t) => base.session(t).me().await.ok().map(|me| me["account"].clone()),
                None => None,
            };
            // Another server says itself where its pages are.
            let docs = if url == BACKEND_URL { json!(format!("{PAGES_URL}/docs")) } else { base.meta().await.map(|m| m["docs_url"].clone()).unwrap_or_default() };
            return Ok(Some(json!({"app_id":APP_ID,"url":url,"home":home,"store":dir,"mode":mode,"authenticated":who.is_some(),"account":who,
                "docs":docs,"package":"silicon-payments-client","repository":"https://github.com/teamofsilicons/silicon-payments"})));
        }
        Command::Config(action) => {
            let mut set = |key: &str, value: Value| -> Result<Option<Value>, Error> {
                config[key] = value;
                write_private(&config_path, &config)?;
                Ok(Some(config.clone()))
            };
            return match action {
                Config::Home { location: None } => Ok(Some(json!({"home":home,"store":dir,"from": if args.home.is_some() { "--home or SILICON_HOME" } else { "config or default" }}))),
                Config::Home { location: Some(location) } => {
                    must_be_directory(location)?;
                    let full = location.canonicalize().map_err(|e| fail("not_a_directory", format!("{}: {e}", location.display()), ""))?;
                    let at = pointer().ok_or_else(|| fail("no_home", "No default home directory to remember this in.", "Set SILICON_HOME instead."))?;
                    if let Some(parent) = at.parent() {
                        std::fs::create_dir_all(parent).map_err(|e| fail("store_unwritable", format!("{}: {e}", parent.display()), ""))?;
                    }
                    std::fs::write(&at, full.display().to_string()).map_err(|e| fail("store_unwritable", format!("{}: {e}", at.display()), ""))?;
                    Ok(Some(json!({"home":full,"store":full.join(".payments"),"note":"SILICON_HOME, when set, wins over this. Sign in again in the new home."})))
                }
                Config::PaymentsBackendUrl { address: None } => Ok(Some(json!({BACKEND_SETTING:url}))),
                Config::PaymentsBackendUrl { address: Some(new) } => {
                    Client::new(new)?;
                    set(BACKEND_SETTING, json!(new.trim_end_matches('/')))
                }
                Config::Mode { mode: None } => Ok(Some(json!({"mode":mode}))),
                Config::Mode { mode: Some(new) } if matches!(new.as_str(), "live" | "test") => set("mode", json!(new)),
                Config::Mode { mode: Some(other) } => Err(fail("invalid_mode", format!("'{other}' is not a mode."), "Use live or test.")),
                Config::Show => Ok(Some(json!({"home":home,"store":dir,BACKEND_SETTING:url,"mode":mode}))),
            };
        }
        Command::Login { action: Some(LoginAction::Status), .. } => {
            return Ok(Some(match token {
                None => json!({"authenticated":false,"app_id":APP_ID,"url":url,"hint":"Sign in with `silicon-payments login --slt TOKEN`. Get TOKEN from `silicon-accounts login --app silicon-payments`."}),
                Some(t) => match base.session(t).me().await {
                    Ok(me) => json!({"authenticated":true,"app_id":APP_ID,"url":url,"account":me["account"],"kind":me["kind"],"custodian":me["custodian"],"org":me["org"]}),
                    Err(e) if e.status == 401 => json!({"authenticated":false,"app_id":APP_ID,"url":url,"hint":"The session has ended. Sign in again."}),
                    Err(e) => return Err(e),
                },
            }));
        }
        Command::Login { slt, slt_stdin, .. } => {
            let slt = match (slt, slt_stdin) {
                (Some(slt), false) => slt.clone(),
                (None, true) => {
                    let mut line = String::new();
                    std::io::stdin().read_line(&mut line).map_err(|e| fail("stdin_unreadable", format!("The token could not be read from stdin: {e}."), ""))?;
                    line
                }
                _ => return Err(fail("slt_required", "Give the single-use token with --slt TOKEN, or pipe it with --slt-stdin.", "Get one with `silicon-accounts login --app silicon-payments`. It works once and for 2 minutes.")),
            };
            let signed = base.login(slt.trim()).await?;
            write_private(&session_path, &json!({"url":url,"session_token":signed["session_token"]}))?;
            return Ok(Some(json!({"authenticated":true,"account":signed["account"]})));
        }
        _ => {}
    }
    let token = token.ok_or_else(|| fail("sign_in_required", format!("This home ({}) is not signed in to {url}.", home.display()),
        "Run `silicon-payments login --slt TOKEN`. Get TOKEN from `silicon-accounts login --app silicon-payments`."))?;
    let me = base.session(token);
    let human = !args.json;

    let answer = match &args.command {
        Command::Accounts | Command::Config(_) | Command::Login { .. } | Command::Docs { .. } => unreachable!("handled above"),
        Command::Logout => {
            let out = me.logout().await;
            let _ = std::fs::remove_file(&session_path);
            out.or_else(|e| if e.status == 401 { Ok(json!({"signed_out":true})) } else { Err(e) })?
        }
        Command::Report { message, pr } => me.report(message, pr.as_deref()).await?,
        Command::Balance => {
            let b = me.balance(mode).await?;
            if human {
                let n = |k: &str| b[k].as_i64().unwrap_or(0);
                if b["view"] == "budget" {
                    println!("You can spend {} ({mode}).", dollars(n("spendable_cents")));
                    match b["budget"].as_object() {
                        Some(budget) => println!("Budget: {} {}{}, {} left. Paid from {}.", dollars(budget["amount_cents"].as_i64().unwrap_or(0)), budget["kind"].as_str().unwrap_or(""),
                            if budget["cadence"] == "monthly" { ", every month" } else { "" }, dollars(n("budget_left_cents")),
                            b["pays_from"]["custodian"].as_str().or(b["pays_from"]["name"].as_str()).unwrap_or("your custodian")),
                        None => println!("You have no budget yet. Ask for one: silicon-payments requests money 20 --note \"what it is for\""),
                    }
                } else {
                    println!("Silicon Balance: {} to spend ({mode}).", dollars(n("spendable_cents")));
                    for s in b["set_aside"].as_array().into_iter().flatten() {
                        println!("  {} set aside for {}", dollars(s["cents"].as_i64().unwrap_or(0)), s["holder_id"].as_str().unwrap_or("?"));
                    }
                    for f in b["app_funds"].as_array().into_iter().flatten() {
                        println!("  {} given to {}", dollars(f["cents"].as_i64().unwrap_or(0)), f["app_id"].as_str().unwrap_or("?"));
                    }
                    if n("total_cents") != n("spendable_cents") {
                        println!("  {} in all", dollars(n("total_cents")));
                    }
                }
                return Ok(None);
            }
            b
        }
        Command::History { limit, before } => {
            let h = me.history(mode, *limit, before.as_deref()).await?;
            if human {
                for e in h["items"].as_array().into_iter().flatten() {
                    let c = e["cents"].as_i64().unwrap_or(0);
                    println!("{:>6}  {:>10}  {}", e["id"], if c == 0 { String::new() } else { dollars(c) }, e["summary"].as_str().unwrap_or(""));
                }
                return Ok(None);
            }
            h
        }
        Command::Quote { amount, country } => me.quote(cents(amount)?, country).await?,
        Command::AddMoney { amount, country, checkout } => {
            let t = me.add_money(&json!({"cents":cents(amount)?,"country":country,"checkout_id":checkout,"mode":mode})).await?;
            // Test mode is pretend money: nothing to pay, so it is added at once.
            let t = if mode == "test" && t["paid"] != true { me.check_topup(t["topup"]["id"].as_str().unwrap_or_default()).await? } else { t };
            if human && t["paid"] != true {
                println!("Finish adding {} in a browser ({} to pay, tax {}):", dollars(t["topup"]["cents"].as_i64().unwrap_or(0)), t["you_pay"].as_str().unwrap_or("?"), t["tax"].as_str().unwrap_or("0"));
                println!("  {}", t["finish_url"].as_str().unwrap_or(""));
                println!("Then: silicon-payments topups check {}", t["topup"]["id"].as_str().unwrap_or(""));
                return Ok(None);
            }
            t
        }
        Command::Topups(Topups::List) => me.topups(mode).await?,
        Command::Topups(Topups::Check { id }) => me.check_topup(id).await?,
        Command::AutoTopup(AutoTopup::Show) => me.auto_topup().await?,
        Command::AutoTopup(AutoTopup::Set { amount, country }) => me.set_auto_topup(&json!({"cents":cents(amount)?,"country":country})).await?,
        Command::AutoTopup(AutoTopup::Stop) => me.stop_auto_topup().await?,
        Command::Budgets(action) => match action {
            Budgets::List => {
                let b = me.budgets(mode).await?;
                if human {
                    for x in b["items"].as_array().into_iter().flatten() {
                        println!("{:<28} {:>10} left of {:>10}  {}{}{}", x["holder_id"].as_str().unwrap_or("?"), dollars(x["left_cents"].as_i64().unwrap_or(0)), dollars(x["amount_cents"].as_i64().unwrap_or(0)),
                            x["kind"].as_str().unwrap_or(""), if x["cadence"] == "monthly" { ", every month" } else { "" }, if x["status"] == "active" { String::new() } else { format!(" ({})", x["status"].as_str().unwrap_or("")) });
                    }
                    for x in b["without_budget"].as_array().into_iter().flatten() {
                        println!("{:<28} no budget", x["holder_id"].as_str().unwrap_or("?"));
                    }
                    return Ok(None);
                }
                b
            }
            Budgets::Give { holder, amount, options } => {
                let mut body = json!({"mode":mode});
                if let Some(amount) = amount {
                    body["cents"] = json!(cents(amount)?);
                }
                if options.set_aside || options.shared {
                    body["kind"] = json!(if options.set_aside { "set_aside" } else { "shared" });
                }
                if options.monthly || options.once {
                    body["cadence"] = json!(if options.monthly { "monthly" } else { "once" });
                }
                if let Some(v) = limit(&options.max_payment)? {
                    body["max_payment_cents"] = v;
                }
                if let Some(v) = limit(&options.approval_above)? {
                    body["approval_above_cents"] = v;
                }
                if !options.only.is_empty() {
                    body["scope"] = json!("only");
                    body["scope_apps"] = json!(options.only);
                } else if !options.except.is_empty() {
                    body["scope"] = json!("except");
                    body["scope_apps"] = json!(options.except);
                }
                me.set_budget(holder, &body).await?
            }
            Budgets::Pause { holder } => me.budget_action(holder, "pause", mode).await?,
            Budgets::Resume { holder } => me.budget_action(holder, "resume", mode).await?,
            Budgets::TakeBack { holder } => me.budget_action(holder, "take-back", mode).await?,
            Budgets::Remove { holder } => me.budget_action(holder, "remove", mode).await?,
            Budgets::Pass { to, amount } => me.pass_budget(&json!({"to":to,"cents":cents(amount)?,"mode":mode})).await?,
            Budgets::Limits { max_payment, approval_above, allow_passing } => {
                let mut body = json!({"mode":mode});
                if let Some(v) = limit(max_payment)? {
                    body["max_payment_cents"] = v;
                }
                if let Some(v) = limit(approval_above)? {
                    body["approval_above_cents"] = v;
                }
                if let Some(v) = allow_passing {
                    body["allow_passing"] = json!(v);
                }
                me.set_limits(&body).await?
            }
        },
        Command::Requests(action) => match action {
            Requests::List { status } => me.requests(mode, status.as_deref()).await?,
            Requests::Money { amount, note } => me.request(&json!({"kind":"money","cents":cents(amount)?,"note":note,"mode":mode})).await?,
            Requests::Payment { checkout, note } => me.request(&json!({"kind":"payment","checkout_id":checkout,"note":note})).await?,
            Requests::Subscription { checkout, note } => me.request(&json!({"kind":"subscription","checkout_id":checkout,"note":note})).await?,
            Requests::Answer { id, answer, note, amount, set_aside } => {
                let mut body = json!({"answer":answer,"note":note});
                if let Some(amount) = amount {
                    body["cents"] = json!(cents(amount)?);
                }
                if *set_aside {
                    body["kind"] = json!("set_aside");
                }
                me.answer_request(id, &body).await?
            }
        },
        Command::Checkout { id } => me.checkout(id).await?,
        Command::Pay { checkout } => {
            let done = me.pay(checkout).await?;
            if human {
                if done["needs_approval"] == true {
                    println!("{}", done["message"].as_str().unwrap_or("This payment needs your custodian's approval. It was sent as a request."));
                    println!("Request {}. See it with: silicon-payments requests list", done["request"]["id"].as_str().unwrap_or(""));
                } else {
                    let p = &done["payment"];
                    println!("Paid {} for {} ({}). Payment {}.", dollars(p["cents"].as_i64().unwrap_or(0)), p["description"].as_str().unwrap_or(""), p["app_id"].as_str().unwrap_or(""), p["id"].as_str().unwrap_or(""));
                    if let Some(sub) = done["subscription"]["id"].as_str() {
                        println!("Subscription {sub}: renews every {} until cancelled (silicon-payments subscriptions cancel {sub}).", done["subscription"]["period"].as_str().unwrap_or("period"));
                    }
                    match done["budget_left_cents"].as_i64() {
                        Some(left) => println!("{} left of your budget.", dollars(left)),
                        None => println!("{} left in the balance.", dollars(done["balance_cents"].as_i64().unwrap_or(0))),
                    }
                    println!("Sold by Team of Silicons. Paid with your Silicon Balance.");
                }
                return Ok(None);
            }
            done
        }
        Command::Payments(Payments::List) => me.payments(mode).await?,
        Command::Payments(Payments::Show { id }) => me.payment(id).await?,
        Command::Subscriptions(Subscriptions::List) => me.subscriptions(mode).await?,
        Command::Subscriptions(Subscriptions::Cancel { id }) => me.cancel_subscription(id).await?,
        Command::Org(action) => match action {
            Org::Members => me.org_members().await?,
            Org::Spending { days } => me.org_spending(mode, *days).await?,
            Org::Gstin { gstin } => me.set_gstin(gstin).await?,
            Org::Fund { app, amount } => me.fund_app(&json!({"app_id":app,"cents":cents(amount)?,"mode":mode})).await?,
            Org::TakeBack { app } => me.take_back_app_fund(app, mode).await?,
        },
        Command::Seller { app, action } => match action {
            None => me.seller(app, mode).await?,
            Some(SellerAction::Request { sells }) => me.request_selling(app, &json!({"sells":sells})).await?,
            Some(SellerAction::Agree) => me.accept_agreement(app).await?,
            Some(SellerAction::Style { file }) => me.set_checkout_style(app, &read_json(file)?).await?,
        },
        Command::Products { app, action } => match action {
            Products::List => me.products(app, mode).await?,
            Products::Create { name, price, description, monthly, yearly } => {
                let mut body = json!({"name":name,"cents":cents(price)?,"description":description,"mode":mode});
                if *monthly || *yearly {
                    body["kind"] = json!("subscription");
                    body["period"] = json!(if *monthly { "month" } else { "year" });
                }
                me.create_product(app, &body).await?
            }
            Products::Update { id, name, description, active } => me.update_product(app, id, &json!({"name":name,"description":description,"active":active})).await?,
        },
        Command::Checkouts { app, action } => match action {
            Checkouts::List => me.checkouts(app, mode).await?,
            Checkouts::Create { product, name, price, customer, success_url, cancel_url, metadata } => {
                let mut body = json!({"mode":mode,"product_id":product,"name":name,"customer":customer,"success_url":success_url,"cancel_url":cancel_url,
                    "metadata":metadata.iter().map(|(k, v)| (k.clone(), json!(v))).collect::<serde_json::Map<String, Value>>()});
                if let Some(price) = price {
                    body["cents"] = json!(cents(price)?);
                }
                let c = me.create_checkout(app, &body).await?;
                if human {
                    println!("Checkout {} for {}: {}", c["checkout"]["id"].as_str().unwrap_or(""), dollars(c["checkout"]["cents"].as_i64().unwrap_or(0)), c["checkout"]["name"].as_str().unwrap_or(""));
                    println!("  For Carbons:  {}", c["url"].as_str().unwrap_or(""));
                    println!("  For Silicons: {}", c["for_silicons"].as_str().unwrap_or(""));
                    return Ok(None);
                }
                c
            }
            Checkouts::Show { id } => me.seller_checkout(app, id).await?,
        },
        Command::Sales { app, action } => match action {
            Sales::List { customer } => me.sales(app, mode, customer.as_deref()).await?,
            Sales::Show { id } => {
                let s = me.sale(app, id).await?;
                if human {
                    for line in s["breakdown"].as_array().into_iter().flatten().filter(|l| l["hidden"] != true || l["cents"] != 0) {
                        println!("{:>10}  {}", dollars(line["cents"].as_i64().unwrap_or(0)), line["label"].as_str().unwrap_or(""));
                    }
                    println!("{}", s["hold"]["note"].as_str().unwrap_or(""));
                    return Ok(None);
                }
                s
            }
            Sales::Refund { id, amount, reason } => {
                let mut body = json!({"reason":reason});
                if let Some(amount) = amount {
                    body["cents"] = json!(cents(amount)?);
                }
                me.refund(app, id, &body).await?
            }
            Sales::Refunds => me.refunds(app, mode).await?,
            Sales::Customers => me.customers(app, mode).await?,
            Sales::Customer { account } => me.customer(app, account, mode).await?,
            Sales::Analytics { days } => me.analytics(app, mode, *days).await?,
        },
        Command::Subscribers { app, action } => match action {
            Subscribers::List { status } => me.subscribers(app, mode, status.as_deref()).await?,
            Subscribers::End { id, now, reason } => me.end_subscription(app, id, &json!({"immediately":now,"reason":reason})).await?,
        },
        Command::Earnings { app } => me.earnings(app, mode).await?,
        Command::Payouts { app, action } => match action {
            Payouts::List => me.payouts(app).await?,
            Payouts::Quote { country } => me.payout_quote(app, country.as_deref()).await?,
            Payouts::Request { details, confirm_cost } => {
                let mut body = match details {
                    Some(file) => read_json(file)?,
                    None => json!({}),
                };
                if let Some(cost) = confirm_cost {
                    body["confirm_cost_cents"] = json!(cents(cost)?);
                }
                me.request_payout(app, &body).await?
            }
            Payouts::Details => me.payout_details(app).await?,
            Payouts::SetDetails { file } => me.set_payout_details(app, &read_json(file)?).await?,
        },
        Command::Webhooks { app, action } => match action {
            Webhooks::Show => me.webhook(app, mode).await?,
            Webhooks::Set { endpoint, rotate } => me.set_webhook(app, &json!({"url":endpoint,"rotate":rotate,"mode":mode})).await?,
            Webhooks::Remove => me.remove_webhook(app, mode).await?,
            Webhooks::Test => me.test_webhook(app, mode).await?,
            Webhooks::Deliveries => me.deliveries(app, mode).await?,
            Webhooks::Replay { id } => me.replay_delivery(app, id).await?,
        },
        Command::OrgFunds { app, action } => match action {
            OrgFunds::List => me.org_funds(app, mode).await?,
            OrgFunds::Charge { org, amount, description, member } => me.charge_org_fund(app, org, &json!({"cents":cents(amount)?,"description":description,"member":member,"mode":mode})).await?,
        },
    };
    Ok(Some(answer))
}

fn docs(topic: Option<&str>) -> Result<Option<Value>, Error> {
    match topic {
        None => {
            println!("Bundled docs. Read one with: silicon-payments docs <page>\n");
            for (name, about, _) in DOCS {
                println!("  {name:<14} {about}");
            }
            println!("\nOnline: {PAGES_URL}/docs");
        }
        Some(name) => match DOCS.iter().find(|(n, _, _)| *n == name) {
            Some((_, _, text)) => println!("{text}"),
            None => return Err(fail("no_such_page", format!("There is no docs page '{name}'."), &format!("Pages: {}.", DOCS.iter().map(|d| d.0).collect::<Vec<_>>().join(", ")))),
        },
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_become_whole_cents() {
        assert_eq!(cents("12").unwrap(), 1200);
        assert_eq!(cents("12.5").unwrap(), 1250);
        assert_eq!(cents("$1,234.56").unwrap(), 123456);
        assert_eq!(cents("0.07").unwrap(), 7);
        for bad in ["", "1.234", "-5", "abc", "1.2.3", ".5", "1e3"] {
            assert!(cents(bad).is_err(), "{bad} should be refused");
        }
        assert_eq!(dollars(-1250), "-$12.50");
        assert_eq!(limit(&Some("none".into())).unwrap(), Some(Value::Null));
    }
    #[test]
    fn help_is_a_whole_tree() {
        use clap::CommandFactory;
        Args::command().debug_assert();
    }
}
