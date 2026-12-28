mod admin;
mod api;
mod auth;
mod endpoints;
mod ledger;
mod money;
mod notify;
mod pod;
mod razorpay;
mod seller;
mod worker;
use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, OsRng, rand_core::RngCore},
};
use axum::{
    Json, Router,
    body::Body,
    extract::{MatchedPath, Request, State},
    http::{HeaderMap, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use silicon_accounts_client::{AccountsClient, AppClient};
use sqlx::{Acquire, PgPool, Row};
use std::{
    collections::BTreeMap,
    fs,
    process::Command,
    sync::{Arc, Mutex, OnceLock},
    sync::atomic::{AtomicI64, AtomicU64, Ordering},
    time::Instant,
};

pub const APP_ID: &str = "silicon-payments";
pub type Result<T> = std::result::Result<T, Error>;
pub type Tx<'a> = sqlx::Transaction<'a, sqlx::Postgres>;

#[derive(Clone)]
pub struct App {
    db: PgPool,
    accounts: AccountsClient,
    http: reqwest::Client,
    config: Arc<Config>,
    life: pod::Life,
}
pub struct Config {
    app_secret: String,
    endpoints: endpoints::Endpoints,
    postmark_token: String,
    /// Where emails go. Only a test points it elsewhere (deploy/pods/two-copies.sh).
    postmark_url: String,
    environment: String,
    delivery: String,
    admins: Vec<String>,
    key: Vec<u8>,
    rzp_key_id: String,
    /// Team of Silicons' own GSTIN, printed on the invoice of every top-up paid from India.
    gstin: String,
    /// The company behind Team of Silicons and its registered address, as on its GST certificate.
    legal_name: String,
    address: String,
    rzp_key_secret: String,
    rzp_webhook_secret: String,
    /// Where Razorpay's API is. Only a local test stack points it elsewhere (scripts/razorpay_standin.py).
    rzp_url: String,
    fx_url: String,
}
impl Config {
    pub fn dev(&self) -> bool {
        self.environment == "development"
    }
}

/// Every failure says exactly what went wrong and how to fix it.
#[derive(Debug)]
pub struct Error {
    pub status: u16,
    pub code: String,
    pub message: String,
    pub hint: String,
    pub data: Value,
}
impl Error {
    pub fn new(status: u16, code: &str, message: impl Into<String>) -> Self {
        Self { status, code: code.into(), message: message.into(), hint: String::new(), data: Value::Null }
    }
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = hint.into();
        self
    }
    pub fn data(mut self, data: Value) -> Self {
        self.data = data;
        self
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let mut error = json!({"code":self.code,"message":self.message});
        if !self.hint.is_empty() {
            error["hint"] = json!(self.hint);
        }
        if !self.data.is_null() {
            error["data"] = self.data;
        }
        (StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), Json(json!({"error":error})))
            .into_response()
    }
}
impl From<sqlx::Error> for Error {
    fn from(e: sqlx::Error) -> Self {
        if matches!(e, sqlx::Error::PoolTimedOut) {
            tracing::warn!("Every database connection of this copy was busy for {} seconds", DB_WAIT.as_secs());
            return Self::new(503, "busy", "Silicon Payments is very busy.").hint("Retry in a moment with the same Idempotency-Key.");
        }
        tracing::error!(error=%e,"Database operation failed");
        Self::new(500, "database_error", "The change could not be saved. Please retry.")
    }
}
impl From<silicon_accounts_client::Error> for Error {
    fn from(e: silicon_accounts_client::Error) -> Self {
        if e.is_code("invalid_grant") || e.is_code("invalid_token") {
            Self::new(401, "session_expired", "This sign-in has ended.").hint("Sign in again with Silicon Accounts.")
        } else if e.is_code("not_found") || e.is_code("account_not_found") || e.status() == Some(404) {
            Self::new(404, "account_not_found", "That Carbon or Silicon could not be found.")
        } else {
            tracing::warn!(error=%e,"Silicon Accounts request failed");
            Self::new(503, "accounts_unavailable", "Silicon Accounts could not be reached, so nothing was changed.")
                .hint("Retry in a moment with the same Idempotency-Key.")
        }
    }
}
impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        tracing::warn!(error=%e.without_url(),"Connected service request failed");
        Self::new(503, "service_unavailable", "A connected service could not be reached. Please retry.")
    }
}
pub fn internal() -> Error {
    Error::new(500, "internal_error", "This request could not be completed.")
}
pub fn invalid(message: impl Into<String>) -> Error {
    Error::new(422, "invalid_input", message)
}

/// Development only: lets the acceptance scripts move the clock to reach renewals and holds.
static CLOCK_OFFSET: AtomicI64 = AtomicI64::new(0);
pub fn now() -> i64 {
    chrono::Utc::now().timestamp() + CLOCK_OFFSET.load(Ordering::Relaxed)
}
pub const DAY: i64 = 86_400;
pub fn hash(s: &str) -> String {
    format!("{:x}", Sha256::digest(s))
}
pub fn random() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}
/// Permanent ids: a short prefix and 20 random characters. Never reused.
pub fn new_id(prefix: &str) -> String {
    format!("{prefix}_{}", &uuid::Uuid::new_v4().simple().to_string()[..20])
}
pub fn string<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key].as_str().filter(|s| !s.trim().is_empty()).ok_or_else(|| invalid(format!("{key} is required.")))
}
/// A positive whole number of cents.
pub fn cents(v: &Value, key: &str) -> Result<i64> {
    v[key]
        .as_i64()
        .filter(|c| *c > 0 && *c <= 100_000_000)
        .ok_or_else(|| invalid(format!("{key} must be a whole number of cents between 1 and 100000000.")))
}
/// A field that is yes or no, `None` when it was left out. Anything else is refused: taken for "no", it would look done.
pub fn flag(v: &Value, key: &str) -> Result<Option<bool>> {
    match &v[key] {
        Value::Null => Ok(None),
        Value::Bool(yes) => Ok(Some(*yes)),
        _ => Err(invalid(format!("{key} must be true or false."))),
    }
}
pub fn dollars(cents: i64) -> String {
    let whole = (cents.abs() / 100).to_string();
    let grouped = whole.as_bytes().rchunks(3).rev().map(String::from_utf8_lossy).collect::<Vec<_>>().join(",");
    format!("{}${grouped}.{:02}", if cents < 0 { "-" } else { "" }, cents.abs() % 100)
}

impl App {
    pub fn app(&self) -> AppClient<'_> {
        self.accounts.as_app(APP_ID, &self.config.app_secret)
    }
    pub fn seal(&self, v: &Value) -> Result<String> {
        let mut nonce = [0u8; 12];
        OsRng.fill_bytes(&mut nonce);
        let cipher = Aes256Gcm::new_from_slice(&self.config.key).map_err(|_| internal())?;
        let bytes = cipher.encrypt(&Nonce::from(nonce), v.to_string().as_bytes()).map_err(|_| internal())?;
        Ok(STANDARD.encode([nonce.to_vec(), bytes].concat()))
    }
    /// Whoever writes a new value over a sealed one opens the old one first: a server with the wrong key must never replace it.
    pub fn unseal(&self, s: &str) -> Result<Value> {
        let open = || {
            let b = STANDARD.decode(s).ok()?;
            let (nonce, sealed) = b.split_at_checked(12)?;
            let bytes = Aes256Gcm::new_from_slice(&self.config.key).ok()?.decrypt(&Nonce::from(<[u8; 12]>::try_from(nonce).ok()?), sealed).ok()?;
            serde_json::from_slice(&bytes).ok()
        };
        open().ok_or_else(|| {
            tracing::error!("A saved value can't be opened: it was sealed with another PAYMENTS_ENCRYPTION_KEY");
            Error::new(500, "sealed_with_another_key", "This was saved with another encryption key, so it can't be opened here. Nothing was changed.")
                .hint("Whoever runs this server has to start it with the right PAYMENTS_ENCRYPTION_KEY.")
        })
    }
}

/// How long anything waits for one of this copy's database connections before it says "busy".
const DB_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
static STARTED: OnceLock<Instant> = OnceLock::new();
static REQUESTS_TOTAL: AtomicU64 = AtomicU64::new(0);
static REQUESTS_BY_ENDPOINT: OnceLock<Mutex<BTreeMap<String, u64>>> = OnceLock::new();

fn env(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.into())
}
fn number(name: &str, default: u32, allowed: std::ops::RangeInclusive<u32>) -> anyhow::Result<u32> {
    let value = env(name, "");
    let number = if value.is_empty() { Some(default) } else { value.parse().ok().filter(|n| allowed.contains(n)) };
    number.ok_or_else(|| anyhow::anyhow!("{name} must be a number from {} to {}", allowed.start(), allowed.end()))
}
/// Connects when it is first used, so a database that is away for a moment makes `/readyz` fail, not the start.
fn database(connections: u32) -> anyhow::Result<PgPool> {
    let url = std::env::var("PAYMENTS_DATABASE_URL").map_err(|_| anyhow::anyhow!("PAYMENTS_DATABASE_URL is required"))?;
    let url = url.parse::<sqlx::postgres::PgConnectOptions>().map_err(|_| anyhow::anyhow!("PAYMENTS_DATABASE_URL is not a Postgres address"))?;
    Ok(sqlx::postgres::PgPoolOptions::new().max_connections(connections).acquire_timeout(DB_WAIT).connect_lazy_with(url))
}
static MIGRATIONS: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

#[tokio::main]
async fn main() -> std::process::ExitCode {
    // One JSON object on every line. No field ever holds a token, a request or an answer.
    tracing_subscriber::fmt()
        .json()
        .flatten_event(true)
        .with_current_span(false)
        .with_span_list(false)
        .with_env_filter(tracing_subscriber::EnvFilter::new(env("PAYMENTS_LOG", "info")))
        .init();
    std::panic::set_hook(Box::new(|panic| tracing::error!(at = panic.location().map(ToString::to_string), "A task stopped unexpectedly")));
    let done = match std::env::args().nth(1).as_deref() {
        Some("serve") => serve().await,
        Some("migrate") => migrate().await,
        _ => Err(anyhow::anyhow!("Say what to do: 'payments-api migrate' brings the database up to date, 'payments-api serve' answers requests")),
    };
    match done {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// Brings the database up to date, once before new copies start. `serve` never changes a table.
async fn migrate() -> anyhow::Result<()> {
    let db = database(1)?;
    let mut migrations = sqlx::migrate!("../../migrations");
    // An earlier release that is put back finds changes it does not know. They only ever added something, so it leaves them.
    migrations.set_ignore_missing(true);
    let count = async || -> anyhow::Result<i64> {
        let any: bool = sqlx::query_scalar("SELECT to_regclass('_sqlx_migrations') IS NOT NULL").fetch_one(&db).await?;
        Ok(if any { sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations WHERE success").fetch_one(&db).await? } else { 0 })
    };
    let before = count().await?;
    migrations.run(&db).await?;
    tracing::info!(changes = count().await? - before, "The database is up to date");
    db.close().await;
    Ok(())
}

async fn serve() -> anyhow::Result<()> {
    // First of all, so a copy that is stopped while it starts stops like any other.
    let stop = asked_to_stop()?;
    let key = STANDARD.decode(std::env::var("PAYMENTS_ENCRYPTION_KEY").map_err(|_| anyhow::anyhow!("PAYMENTS_ENCRYPTION_KEY is required"))?)
        .map_err(|_| anyhow::anyhow!("PAYMENTS_ENCRYPTION_KEY must be base64"))?;
    anyhow::ensure!(key.len() == 32, "PAYMENTS_ENCRYPTION_KEY must encode 32 bytes");
    let endpoints = endpoints::Endpoints::read(|name| std::env::var(name).ok())?;
    let accounts = AccountsClient::builder()
        .base_url(&endpoints.accounts_backend)
        .allow_insecure_http(endpoints.accounts_backend.starts_with("http://"))
        .timeout(std::time::Duration::from_secs(10))
        .build()?;
    let cfg = Config {
        endpoints,
        app_secret: std::env::var("PAYMENTS_APP_SECRET").map_err(|_| anyhow::anyhow!("PAYMENTS_APP_SECRET is required"))?,
        postmark_token: env("PAYMENTS_POSTMARK_TOKEN", ""),
        postmark_url: env("PAYMENTS_POSTMARK_URL", POSTMARK),
        // Whoever forgets this setting gets a server that refuses to start without live keys, never one with /v1/dev/* open.
        environment: env("PAYMENTS_ENVIRONMENT", "production"),
        delivery: env("PAYMENTS_DELIVERY", "live"),
        admins: env("PAYMENTS_ADMINS", "").split(',').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect(),
        key,
        rzp_key_id: env("RAZORPAY_KEY_ID", ""),
        gstin: env("PAYMENTS_GSTIN", ""),
        legal_name: env("PAYMENTS_LEGAL_NAME", ""),
        address: env("PAYMENTS_ADDRESS", ""),
        rzp_key_secret: env("RAZORPAY_KEY_SECRET", ""),
        rzp_webhook_secret: env("RAZORPAY_WEBHOOK_SECRET", ""),
        rzp_url: env("PAYMENTS_RAZORPAY_URL", "https://api.razorpay.com/v1"),
        fx_url: env("PAYMENTS_FX_URL", "https://open.er-api.com/v6/latest/USD"),
    };
    anyhow::ensure!(
        matches!(cfg.environment.as_str(), "production" | "staging" | "development"),
        "PAYMENTS_ENVIRONMENT must be production, staging or development"
    );
    if cfg.environment == "production" {
        anyhow::ensure!(
            cfg.endpoints.pages.starts_with("https://") && cfg.endpoints.accounts_backend.starts_with("https://") && cfg.delivery == "live" && cfg.postmark_url == POSTMARK,
            "production needs https URLs, PAYMENTS_DELIVERY=live, and Postmark's own address"
        );
        anyhow::ensure!(
            cfg.rzp_key_id.starts_with("rzp_live_") && !cfg.rzp_key_secret.is_empty() && !cfg.rzp_webhook_secret.is_empty() && cfg.rzp_url == "https://api.razorpay.com/v1",
            "production needs live Razorpay keys, RAZORPAY_WEBHOOK_SECRET, and Razorpay's own API address"
        );
    }
    anyhow::ensure!(
        cfg.environment == "production" || !cfg.rzp_key_id.starts_with("rzp_live_"),
        "A live Razorpay key belongs in production only. A practice copy gets made-up values and PAYMENTS_TIMER=off"
    );
    // Off for a practice copy of real data: the timed work charges cards and writes to sellers and customers.
    let timer = match env("PAYMENTS_TIMER", "on").as_str() {
        "on" => true,
        "off" => false,
        _ => anyhow::bail!("PAYMENTS_TIMER must be on or off"),
    };
    // Two at least: a pass of the timed work keeps one for its lock and needs another for its work. Nothing else ever
    // waits for a second connection, or for another service, while it holds one: that is what keeps few enough.
    let connections = number("PAYMENTS_DB_CONNECTIONS", 5, 2..=100)?;
    let drain = number("PAYMENTS_DRAIN_SECONDS", 5, 0..=15)?;
    let app = App {
        accounts,
        http: reqwest::Client::builder().timeout(std::time::Duration::from_secs(20)).build()?,
        db: database(connections)?,
        config: Arc::new(cfg),
        life: pod::Life::new(),
    };
    let docs = format!("See {}/docs/api.", app.config.endpoints.pages);
    let not_found = move || std::future::ready(Error::new(404, "not_found", "This API endpoint does not exist.").hint(docs));
    let router = Router::new()
        .route("/health", get(health))
        .route("/healthz", get(healthy))
        .route("/readyz", get(ready))
        .route("/v1/meta", get(meta))
        .route("/v1/dev/clock", post(dev_clock))
        .route("/v1/dev/tick", post(dev_tick))
        .route("/v1/dev/outbox", get(dev_outbox))
        .merge(auth::routes())
        .merge(api::routes())
        .merge(seller::routes())
        .merge(admin::routes())
        .fallback(not_found)
        .layer(axum::middleware::from_fn_with_state(app.clone(), idempotent))
        .layer(axum::extract::DefaultBodyLimit::max(1024 * 1024))
        .layer(axum::middleware::from_fn_with_state(app.clone(), auth::protect))
        .layer(axum::middleware::from_fn_with_state(app.clone(), counted))
        .with_state(app.clone());
    let listener = tokio::net::TcpListener::bind(env("PAYMENTS_BIND", "0.0.0.0:8080")).await?;
    tracing::info!(address=%listener.local_addr()?, environment = app.config.environment, "Silicon Payments listening");
    if !timer {
        tracing::warn!("PAYMENTS_TIMER is off: this copy does no timed work, so it renews, charges and sends nothing by itself");
    }
    let timed = tokio::spawn({
        let app = app.clone();
        async move {
            if timer {
                worker::run(app).await;
            }
        }
    });
    let (close, closed) = tokio::sync::oneshot::channel::<()>();
    let mut server = tokio::spawn(axum::serve(listener, router).with_graceful_shutdown(async { closed.await.unwrap_or(()) }).into_future());
    tokio::select! {
        _ = stop => {}
        ended = &mut server => { ended??; anyhow::bail!("The server stopped listening by itself") }
    }

    // From here `/readyz` says 503 and no timed work begins. For a moment requests are still taken: the load balancer
    // needs that long to notice. Then the door closes, and what is running finishes.
    let until = tokio::time::Instant::now() + pod::STOP_WITHIN;
    app.life.stop();
    tracing::info!(drain_seconds = drain, "Stopping");
    tokio::time::sleep(std::time::Duration::from_secs(drain.into())).await;
    let _ = close.send(());
    let all = async {
        let _ = tokio::join!(server, timed);
        app.life.finished().await;
    };
    // A caller that keeps a silent connection open holds nothing up that matters.
    let finished = tokio::time::timeout_at(until, all).await.is_ok() || app.life.quiet();
    let _ = tokio::time::timeout(std::time::Duration::from_secs(1), app.db.close()).await;
    anyhow::ensure!(finished, "Stopped with work still running after {} seconds", pod::STOP_WITHIN.as_secs());
    tracing::info!("Stopped");
    Ok(())
}
const POSTMARK: &str = "https://api.postmarkapp.com/email";

/// Every request counts as running until it is answered. A copy that stops asks its callers to connect again elsewhere.
async fn counted(State(app): State<App>, req: Request, next: Next) -> Response {
    STARTED.get_or_init(Instant::now);
    let endpoint = req.extensions().get::<MatchedPath>().map(|matched| matched.as_str().to_owned()).unwrap_or_else(|| "<unmatched>".to_owned());
    if !matches!(endpoint.as_str(), "/health" | "/healthz" | "/readyz") {
        REQUESTS_TOTAL.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut values) = REQUESTS_BY_ENDPOINT.get_or_init(|| Mutex::new(BTreeMap::new())).lock() {
            *values.entry(endpoint).or_default() += 1;
        }
    }
    let _running = app.life.running();
    let mut response = next.run(req).await;
    if app.life.stopping() {
        response.headers_mut().insert("connection", axum::http::HeaderValue::from_static("close"));
    }
    response
}

/// Retrying a change with the same `Idempotency-Key` returns the first answer and never does it twice.
/// The longest text a change can carry. Postgres takes no text with a NUL character at all.
const LONGEST_TEXT: usize = 20_000;
fn can_be_saved(v: &Value) -> bool {
    match v {
        Value::String(s) => s.len() <= LONGEST_TEXT && !s.contains('\0'),
        Value::Array(items) => items.iter().all(can_be_saved),
        Value::Object(fields) => fields.iter().all(|(name, v)| name.len() <= LONGEST_TEXT && !name.contains('\0') && can_be_saved(v)),
        _ => true,
    }
}
async fn idempotent(State(app): State<App>, req: Request, next: Next) -> Response {
    let path = req.uri().path().to_owned();
    if req.uri().path_and_query().is_some_and(|p| p.as_str().contains("%00")) {
        return invalid("The address has a character that can't be used.").into_response();
    }
    let changes = !matches!(req.method().as_str(), "GET" | "HEAD" | "OPTIONS");
    if !changes
        || !path.starts_with("/")
        || path.starts_with("/v1/auth/")
        || path.starts_with("/v1/dev/")
        || path == "/v1/razorpay/webhook"
    {
        return next.run(req).await;
    }
    let Some(key) = req.headers().get("idempotency-key").and_then(|v| v.to_str().ok()).map(str::to_owned) else {
        return Error::new(400, "idempotency_key_required", "This change needs an Idempotency-Key header.")
            .hint("Send any unique value of 1 to 200 characters, and send the same value again when you retry.")
            .into_response();
    };
    if key.is_empty() || key.len() > 200 {
        return invalid("Idempotency-Key must be 1 to 200 characters.").into_response();
    }
    // A key belongs to whoever sent it: an app is the same app when it retries with a freshly issued proof.
    let scope = match auth::seller_proof(&app, req.headers()).await {
        // Not hashed, so no made-up credential can ever match it.
        Ok(Some(seller)) => format!("app:{seller}"),
        Err(e) if e.status >= 500 => return e.into_response(),
        _ => hash(&auth::credential(req.headers()).unwrap_or_default()),
    };
    let (parts, body) = req.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, 1024 * 1024).await else {
        return invalid("The request body is too large.").into_response();
    };
    let sent: Value = serde_json::from_slice(&bytes).unwrap_or_default();
    if !can_be_saved(&sent) {
        return invalid(format!("A text can have at most {LONGEST_TEXT} characters, and no NUL character.")).into_response();
    }
    // Left out it means live, so anything else that isn't a text must never pass for left out.
    if !(sent["mode"].is_null() || sent["mode"].is_string()) {
        return invalid("mode must be 'live' or 'test'.").into_response();
    }
    let request = hash(&format!("{} {path} {}", parts.method, String::from_utf8_lossy(&bytes)));
    let life = app.life.clone();
    let run = async move {
        let claimed = sqlx::query(
            "INSERT INTO operations(scope,key,request,created_at) VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING",
        )
        .bind(&scope)
        .bind(&key)
        .bind(&request)
        .bind(now())
        .execute(&app.db)
        .await?
        .rows_affected()
            > 0;
        if !claimed {
            let row = sqlx::query("SELECT request,status,response FROM operations WHERE scope=$1 AND key=$2")
                .bind(&scope)
                .bind(&key)
                .fetch_one(&app.db)
                .await?;
            if row.get::<String, _>("request") != request {
                return Err(Error::new(422, "idempotency_key_reused", "This Idempotency-Key was already used for a different change.")
                    .hint("Use a new key for a new change."));
            }
            return match row.get::<Option<i32>, _>("status") {
                Some(status) => {
                    let body = app.unseal(row.get("response"))?;
                    let mut response =
                        (StatusCode::from_u16(status as u16).unwrap_or(StatusCode::OK), Json(body)).into_response();
                    response.headers_mut().insert("idempotent-replayed", "true".parse().unwrap());
                    Ok(response)
                }
                None => Err(Error::new(409, "in_progress", "The first attempt with this Idempotency-Key is still running.")
                    .hint("Retry in a moment with the same key.")),
            };
        }
        let response = next.run(Request::from_parts(parts, Body::from(bytes))).await;
        let status = response.status();
        let (head, body) = response.into_parts();
        let bytes = axum::body::to_bytes(body, 8 * 1024 * 1024).await.map_err(|_| internal())?;
        // A failure that changed nothing (5xx, or a sign-in that must be redone) can be retried with the same key.
        if status.is_server_error() || status == StatusCode::UNAUTHORIZED {
            pod::write_down(|| sqlx::query("DELETE FROM operations WHERE scope=$1 AND key=$2").bind(&scope).bind(&key).execute(&app.db)).await?;
        } else {
            let saved: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            let sealed = app.seal(&saved)?;
            pod::write_down(|| {
                sqlx::query("UPDATE operations SET status=$3,response=$4 WHERE scope=$1 AND key=$2")
                    .bind(&scope)
                    .bind(&key)
                    .bind(status.as_u16() as i32)
                    .bind(&sealed)
                    .execute(&app.db)
            })
            .await?;
        }
        Ok(Response::from_parts(head, Body::from(bytes)))
    };
    // On its own task, so a caller that hangs up never leaves a change half done. A copy that stops waits for it too.
    // One that is killed leaves the key "in progress" for ever: nobody can know what was done, so it is never done again.
    life.spawn(run).await.unwrap_or_else(|_| Err(internal())).unwrap_or_else(IntoResponse::into_response)
}

/// This program runs. It asks nobody, so nobody else's trouble gets it restarted.
async fn healthy() -> Json<Value> {
    Json(json!({"ready":true,"service":APP_ID,"version":env!("CARGO_PKG_VERSION")}))
}

async fn health() -> Json<Value> {
    Json(health_snapshot())
}

fn health_snapshot() -> Value {
    let by_endpoint = REQUESTS_BY_ENDPOINT.get_or_init(|| Mutex::new(BTreeMap::new())).lock().map(|values| values.clone()).unwrap_or_default();
    let memory_used = fs::read_to_string("/proc/self/status").ok().and_then(|status| status.lines().find_map(|line| {
        line.strip_prefix("VmRSS:")?.split_whitespace().next()?.parse::<u64>().ok().map(|kb| kb * 1024)
    }));
    let memory_total = fs::read_to_string("/proc/meminfo").ok().and_then(|info| info.lines().find_map(|line| {
        line.strip_prefix("MemTotal:")?.split_whitespace().next()?.parse::<u64>().ok().map(|kb| kb * 1024)
    }));
    let (storage_used, storage_total) = match Command::new("df").args(["-kP", "/"]).output() {
        Ok(output) => match String::from_utf8_lossy(&output.stdout).lines().nth(1) {
            Some(line) => {
                let mut fields = line.split_whitespace();
                let total = fields.nth(1).and_then(|value| value.parse::<u64>().ok()).map(|kb| kb * 1024);
                let used = fields.next().and_then(|value| value.parse::<u64>().ok()).map(|kb| kb * 1024);
                (used, total)
            }
            None => (None, None),
        },
        Err(_) => (None, None),
    };
    json!({
        "status": "ok", "service": APP_ID,
        "uptime_seconds": STARTED.get_or_init(Instant::now).elapsed().as_secs(),
        "memory": {"used_bytes": memory_used, "total_bytes": memory_total},
        "storage": {"used_bytes": storage_used, "total_bytes": storage_total},
        "requests_total": REQUESTS_TOTAL.load(Ordering::Relaxed),
        "requests_by_endpoint": by_endpoint,
        "process": {"pid": std::process::id()}
    })
}

/// This copy can work: its database answers and has every change this version needs. No other service is asked, or a
/// slow neighbour would stop all copies at once.
async fn ready(State(app): State<App>) -> Result<Json<Value>> {
    if app.life.stopping() {
        return Err(Error::new(503, "stopping", "This copy is stopping. Another one answers."));
    }
    let newest = MIGRATIONS.iter().map(|m| m.version).max().unwrap_or(0);
    let have = async {
        // Before the first 'migrate' there is no such table yet.
        let any: bool = sqlx::query_scalar("SELECT to_regclass('_sqlx_migrations') IS NOT NULL").fetch_one(&app.db).await?;
        if any { sqlx::query_scalar::<_, Option<i64>>("SELECT MAX(version) FROM _sqlx_migrations WHERE success").fetch_one(&app.db).await } else { Ok(None) }
    };
    match tokio::time::timeout(std::time::Duration::from_secs(3), have).await {
        Ok(Ok(version)) if version.unwrap_or(0) >= newest => Ok(healthy().await),
        Ok(Ok(_)) => Err(Error::new(503, "database_not_migrated", "The database misses changes this version needs.").hint("Run 'payments-api migrate' first.")),
        _ => Err(Error::new(503, "database_unavailable", "Database is not ready.")),
    }
}
async fn meta(State(app): State<App>) -> Json<Value> {
    let e = &app.config.endpoints;
    // Accounts names its own pages. The client asks once and remembers, so this server starts without it.
    let discovery = tokio::time::timeout(std::time::Duration::from_secs(3), app.accounts.oidc_discovery()).await;
    let accounts_url = discovery.ok().and_then(|d| d.ok()).and_then(|d| url::Url::parse(&d.authorization_endpoint).ok()).map(|u| u.origin().ascii_serialization());
    Json(json!({"app_id":APP_ID,"backend_url":e.backend,"public_url":e.pages,"accounts_url":accounts_url,
        "developers_url":Some(&e.developers).filter(|u| !u.is_empty()),"version":env!("CARGO_PKG_VERSION"),"docs_url":format!("{}/docs",e.pages),
        "razorpay_key_id":app.config.rzp_key_id,"telemetry":false}))
}
fn dev_only(app: &App) -> Result<()> {
    if app.config.dev() { Ok(()) } else { Err(Error::new(404, "not_found", "This API endpoint does not exist.")) }
}
async fn dev_clock(State(app): State<App>, Json(body): Json<Value>) -> Result<Json<Value>> {
    dev_only(&app)?;
    if let Some(days) = body["advance_days"].as_f64() {
        CLOCK_OFFSET.fetch_add((days * DAY as f64) as i64, Ordering::Relaxed);
    }
    if body["reset"] == true {
        CLOCK_OFFSET.store(0, Ordering::Relaxed);
    }
    Ok(Json(json!({"now":now(),"offset_seconds":CLOCK_OFFSET.load(Ordering::Relaxed)})))
}
async fn dev_tick(State(app): State<App>) -> Result<Json<Value>> {
    dev_only(&app)?;
    Ok(Json(worker::tick(&app).await?))
}
async fn dev_outbox(State(app): State<App>) -> Result<Json<Value>> {
    dev_only(&app)?;
    let rows = sqlx::query("SELECT id,channel,recipient,type,data,sent_at,created_at FROM outbox ORDER BY id DESC LIMIT 500")
        .fetch_all(&app.db)
        .await?;
    Ok(Json(json!({"items": rows.iter().map(|r| json!({"id":r.get::<i64,_>("id"),"channel":r.get::<String,_>("channel"),
        "recipient":r.get::<String,_>("recipient"),"type":r.get::<String,_>("type"),"data":r.get::<Value,_>("data"),
        "sent_at":r.get::<Option<i64>,_>("sent_at"),"created_at":r.get::<i64,_>("created_at")})).collect::<Vec<_>>()})))
}
/// Listens at once, and is done when this copy is asked to stop.
fn asked_to_stop() -> anyhow::Result<impl Future<Output = ()>> {
    #[cfg(unix)]
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    Ok(async move {
        #[cfg(unix)]
        tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = terminate.recv() => {} }
        #[cfg(not(unix))]
        let _ = tokio::signal::ctrl_c().await;
    })
}

/// Rows to JSON: every table here is read back the same way.
pub fn rows_json(rows: &[sqlx::postgres::PgRow]) -> Vec<Value> {
    rows.iter().map(|r| r.get::<Value, _>(0)).collect()
}
pub fn header<'a>(h: &'a HeaderMap, name: &str) -> Option<&'a str> {
    h.get(name).and_then(|v| v.to_str().ok())
}

#[cfg(test)]
mod health_tests {
    #[test]
    fn health_snapshot_has_stable_fields() {
        let value = super::health_snapshot();
        for field in ["status", "service", "uptime_seconds", "memory", "storage", "requests_total", "requests_by_endpoint", "process"] {
            assert!(value.get(field).is_some(), "missing health field {field}");
        }
        assert_eq!(value["status"], "ok");
    }
}
