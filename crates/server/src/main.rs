mod admin;
mod api;
mod auth;
mod ledger;
mod money;
mod notify;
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
    extract::{Request, State},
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
use std::sync::{
    Arc,
    atomic::{AtomicI64, Ordering},
};
use tower_http::services::{ServeDir, ServeFile};

pub const APP_ID: &str = "silicon-payments";
pub type Result<T> = std::result::Result<T, Error>;
pub type Tx<'a> = sqlx::Transaction<'a, sqlx::Postgres>;

#[derive(Clone)]
pub struct App {
    db: PgPool,
    accounts: AccountsClient,
    http: reqwest::Client,
    config: Arc<Config>,
}
pub struct Config {
    app_secret: String,
    public_url: String,
    accounts_url: String,
    organizations_url: String,
    apps_url: String,
    ting_url: String,
    postmark_token: String,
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
    pub fn unseal(&self, s: &str) -> Result<Value> {
        let b = STANDARD.decode(s).map_err(|_| internal())?;
        if b.len() < 13 {
            return Err(internal());
        }
        let cipher = Aes256Gcm::new_from_slice(&self.config.key).map_err(|_| internal())?;
        let bytes = cipher
            .decrypt(&Nonce::from(<[u8; 12]>::try_from(&b[..12]).map_err(|_| internal())?), &b[12..])
            .map_err(|_| internal())?;
        serde_json::from_slice(&bytes).map_err(|_| internal())
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let env = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.into());
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new(env("PAYMENTS_LOG", "info")))
        .init();
    let key = STANDARD.decode(std::env::var("PAYMENTS_ENCRYPTION_KEY")?)?;
    anyhow::ensure!(key.len() == 32, "PAYMENTS_ENCRYPTION_KEY must encode 32 bytes");
    let cfg = Config {
        app_secret: std::env::var("PAYMENTS_APP_SECRET")?,
        public_url: env("PAYMENTS_PUBLIC_URL", "http://localhost:8860").trim_end_matches('/').into(),
        accounts_url: env("PAYMENTS_ACCOUNTS_URL", "https://accounts.teamofsilicons.com"),
        organizations_url: env("PAYMENTS_ORGANIZATIONS_URL", "").trim_end_matches('/').into(),
        apps_url: env("PAYMENTS_APPS_URL", "").trim_end_matches('/').into(),
        ting_url: env("PAYMENTS_TING_URL", "https://backend.ting.teamofsilicons.com"),
        postmark_token: env("PAYMENTS_POSTMARK_TOKEN", ""),
        environment: env("PAYMENTS_ENVIRONMENT", "development"),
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
    if cfg.environment == "production" {
        anyhow::ensure!(
            cfg.public_url.starts_with("https://") && cfg.accounts_url.starts_with("https://") && cfg.delivery == "live",
            "production needs https URLs and PAYMENTS_DELIVERY=live"
        );
        anyhow::ensure!(
            cfg.rzp_key_id.starts_with("rzp_live_") && !cfg.rzp_key_secret.is_empty() && !cfg.rzp_webhook_secret.is_empty() && cfg.rzp_url == "https://api.razorpay.com/v1",
            "production needs live Razorpay keys, RAZORPAY_WEBHOOK_SECRET, and Razorpay's own API address"
        );
    }
    let db = sqlx::postgres::PgPoolOptions::new()
        .max_connections(16)
        .connect(&env("PAYMENTS_DATABASE_URL", "postgres://postgres@127.0.0.1:5560/payments"))
        .await?;
    sqlx::migrate!("../../migrations").run(&db).await?;
    let app = App {
        accounts: AccountsClient::builder()
            .base_url(&cfg.accounts_url)
            .allow_insecure_http(cfg.environment != "production")
            .build()?,
        http: reqwest::Client::builder().timeout(std::time::Duration::from_secs(20)).build()?,
        db,
        config: Arc::new(cfg),
    };
    tokio::spawn(worker::run(app.clone()));
    let web = env("PAYMENTS_WEB_DIR", "web/dist");
    let not_found = || async { Error::new(404, "not_found", "This API endpoint does not exist.").hint("See /docs/api.") };
    let router = Router::new()
        .route("/healthz", get(health))
        .route("/readyz", get(health))
        .route("/v1/meta", get(meta))
        .route("/v1/dev/clock", post(dev_clock))
        .route("/v1/dev/tick", post(dev_tick))
        .route("/v1/dev/outbox", get(dev_outbox))
        .merge(auth::routes())
        .merge(api::routes())
        .merge(seller::routes())
        .merge(admin::routes())
        .route("/v1/{*path}", axum::routing::any(not_found))
        .route("/auth/{*path}", axum::routing::any(not_found))
        .layer(axum::middleware::from_fn_with_state(app.clone(), idempotent))
        .layer(axum::extract::DefaultBodyLimit::max(1024 * 1024))
        // Client-side routes such as /checkout/chk_… are pages, not missing files.
        .fallback_service(ServeDir::new(&web).fallback(ServeFile::new(format!("{web}/index.html"))))
        .layer(axum::middleware::from_fn_with_state(app.clone(), auth::protect))
        .with_state(app);
    let listener = tokio::net::TcpListener::bind(env("PAYMENTS_BIND", "127.0.0.1:8860")).await?;
    tracing::info!(address=%listener.local_addr()?,"Silicon Payments listening");
    axum::serve(listener, router).with_graceful_shutdown(shutdown()).await?;
    Ok(())
}

/// Retrying a change with the same `Idempotency-Key` returns the first answer and never does it twice.
async fn idempotent(State(app): State<App>, req: Request, next: Next) -> Response {
    let path = req.uri().path().to_owned();
    let changes = !matches!(req.method().as_str(), "GET" | "HEAD" | "OPTIONS");
    if !changes
        || !path.starts_with("/v1/")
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
    let request = hash(&format!("{} {path} {}", parts.method, String::from_utf8_lossy(&bytes)));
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
            sqlx::query("DELETE FROM operations WHERE scope=$1 AND key=$2").bind(&scope).bind(&key).execute(&app.db).await?;
        } else {
            let saved: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            sqlx::query("UPDATE operations SET status=$3,response=$4 WHERE scope=$1 AND key=$2")
                .bind(&scope)
                .bind(&key)
                .bind(status.as_u16() as i32)
                .bind(app.seal(&saved)?)
                .execute(&app.db)
                .await?;
        }
        Ok(Response::from_parts(head, Body::from(bytes)))
    };
    // On its own task, so a caller that hangs up never leaves a change half done.
    tokio::spawn(run).await.unwrap_or_else(|_| Err(internal())).unwrap_or_else(IntoResponse::into_response)
}

async fn health(State(app): State<App>) -> Result<Json<Value>> {
    let ready =
        tokio::time::timeout(std::time::Duration::from_secs(3), sqlx::query("SELECT 1").execute(&app.db)).await;
    if !matches!(ready, Ok(Ok(_))) {
        return Err(Error::new(503, "database_unavailable", "Database is not ready."));
    }
    Ok(Json(json!({"ready":true,"service":APP_ID,"version":env!("CARGO_PKG_VERSION")})))
}
async fn meta(State(app): State<App>) -> Json<Value> {
    Json(json!({"app_id":APP_ID,"accounts_url":app.config.accounts_url,"public_url":app.config.public_url,
        "version":env!("CARGO_PKG_VERSION"),"docs_url":format!("{}/docs",app.config.public_url),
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
async fn shutdown() {
    #[cfg(unix)]
    {
        let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("Install termination handler");
        tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = terminate.recv() => {} }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// Rows to JSON: every table here is read back the same way.
pub fn rows_json(rows: &[sqlx::postgres::PgRow]) -> Vec<Value> {
    rows.iter().map(|r| r.get::<Value, _>(0)).collect()
}
pub fn header<'a>(h: &'a HeaderMap, name: &str) -> Option<&'a str> {
    h.get(name).and_then(|v| v.to_str().ok())
}
