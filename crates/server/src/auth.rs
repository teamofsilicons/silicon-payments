//! Sign-in is Silicon Accounts' job. Every request asks Accounts at that moment whether the sign-in is live, so a revoked
//! one can never spend. Only a route made with `read` may use an answer from before.
use super::*;
use axum::{
    extract::Query,
    handler::Handler,
    http::{HeaderValue, Method},
    response::Redirect,
    routing::MethodRouter,
};
use silicon_accounts_client::{AuthorizeParams, ProofVerification, pkce_pair, types::ProofKind};
use std::{cell::Cell, collections::HashMap};

pub const SIGN_IN_SECONDS: i64 = 600;
const COOKIE: &str = "sp_session";
/// The other accounts signed in on this browser: their session tokens, joined with dots.
const OTHERS: &str = "sp_accounts";
const COOKIE_SECONDS: i64 = 77_760_000;
/// So many sign-ins can be open in one browser, each in its own tab.
const OPEN_SIGN_INS: usize = 3;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/v1/auth/start", get(start))
        .route("/v1/auth/callback", get(callback))
        .route("/v1/auth/keep", get(keep))
        .route("/v1/auth/slt", post(slt))
        .route("/v1/auth/logout", post(logout))
        .route("/v1/auth/accounts", get(accounts))
        .route("/v1/auth/switch", post(switch))
        .route("/v1/me", read(me))
}

pub async fn protect(State(app): State<App>, req: Request, next: Next) -> Response {
    if !matches!(req.method().as_str(), "GET" | "HEAD" | "OPTIONS") {
        if let Some(origin) = req.headers().get("origin") {
            if origin.to_str().ok() != Some(app.config.endpoints.pages.as_str()) {
                return Error::new(403, "invalid_origin", "This origin cannot change Silicon Payments.").into_response();
            }
        } else if cookie(req.headers(), COOKIE).is_some() && header(req.headers(), "authorization").is_none() {
            return Error::new(403, "origin_required", "Browser changes require the same origin.").into_response();
        }
    }
    let mut response = next.run(req).await;
    for (name, value) in [
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
        ("x-frame-options", "DENY"),
        // There are no pages here, only answers.
        ("content-security-policy", "default-src 'none'; frame-ancestors 'none'"),
        ("cache-control", "no-store"),
    ] {
        response.headers_mut().insert(name, HeaderValue::from_static(value));
    }
    response
}

/// What the site's pages call. Not Razorpay's webhook, the CLI's sign-in, the test routes, or what a browser only opens.
fn for_pages(path: &str) -> bool {
    path.starts_with("/v1/")
        && !path.starts_with("/v1/razorpay/")
        && !path.starts_with("/v1/dev/")
        && !matches!(path, "/v1/auth/slt" | "/v1/auth/start" | "/v1/auth/callback" | "/v1/auth/keep")
}
/// The pages are at another address than this server, and send the sign-in cookie along. Browsers let only exactly that
/// address read the answers. What may be changed, and from where, is decided in `protect`, not here.
pub async fn cross_origin(State(app): State<App>, req: Request, next: Next) -> Response {
    if !for_pages(req.uri().path()) {
        return next.run(req).await;
    }
    let pages = app.config.endpoints.pages.as_str();
    let ours = req.headers().get("origin").is_some_and(|origin| origin == pages);
    let asks_first = ours && req.method() == Method::OPTIONS && req.headers().contains_key("access-control-request-method");
    let mut response = if asks_first { StatusCode::NO_CONTENT.into_response() } else { next.run(req).await };
    let headers = response.headers_mut();
    headers.append("vary", HeaderValue::from_static("Origin"));
    if ours && let Ok(pages) = HeaderValue::from_str(pages) {
        headers.insert("access-control-allow-origin", pages);
        headers.insert("access-control-allow-credentials", HeaderValue::from_static("true"));
    }
    if asks_first {
        headers.insert("access-control-allow-methods", HeaderValue::from_static("GET, POST, PUT, PATCH, DELETE"));
        headers.insert("access-control-allow-headers", HeaderValue::from_static("content-type, idempotency-key"));
        headers.insert("access-control-max-age", HeaderValue::from_static("7200"));
    }
    response
}

fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    header(headers, "cookie")?.split(';').find_map(|part| {
        let (k, v) = part.trim().split_once('=')?;
        (k == name).then(|| v.to_owned())
    })
}
fn session_token(headers: &HeaderMap) -> Option<String> {
    header(headers, "authorization").and_then(|s| s.strip_prefix("Bearer ")).map(str::to_owned).or_else(|| cookie(headers, COOKIE))
}
fn set_cookie(app: &App, name: &str, value: &str, age: i64) -> String {
    format!(
        "{name}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={age}{}",
        if app.config.endpoints.pages.starts_with("https://") { "; Secure" } else { "" }
    )
}

#[derive(Clone, Debug)]
pub struct Org {
    pub id: String,
    pub name: String,
    /// Owners and admins manage the org's balance.
    pub admin: bool,
}
/// Whoever is signed in, as Silicon Accounts sees them right now.
#[derive(Clone, Debug)]
pub struct Actor {
    pub uuid: String,
    /// c:id or si:id, for showing only.
    pub id: String,
    pub silicon: bool,
    pub email: Option<String>,
    /// A Silicon's custodian Carbon.
    pub custodian: Option<String>,
    /// The org a work account or an org's Silicon belongs to.
    pub org: Option<Org>,
    /// Someone at Team of Silicons who runs Silicon Payments.
    pub admin: bool,
    pub profile: Value,
    pub access_token: String,
}
impl Actor {
    pub fn kind(&self) -> &'static str {
        if self.silicon { "silicon" } else { "carbon" }
    }
    pub fn require_carbon(&self, what: &str) -> Result<()> {
        if self.silicon {
            return Err(Error::new(403, "carbon_only", format!("Only a Carbon can {what}."))
                .hint("A Silicon spends through the budget its custodian gives it. Ask with `silicon-payments requests money AMOUNT`."));
        }
        Ok(())
    }
}

fn public_profile(profile: &Value) -> Value {
    let mut result = serde_json::Map::new();
    for key in ["uuid", "id", "kind", "display_name", "pfp_url", "status"] {
        if let Some(value) = profile.get(key) {
            result.insert(key.into(), value.clone());
        }
    }
    Value::Object(result)
}
/// `org` is only known for the account that is signed in; lookups of other accounts leave it as it was.
async fn save_identity(app: &App, profile: &Value, org: Option<Option<&Org>>) -> Result<()> {
    sqlx::query(
        "INSERT INTO identities(uuid,public_id,kind,profile,email,custodian,org_id,org_admin,updated_at) \
         VALUES($1,$2,$3,$4 || jsonb_build_object('org_name',$11::text),$5,$6,$7,$8,$9) \
         ON CONFLICT(uuid) DO UPDATE SET public_id=$2,email=COALESCE($5,identities.email),\
         profile=identities.profile || $4 || jsonb_build_object('org_name',CASE WHEN $10 THEN $11::text ELSE identities.profile->>'org_name' END),\
         custodian=COALESCE($6,identities.custodian),updated_at=$9,\
         org_id=CASE WHEN $10 THEN $7 ELSE identities.org_id END,org_admin=CASE WHEN $10 THEN $8 ELSE identities.org_admin END",
    )
    .bind(string(profile, "uuid")?)
    .bind(profile["id"].as_str().unwrap_or_default())
    .bind(profile["kind"].as_str().unwrap_or("carbon"))
    .bind(public_profile(profile))
    .bind(profile["email"].as_str())
    .bind(profile["custodian"]["uuid"].as_str())
    .bind(org.flatten().map(|o| o.id.as_str()))
    .bind(org.flatten().is_some_and(|o| o.admin))
    .bind(now())
    .bind(org.is_some())
    .bind(org.flatten().map(|o| o.name.as_str()))
    .execute(&app.db)
    .await?;
    Ok(())
}
/// Looks up any Carbon or Silicon by uuid, c:id or si:id, and remembers who it is.
pub async fn resolve(app: &App, id: &str) -> Result<Value> {
    let id = id.trim();
    let found = if id.starts_with("c:") || id.starts_with("si:") {
        app.app().lookup_by_id(id).await?
    } else if uuid::Uuid::parse_str(id).is_ok() {
        app.app().lookup(id).await?
    } else {
        return Err(invalid(format!("'{id}' is not a c:id, si:id or account uuid.")));
    };
    if found.status == "deleted" || found.id.is_empty() {
        return Err(Error::new(404, "account_not_found", "That account is no longer available."));
    }
    let mut profile = serde_json::to_value(found).map_err(|_| internal())?;
    // Accounts leaves the name and photo out of an app's lookup (an account shares those by signing in),
    // so the empty ones are dropped here and what the account showed when it last signed in is kept.
    if let Some(fields) = profile.as_object_mut() {
        fields.retain(|_, value| value.as_str() != Some(""));
    }
    save_identity(app, &profile, None).await?;
    Ok(profile)
}
/// Remembers every Silicon a Carbon is custodian of, as Silicon Accounts lists them: one that never signed in
/// here can then be given a budget, and one that was deleted or moved to another custodian stops being offered.
pub async fn remember_silicons(app: &App, carbon: &str) -> Result<()> {
    let url = format!("{}/v1/accounts/{carbon}/silicons", app.config.endpoints.accounts_backend);
    let (mut listed, mut cursor) = (Vec::new(), None::<String>);
    loop {
        let mut request = app.http.get(&url).basic_auth(APP_ID, Some(&app.config.app_secret)).query(&[("limit", "200")]);
        if let Some(cursor) = &cursor {
            request = request.query(&[("cursor", cursor)]);
        }
        let page: Value = request.send().await?.error_for_status()?.json().await?;
        for silicon in page["items"].as_array().into_iter().flatten() {
            let mut silicon = silicon.clone();
            // An empty name or photo never replaces the one the Silicon showed when it signed in.
            if let Some(fields) = silicon.as_object_mut() {
                fields.retain(|_, value| value.as_str() != Some(""));
            }
            save_identity(app, &silicon, None).await?;
            listed.push(string(&silicon, "uuid")?.to_owned());
        }
        cursor = page["next_cursor"].as_str().map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }
    sqlx::query("UPDATE identities SET custodian=NULL WHERE custodian=$1 AND kind='silicon' AND uuid<>ALL($2)")
        .bind(carbon)
        .bind(&listed)
        .execute(&app.db)
        .await?;
    Ok(())
}
/// The c:id or si:id to show for a stored uuid.
pub async fn label(db: impl sqlx::PgExecutor<'_>, uuid: &str) -> String {
    sqlx::query_scalar::<_, String>("SELECT public_id FROM identities WHERE uuid=$1")
        .bind(uuid)
        .fetch_optional(db)
        .await
        .ok()
        .flatten()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| uuid.to_owned())
}

/// The tokens of a sign-in, refreshed when they are about to end. No database connection is held while Silicon
/// Accounts answers, and of all copies one refreshes: a refresh token works once, and using it again signs everybody out.
async fn tokens(app: &App, session_hash: &str) -> Result<Value> {
    let give_up = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
    while tokio::time::Instant::now() < give_up {
        if let Some(tokens) = fresh_tokens(app, session_hash).await? {
            return Ok(tokens);
        }
        if let Some(lease) = app.lease(&format!("refresh:{session_hash}"), 45).await? {
            let (mine, session) = (app.clone(), session_hash.to_owned());
            // On its own task: Accounts has already ended the old token, so a caller that hangs up must not lose the new one.
            let refreshed = app.life.spawn(async move {
                let refreshed = refresh(&mine, &session).await;
                mine.give_back(lease).await;
                refreshed
            });
            if let Err(e) = refreshed.await.unwrap_or_else(|_| Err(internal())) {
                // The version before this one refreshes without a lease. While both run, it may just have done so.
                return fresh_tokens(app, session_hash).await?.ok_or(e);
            }
            continue;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    Err(Error::new(503, "accounts_unavailable", "Silicon Accounts could not be reached, so nothing was changed.")
        .hint("Retry in a moment with the same Idempotency-Key."))
}
/// The saved sign-in: (its tokens as they are saved, opened, when they end).
async fn saved_tokens(app: &App, session_hash: &str) -> Result<(String, Value, i64)> {
    let row = sqlx::query("SELECT tokens,expires_at,revoked FROM sessions WHERE hash=$1 AND accounts=$2")
        .bind(session_hash)
        .bind(&app.config.endpoints.accounts_backend)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(|| {
            Error::new(401, "sign_in_required", "Sign in to Silicon Payments.")
                .hint("In a browser open /v1/auth/start. In the CLI run `silicon-payments login --slt TOKEN`.")
        })?;
    if row.get::<bool, _>("revoked") {
        return Err(Error::new(401, "session_expired", "This sign-in has ended.").hint("Sign in again."));
    }
    let sealed: String = row.get("tokens");
    // Like one that has ended, so nobody is stuck. The row stays as it is.
    let tokens = app.unseal(&sealed).map_err(|_| Error::new(401, "session_expired", "This sign-in can't be used here.").hint("Sign in again."))?;
    Ok((sealed, tokens, row.get("expires_at")))
}
async fn fresh_tokens(app: &App, session_hash: &str) -> Result<Option<Value>> {
    let (_, tokens, expires) = saved_tokens(app, session_hash).await?;
    // Real time, not the test clock: Accounts decides when a token ends.
    Ok((expires > chrono::Utc::now().timestamp() + 60).then_some(tokens))
}
async fn refresh(app: &App, session_hash: &str) -> Result<()> {
    let (sealed, old, expires) = saved_tokens(app, session_hash).await?;
    if expires > chrono::Utc::now().timestamp() + 60 {
        return Ok(());
    }
    let token = string(&old, "refresh_token")?;
    // The same key for the same token: after a lost answer, or a copy that died here, Accounts gives the same new tokens again.
    let response = app.app().refresh_with_key(token, &format!("payments-refresh:{}", hash(token))).await?;
    let new = serde_json::to_value(response).map_err(|_| internal())?;
    let (saved, expires) = (app.seal(&new)?, expiry(&new));
    // Only over the tokens it was made from, never over newer ones.
    pod::write_down(|| {
        sqlx::query("UPDATE sessions SET tokens=$2,expires_at=$3 WHERE hash=$1 AND tokens=$4")
            .bind(session_hash)
            .bind(&saved)
            .bind(expires)
            .bind(&sealed)
            .execute(&app.db)
    })
    .await
}
fn expiry(v: &Value) -> i64 {
    v["access_token_expires_at"]
        .as_str()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|x| x.timestamp())
        .unwrap_or(chrono::Utc::now().timestamp() + v["expires_in"].as_i64().unwrap_or(0))
}

/// The org this account works for, from Silicon Organizations, checked with the account's own sign-in.
async fn org_of(app: &App, access_token: &str) -> Result<Option<Org>> {
    if app.config.endpoints.organizations_backend.is_empty() {
        return Ok(None);
    }
    let response = app
        .http
        .get(format!("{}/v1/integrations/{APP_ID}/me", app.config.endpoints.organizations_backend))
        .bearer_auth(access_token)
        .send()
        .await?;
    if !response.status().is_success() {
        return Err(Error::new(503, "organizations_unavailable", "Silicon Organizations could not be reached, so nothing was changed."));
    }
    let v: Value = response.json().await?;
    Ok(v["organizations"].as_array().and_then(|orgs| orgs.first()).and_then(|org| {
        Some(Org {
            id: org["org_id"].as_str()?.to_owned(),
            name: org["name"].as_str().unwrap_or_default().to_owned(),
            admin: org["capabilities"]["admin"].as_bool().unwrap_or(false),
        })
    }))
}
/// The members of an org, as Silicon Organizations lists them to this account.
pub async fn org_members(app: &App, actor: &Actor) -> Result<Vec<Value>> {
    let Some(org) = &actor.org else { return Ok(vec![]) };
    let response = app
        .http
        .get(format!("{}/v1/integrations/{APP_ID}/orgs/{}", app.config.endpoints.organizations_backend, org.id))
        .bearer_auth(&actor.access_token)
        .send()
        .await?;
    let v: Value = response.json().await?;
    Ok(v["members"].as_array().cloned().unwrap_or_default())
}

tokio::task_local! {
    /// Who sent the change that is being made, when `idempotent` has just checked it for this very request.
    static CHECKED: Actor;
}
/// Makes a change for an account that was checked for it, so Silicon Accounts is asked once per request and not twice.
pub async fn already_checked<T>(a: Actor, change: impl Future<Output = T>) -> T {
    CHECKED.scope(a, change).await
}
tokio::task_local! {
    /// This request only reads. True once it found something to change.
    static READING: Cell<bool>;
}
/// A GET that only reads. Whether its sign-in is live may come from memory: Accounts is asked once per token, and says when
/// a sign-in ends. Every other route, also one made with `get`, asks Accounts each time.
pub fn read<H: Handler<T, App>, T: 'static>(handler: H) -> MethodRouter<App> {
    get(handler).route_layer(axum::middleware::from_fn(reading))
}
async fn reading(req: Request, next: Next) -> Response {
    let (parts, _) = req.into_parts();
    let first = next.clone().run(Request::from_parts(parts.clone(), Body::empty()));
    let (answer, has_to_change) = READING.scope(Cell::new(false), async { (first.await, READING.with(Cell::get)) }).await;
    if has_to_change { next.run(Request::from_parts(parts, Body::empty())).await } else { answer }
}
/// Called before a change that a read can bring along, like filling a monthly budget. A read stops here with nothing
/// saved, and `reading` starts it again as a change: with a sign-in that is checked live.
pub fn before_changing() -> Result<()> {
    if READING.try_with(|has_to_change| has_to_change.set(true)).is_ok() { Err(internal()) } else { Ok(()) }
}
/// Who is calling. Whether the sign-in is live is asked at Silicon Accounts now, unless this request only reads.
pub async fn actor(app: &App, h: &HeaderMap) -> Result<Actor> {
    if let Ok(checked) = CHECKED.try_with(Actor::clone) {
        return Ok(checked);
    }
    let token = session_token(h).ok_or_else(|| {
        Error::new(401, "sign_in_required", "Sign in to Silicon Payments.")
            .hint("In a browser open /v1/auth/start. In the CLI run `silicon-payments login --slt TOKEN`.")
    })?;
    let value = tokens(app, &hash(&token)).await?;
    let access = string(&value, "access_token")?;
    let sign_in = if READING.try_with(|_| ()).is_ok() { app.sign_ins.check(access).await? } else { app.sign_ins.check_live(access).await? };
    if !sign_in.active {
        return Err(Error::new(401, "session_expired", "Your Silicon Accounts sign-in has ended, so nothing was changed.")
            .hint("Sign in again."));
    }
    let info = app.app().userinfo(access).await?;
    let profile = serde_json::to_value(info.account).map_err(|_| internal())?;
    let org = org_of(app, access).await?;
    save_identity(app, &profile, Some(org.as_ref())).await?;
    let uuid = string(&profile, "uuid")?.to_owned();
    let id = profile["id"].as_str().unwrap_or_default().to_owned();
    Ok(Actor {
        admin: app.config.admins.iter().any(|a| *a == uuid || *a == id),
        silicon: profile["kind"] == "silicon",
        email: profile["email"].as_str().map(str::to_owned),
        custodian: profile["custodian"]["uuid"].as_str().map(str::to_owned),
        org,
        access_token: access.to_owned(),
        uuid,
        id,
        profile,
    })
}

/// A seller's own backend: an app proves itself with a Silicon Accounts App verification proof.
pub async fn seller_proof(app: &App, h: &HeaderMap) -> Result<Option<String>> {
    let Some(proof) = header(h, "authorization").and_then(|s| s.strip_prefix("Proof ")) else { return Ok(None) };
    match app.app().verify_proof(proof).await? {
        ProofVerification::Valid(p)
            if p.kind == ProofKind::AppVerification
                && p.receiving_app.app_id == APP_ID
                && p.scopes.iter().any(|s| s == "payments.sell") =>
        {
            Ok(Some(p.issuing_app.app_id))
        }
        _ => Err(Error::new(403, "invalid_proof", "This is not a valid app proof for Silicon Payments.")
            .hint("Issue an App verification proof to receiving_app 'silicon-payments' with scope 'payments.sell'.")),
    }
}
/// Whether this Carbon is an author of the app, as Silicon Apps lists them.
pub async fn is_author(app: &App, actor: &Actor, app_id: &str) -> Result<bool> {
    if actor.admin {
        return Ok(true);
    }
    Ok(authors(app, app_id).await?.iter().any(|a| a["uuid"] == actor.uuid.as_str()))
}
/// The published apps this account is an author of. Without Silicon Apps the list is only empty: any app can still be opened by its id.
pub async fn apps_of(app: &App, uuid: &str) -> Vec<Value> {
    if app.config.endpoints.apps_backend.is_empty() {
        return vec![];
    }
    let Ok(response) = app.http.get(format!("{}/v1/authors/{uuid}?limit=100", app.config.endpoints.apps_backend)).send().await else { return vec![] };
    let v: Value = response.json().await.unwrap_or_default();
    v["items"].as_array().into_iter().flatten().filter(|a| a["app_id"].is_string())
        .map(|a| json!({"app_id":a["app_id"],"name":a["name"],"logo_url":a["logo"].as_str().filter(|l| l.starts_with("https://"))})).collect()
}
pub async fn authors(app: &App, app_id: &str) -> Result<Vec<Value>> {
    if app.config.endpoints.apps_backend.is_empty() {
        return Ok(vec![]);
    }
    let response = app.http.get(format!("{}/v1/apps/{app_id}/authors", app.config.endpoints.apps_backend)).send().await?;
    if response.status() == StatusCode::NOT_FOUND {
        return Ok(vec![]);
    }
    let v: Value = response.json().await?;
    Ok(v["items"].as_array().cloned().unwrap_or_default())
}

async fn store_session(app: &App, token: &str, v: &Value) -> Result<Value> {
    let info = app.app().userinfo(string(v, "access_token")?).await?;
    let profile = serde_json::to_value(info.account).map_err(|_| internal())?;
    save_identity(app, &profile, None).await?;
    sqlx::query("INSERT INTO sessions(hash,owner,tokens,created_at,expires_at,accounts) VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT(hash) DO NOTHING")
        .bind(hash(token))
        .bind(string(&profile, "uuid")?)
        .bind(app.seal(v)?)
        .bind(now())
        .bind(expiry(v))
        .bind(&app.config.endpoints.accounts_backend)
        .execute(&app.db)
        .await?;
    Ok(profile)
}
/// Sign-in only ever returns to a page of this site. Browsers read `\` as `/` and skip control characters. An address has
/// no spaces or letters like é in it: browsers write those as %20 and %C3%A9.
fn own_page(path: &str) -> bool {
    path.starts_with('/') && !path.starts_with("//") && path.len() <= 2_000 && path.bytes().all(|b| b.is_ascii_graphic() && b != b'\\')
}
/// The full address of a page of this site: only ever our own address, with a checked path behind it.
fn page(pages: &str, path: &str) -> String {
    format!("{pages}{}", if own_page(path) { path } else { "/" })
}
/// The start of the name of a browser's cookies for the sign-ins it has open. Over https, `__Host-` makes browsers refuse one
/// that another address under our domain tries to set.
fn login_cookies(app: &App) -> &'static str {
    if app.config.endpoints.pages.starts_with("https://") { "__Host-sp_login_" } else { "sp_login_" }
}
/// Each sign-in has its own cookie, so two tabs don't get in each other's way.
fn login_cookie(app: &App, flow: &str) -> String {
    format!("{}{}", login_cookies(app), &flow[..16])
}
async fn start(State(app): State<App>, h: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Result<Response> {
    // `browser` proves at the end that it is the same browser. It is only ever in the cookie; `state` is in addresses.
    let (state, pkce, token, browser) = (random(), pkce_pair(), random(), random());
    let mut asked = AuthorizeParams::new(APP_ID, format!("{}/auth/callback", app.config.endpoints.pages))
        .scopes(["profile", "email", "timezone"])
        .state(&state)
        .pkce(&pkce);
    asked.prompt = q.get("prompt").filter(|p| matches!(p.as_str(), "login" | "select_account")).cloned();
    let url = app.accounts.authorize_url(&asked).await?;
    let return_to = q.get("return_to").filter(|p| own_page(p)).cloned().unwrap_or("/".into());
    let flow = hash(&state);
    sqlx::query("INSERT INTO oauth_flows(state_hash,verifier,session_token,return_to,created_at,browser_hash) VALUES($1,$2,$3,$4,$5,$6)")
        .bind(&flow)
        .bind(app.seal(&json!({"verifier":pkce.verifier}))?)
        .bind(app.seal(&json!({"token":token}))?)
        .bind(return_to)
        .bind(now())
        .bind(hash(&browser))
        .execute(&app.db)
        .await?;
    let mut r = Redirect::to(url.as_str()).into_response();
    r.headers_mut().append("set-cookie", set_cookie(&app, &login_cookie(&app, &flow), &browser, SIGN_IN_SECONDS).parse().map_err(|_| internal())?);
    // Browsers send the oldest first.
    let sent = header(&h, "cookie").unwrap_or_default();
    let open: Vec<_> = sent.split(';').filter_map(|c| Some(c.trim().split_once('=')?.0)).filter(|name| name.starts_with(login_cookies(&app))).collect();
    for name in open.iter().rev().skip(OPEN_SIGN_INS - 1) {
        r.headers_mut().append("set-cookie", set_cookie(&app, name, "", 0).parse().map_err(|_| internal())?);
    }
    Ok(r)
}
/// Makes the session of a sign-in that comes back from Accounts, once, whichever copies the browser reaches.
/// Answers the page to return to, and the session's token to the one request that finished it. The browser may ask again: it
/// has its session already, so it only gets the page. `browser` is what its cookie for this sign-in holds.
async fn finish_sign_in(app: &App, flow: &str, browser: &str, code: Option<String>) -> Result<(Option<String>, String)> {
    let mut mine = None;
    for _ in 0..150 {
        let row = sqlx::query("SELECT verifier,session_token,return_to,finished,browser_hash FROM oauth_flows WHERE state_hash=$1 AND created_at>$2")
            .bind(flow)
            .bind(now() - SIGN_IN_SECONDS)
            .fetch_optional(&app.db)
            .await?
            .ok_or_else(|| Error::new(400, "expired_state", "This sign-in expired. Start again."))?;
        // Empty in a row of the version before this one.
        if !razorpay::same(&hash(browser), row.get::<Option<&str>, _>("browser_hash").unwrap_or_default()) {
            return Err(not_this_browser());
        }
        if row.get::<bool, _>("finished") {
            if let Some(lease) = mine {
                app.give_back(lease).await;
            }
            return Ok((None, row.get("return_to")));
        }
        let saved = app.unseal(row.get("session_token"))?;
        let token = string(&saved, "token")?.to_owned();
        let code = code.as_deref().ok_or_else(|| Error::new(400, "sign_in_cancelled", "Sign-in was cancelled. Please try again."))?;
        if mine.is_none() {
            // The browser may ask twice, and reach two copies. One finishes it, the other waits for that. No connection is held.
            mine = app.lease(&format!("sign-in:{flow}"), 45).await?;
            if mine.is_none() {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            continue;
        }
        let verifier = app.unseal(row.get("verifier"))?;
        let made = async {
            let response = app
                .app()
                .exchange_code_with_key(
                    code,
                    &format!("{}/auth/callback", app.config.endpoints.pages),
                    Some(string(&verifier, "verifier")?),
                    &format!("payments-code:{}", hash(code)),
                )
                .await?;
            store_session(app, &token, &serde_json::to_value(response).map_err(|_| internal())?).await?;
            // A lease can run out while Accounts is slow. So the row decides who was first, and forgets the token.
            let first = sqlx::query("UPDATE oauth_flows SET finished=true,session_token='' WHERE state_hash=$1 AND NOT finished").bind(flow).execute(&app.db).await?;
            Ok((first.rows_affected() == 1).then_some(token))
        }
        .await;
        if let Some(lease) = mine {
            app.give_back(lease).await;
        }
        return made.map(|token| (token, row.get("return_to")));
    }
    Err(Error::new(503, "accounts_unavailable", "Silicon Accounts could not be reached, so nothing was changed.").hint("Restart sign-in."))
}
fn not_this_browser() -> Error {
    Error::new(400, "invalid_state", "This browser did not start this sign-in, or started it before an update. Start again.")
}
async fn callback(State(app): State<App>, h: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Result<Response> {
    let state = q.get("state").ok_or_else(|| Error::new(400, "invalid_state", "Restart sign-in."))?;
    let flow = hash(state);
    let browser = cookie(&h, &login_cookie(&app, &flow)).ok_or_else(not_this_browser)?;
    let (mine, code) = (app.clone(), q.get("code").cloned());
    // On its own task: the code works once, so a browser that hangs up must not lose what it was exchanged for.
    let (token, return_to) = app.life.spawn(async move { finish_sign_in(&mine, &flow, &browser, code).await }).await.unwrap_or_else(|_| Err(internal()))?;
    let mut r = Redirect::to(&page(&app.config.endpoints.pages, &return_to)).into_response();
    let Some(token) = token.as_deref() else { return Ok(r) };
    // The account that was signed in until now stays on this browser, to switch back to.
    let kept = others(&app, cookie(&h, COOKIE).into_iter().chain(remembered(&h)).collect(), token).await?;
    set_accounts(&app, &mut r, token, kept.iter().map(|(t, _)| t.as_str()))?;
    Ok(r)
}
/// Gives this browser its own cookies once more and returns to a page. The page opens this after switching accounts:
/// Safari keeps a cookie from an answer to a page for 7 days only, but one from an address it opened as long as we say.
async fn keep(State(app): State<App>, h: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Result<Response> {
    let mut r = Redirect::to(&page(&app.config.endpoints.pages, q.get("return_to").map_or("/", String::as_str))).into_response();
    if let Some(token) = cookie(&h, COOKIE) {
        set_accounts(&app, &mut r, &token, remembered(&h).iter().map(String::as_str))?;
    }
    Ok(r)
}
fn remembered(h: &HeaderMap) -> Vec<String> {
    cookie(h, OTHERS).unwrap_or_default().split('.').filter(|t| !t.is_empty()).map(str::to_owned).collect()
}
/// Of these session tokens, the ones still signed in: one per account, never `current`'s own account. (token, account uuid)
async fn others(app: &App, tokens: Vec<String>, current: &str) -> Result<Vec<(String, String)>> {
    let owner = |token: String| async move {
        sqlx::query_scalar::<_, String>("SELECT owner FROM sessions WHERE hash=$1 AND accounts=$2 AND NOT revoked")
            .bind(hash(&token)).bind(&app.config.endpoints.accounts_backend).fetch_optional(&app.db).await
    };
    let mine = owner(current.to_owned()).await?;
    let mut kept: Vec<(String, String)> = vec![];
    for token in tokens.into_iter().filter(|t| t != current).take(8) {
        if let Some(uuid) = owner(token.clone()).await?
            && Some(&uuid) != mine.as_ref()
            && !kept.iter().any(|(_, other)| *other == uuid)
        {
            kept.push((token, uuid));
        }
    }
    Ok(kept)
}
fn set_accounts<'a>(app: &App, r: &mut Response, current: &str, rest: impl Iterator<Item = &'a str>) -> Result<()> {
    let rest = rest.collect::<Vec<_>>().join(".");
    for (name, value, age) in [(COOKIE, current, COOKIE_SECONDS), (OTHERS, rest.as_str(), if rest.is_empty() { 0 } else { COOKIE_SECONDS })] {
        r.headers_mut().append("set-cookie", set_cookie(app, name, value, age).parse().map_err(|_| internal())?);
    }
    Ok(())
}
/// The other accounts signed in on this browser, as the account switcher lists them.
async fn accounts(State(app): State<App>, h: HeaderMap) -> Result<Json<Value>> {
    let current = cookie(&h, COOKIE).ok_or_else(|| Error::new(401, "sign_in_required", "Sign in to Silicon Payments."))?;
    let mut list = vec![];
    for (_, uuid) in others(&app, remembered(&h), &current).await? {
        list.extend(sqlx::query_scalar::<_, Value>("SELECT profile FROM identities WHERE uuid=$1").bind(uuid).fetch_optional(&app.db).await?.map(endpoints::photos));
    }
    Ok(Json(json!({"accounts":list})))
}
/// Makes another signed-in account the current one. Both stay signed in.
async fn switch(State(app): State<App>, h: HeaderMap, Json(body): Json<Value>) -> Result<Response> {
    let current = cookie(&h, COOKIE).ok_or_else(|| Error::new(401, "sign_in_required", "Sign in to Silicon Payments."))?;
    let kept = others(&app, remembered(&h), &current).await?;
    let Some((token, _)) = kept.iter().find(|(_, uuid)| Some(uuid.as_str()) == body["account_uuid"].as_str()) else {
        return Err(Error::new(409, "sign_in_ended", "That account's sign-in has ended.").hint("Sign in to it again with Add another account."));
    };
    let mut r = Json(json!({"switched":true})).into_response();
    set_accounts(&app, &mut r, token, std::iter::once(current.as_str()).chain(kept.iter().map(|(t, _)| t.as_str()).filter(|t| t != token)))?;
    Ok(r)
}
/// `silicon-payments login --slt TOKEN`: a single-use token from Silicon Accounts becomes a session.
async fn slt(State(app): State<App>, Json(body): Json<Value>) -> Result<Json<Value>> {
    let slt = string(&body, "slt")?;
    let response = app.app().exchange_slt_with_key(slt, &format!("payments-slt:{}", hash(slt))).await.map_err(|e| {
        if e.is_code("invalid_grant") {
            Error::new(401, "invalid_slt", "That single-use token is not valid for Silicon Payments, was already used, or is older than 2 minutes.")
                .hint("Get a new one with `silicon-accounts login --app silicon-payments` and use it straight away.")
        } else {
            e.into()
        }
    })?;
    let value = serde_json::to_value(response).map_err(|_| internal())?;
    // A lost response recovers the same session, never a second owner of the refresh token.
    let token = hash(&format!("{}:{slt}", STANDARD.encode(&app.config.key)));
    let profile = store_session(&app, &token, &value).await?;
    Ok(Json(json!({"session_token":token,"account":public_profile(&profile)})))
}
async fn me(State(app): State<App>, h: HeaderMap) -> Result<Json<Value>> {
    let a = actor(&app, &h).await?;
    Ok(Json(json!({"authenticated":true,"account":public_profile(&a.profile),"kind":a.kind(),
        "custodian": match &a.custodian { Some(c) => json!({"uuid":c,"id":label(&app.db,c).await}), None => Value::Null },
        "org": a.org.as_ref().map(|o| json!({"org_id":o.id,"name":o.name,"admin":o.admin})),
        "admin":a.admin,"app_id":APP_ID})))
}
async fn logout(State(app): State<App>, h: HeaderMap) -> Result<Response> {
    let token = session_token(&h).ok_or_else(|| Error::new(401, "sign_in_required", "No session to sign out."))?;
    // Signing out of a browser ends every account signed in on it.
    for token in std::iter::once(token).chain(remembered(&h)) {
        let session = hash(&token);
        if let Ok(v) = tokens(&app, &session).await
            && let Ok(access) = string(&v, "access_token")
        {
            let _ = app.app().revoke(access).await;
        }
        // The local session ends even when Accounts cannot be reached or has already ended it.
        sqlx::query("UPDATE sessions SET revoked=true WHERE hash=$1").bind(&session).execute(&app.db).await?;
    }
    let mut r = Json(json!({"signed_out":true})).into_response();
    for name in [COOKIE, OTHERS] {
        r.headers_mut().append("set-cookie", set_cookie(&app, name, "", 0).parse().map_err(|_| internal())?);
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::{Method, RequestBuilder, Response};

    const PAGES: &str = "https://payments.example.test";
    /// Nobody of these may read an answer.
    const OTHERS: [&str; 8] = [
        "null", "https://evil.example", "https://payments.example.test.evil.example", "https://evilpayments.example.test", "https://a.payments.example.test",
        "http://payments.example.test", "https://payments.example.test:8443", "https://backend.payments.example.test",
    ];

    /// The whole server on a free port. Its database, Accounts and Razorpay don't answer.
    async fn server() -> impl Fn(Method, &str) -> RequestBuilder {
        let router = router(app_without_neighbours(PAGES));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(axum::serve(listener, router).into_future());
        let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
        move |method, path| client.request(method, format!("http://{address}{path}"))
    }
    fn says<'a>(answer: &'a Response, name: &str) -> Option<&'a str> {
        answer.headers().get(name).map(|v| v.to_str().unwrap())
    }
    fn cors(answer: &Response) -> usize {
        answer.headers().keys().filter(|name| name.as_str().starts_with("access-control-")).count()
    }

    #[tokio::test]
    async fn only_the_sites_own_pages_read_answers() {
        let ask = server().await;
        // An answer, an unknown address, a missing sign-in and a refused change: errors have to be readable too.
        for (method, path, status) in [(Method::GET, "/v1/meta", 200), (Method::GET, "/v1/nothing", 404), (Method::GET, "/v1/me", 401), (Method::POST, "/v1/topups", 400)] {
            let answer = ask(method.clone(), path).header("origin", PAGES).send().await.unwrap();
            assert_eq!(answer.status().as_u16(), status, "{path}");
            assert_eq!((says(&answer, "access-control-allow-origin"), says(&answer, "access-control-allow-credentials"), says(&answer, "vary")), (Some(PAGES), Some("true"), Some("Origin")), "{path}");
            assert_eq!(says(&answer, "cache-control"), Some("no-store"), "{path}");
            for other in OTHERS {
                let answer = ask(method.clone(), path).header("origin", other).send().await.unwrap();
                assert_eq!((cors(&answer), says(&answer, "vary")), (0, Some("Origin")), "{path} from {other}");
            }
            let answer = ask(method, path).send().await.unwrap();
            assert_eq!((cors(&answer), says(&answer, "vary")), (0, Some("Origin")), "{path} without an origin");
        }
    }
    #[tokio::test]
    async fn only_the_sites_own_pages_may_ask_first() {
        let ask = server().await;
        let first = |origin: &'static str, path| ask(Method::OPTIONS, path).header("origin", origin).header("access-control-request-method", "PUT").header("access-control-request-headers", "content-type,idempotency-key");
        let answer = first(PAGES, "/v1/budgets/si:nova").send().await.unwrap();
        assert_eq!(answer.status(), 204);
        for (name, value) in [
            ("access-control-allow-origin", PAGES), ("access-control-allow-credentials", "true"), ("access-control-allow-methods", "GET, POST, PUT, PATCH, DELETE"),
            ("access-control-allow-headers", "content-type, idempotency-key"), ("access-control-max-age", "7200"), ("vary", "Origin"),
        ] {
            assert_eq!(says(&answer, name), Some(value), "{name}");
        }
        for other in OTHERS {
            let answer = first(other, "/v1/budgets/si:nova").send().await.unwrap();
            assert_eq!((answer.status().as_u16(), cors(&answer), says(&answer, "vary")), (405, 0, Some("Origin")), "{other}");
        }
    }
    #[tokio::test]
    async fn a_change_with_the_cookie_still_comes_only_from_the_site() {
        let ask = server().await;
        let change = |origin: Option<&'static str>| {
            let change = ask(Method::POST, "/v1/reports").header("cookie", "sp_session=made-up").json(&json!({"message":"x"}));
            origin.into_iter().fold(change, |change, origin| change.header("origin", origin))
        };
        for (origin, code) in OTHERS.map(|other| (Some(other), "invalid_origin")).into_iter().chain([(None, "origin_required")]) {
            let answer = change(origin).send().await.unwrap();
            assert_eq!((answer.status().as_u16(), cors(&answer)), (403, 0), "{origin:?}");
            assert_eq!(answer.json::<Value>().await.unwrap()["error"]["code"], code, "{origin:?}");
        }
        // Let through, it is stopped by the next check.
        let answer = change(Some(PAGES)).send().await.unwrap();
        assert_eq!(answer.json::<Value>().await.unwrap()["error"]["code"], "idempotency_key_required");
    }
    #[tokio::test]
    async fn what_no_page_calls_stays_closed_to_pages() {
        let ask = server().await;
        for (method, path) in [(Method::POST, "/v1/razorpay/webhook"), (Method::OPTIONS, "/v1/razorpay/webhook"), (Method::POST, "/v1/auth/slt"), (Method::POST, "/v1/dev/tick"), (Method::GET, "/v1/auth/keep"), (Method::GET, "/healthz")] {
            let answer = ask(method, path).header("origin", PAGES).header("access-control-request-method", "POST").send().await.unwrap();
            assert_eq!((cors(&answer), says(&answer, "vary")), (0, None), "{path}");
        }
        // Razorpay sends no origin and no cookie, and gets as far as its signature.
        let answer = ask(Method::POST, "/v1/razorpay/webhook").body("{}").send().await.unwrap();
        assert!(says(&answer, "set-cookie").is_none());
        let status = answer.status();
        assert_eq!((status.as_u16(), answer.json::<Value>().await.unwrap()["error"]["code"].as_str().unwrap()), (400, "invalid_signature"));
    }
    #[tokio::test]
    async fn keeping_the_cookies_returns_only_to_this_site() {
        let ask = server().await;
        for (asked, page) in [("/checkout/chk_1?x=1", "/checkout/chk_1?x=1"), ("//evil.example", "/"), ("https://evil.example", "/"), ("/\\evil.example", "/"), ("@evil.example", "/"), (".evil.example", "/")] {
            let answer = ask(Method::GET, "/v1/auth/keep").query(&[("return_to", asked)]).header("cookie", "sp_session=one; sp_accounts=two.three").send().await.unwrap();
            assert_eq!((answer.status().as_u16(), says(&answer, "location")), (303, Some(format!("{PAGES}{page}").as_str())), "{asked}");
            let set: Vec<_> = answer.headers().get_all("set-cookie").iter().map(|v| v.to_str().unwrap()).collect();
            assert_eq!(set, ["sp_session=one; Path=/; HttpOnly; SameSite=Lax; Max-Age=77760000; Secure", "sp_accounts=two.three; Path=/; HttpOnly; SameSite=Lax; Max-Age=77760000; Secure"]);
        }
        let answer = ask(Method::GET, "/v1/auth/keep").send().await.unwrap();
        assert_eq!((says(&answer, "location"), says(&answer, "set-cookie")), (Some("https://payments.example.test/"), None));
    }
    #[tokio::test]
    async fn only_a_read_is_started_again_before_it_changes_something() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static RUNS: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
        async fn reads() -> Result<&'static str> {
            RUNS[0].fetch_add(1, Ordering::Relaxed);
            Ok("read")
        }
        async fn has_to_change() -> Result<&'static str> {
            RUNS[1].fetch_add(1, Ordering::Relaxed);
            before_changing()?;
            Ok("changed")
        }
        async fn unmarked() -> Result<&'static str> {
            RUNS[2].fetch_add(1, Ordering::Relaxed);
            before_changing()?;
            Ok("changed")
        }
        let router = Router::new().route("/reads", read(reads)).route("/changes", read(has_to_change).post(unmarked)).route("/unmarked", get(unmarked));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(axum::serve(listener, router.with_state(app_without_neighbours(PAGES))).into_future());
        let client = reqwest::Client::new();
        for (method, path, says, runs) in [(Method::GET, "reads", "read", [1, 0, 0]), (Method::GET, "changes", "changed", [1, 2, 0]), (Method::GET, "unmarked", "changed", [1, 2, 1]), (Method::POST, "changes", "changed", [1, 2, 2])] {
            let answer = client.request(method, format!("http://{address}/{path}")).send().await.unwrap();
            assert_eq!((answer.status().as_u16(), answer.text().await.unwrap().as_str()), (200, says), "{path}");
            assert_eq!(RUNS.each_ref().map(|n| n.load(Ordering::Relaxed)), runs, "{path}");
        }
    }
    #[test]
    fn sign_in_returns_only_to_this_site() {
        for ok in ["/", "/checkout/chk_1", "/budgets?for=si:nova"] {
            assert!(own_page(ok), "{ok}");
            assert_eq!(page(PAGES, ok), format!("{PAGES}{ok}"));
        }
        for bad in [
            "",
            "https://evil.example",
            "//evil.example",
            "/\\evil.example",
            "/\t/evil.example",
            "/a\r\nb",
            "/a\x7fb",
            "/a b",
            "/é",
            "@evil.example",
            ".evil.example",
            ":pw@evil.example",
            &format!("/{}", "a".repeat(2_000)),
        ] {
            assert!(!own_page(bad), "{bad}");
            assert_eq!(page(PAGES, bad), format!("{PAGES}/"), "{bad}");
        }
    }

    mod flow_tests {
        use super::*;
        use std::collections::HashSet;
        use std::sync::Mutex;
        use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

        #[derive(Default)]
        struct AccountsState {
            exchanges: Vec<(String, Option<String>)>,
            used_codes: HashSet<String>,
            answers: HashMap<String, Value>,
            tokens: HashMap<String, Value>,
            drop_replies: AtomicUsize,
            exchange_delay_ms: AtomicU64,
        }
        impl AccountsState {
            fn account(name: &str) -> Value {
                let bytes: [u8; 16] = Sha256::digest(format!("{name}.example"))[..16].try_into().unwrap();
                let uuid = uuid::Uuid::from_bytes(bytes).to_string();
                json!({
                    "uuid": uuid,
                    "id": format!("c:{name}"),
                    "kind": "carbon",
                    "display_name": name,
                    "pfp_url": format!("https://photos.example/{name}.png"),
                    "email": format!("{name}@example.test"),
                    "status": "active",
                })
            }
        }

        async fn start_mock_accounts() -> (String, Arc<Mutex<AccountsState>>) {
            let state = Arc::new(Mutex::new(AccountsState::default()));
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let base_disc = base.clone();
            let app = Router::new()
                .route(
                    "/.well-known/openid-configuration",
                    get(move || {
                        let base = base_disc.clone();
                        async move {
                            Json(json!({
                                "issuer": "https://accounts.example",
                                "authorization_endpoint": "https://accounts.example/authorize",
                                "token_endpoint": format!("{base}/v1/oauth/token"),
                                "userinfo_endpoint": format!("{base}/v1/userinfo"),
                                "introspection_endpoint": format!("{base}/v1/oauth/introspect"),
                                "jwks_uri": format!("{base}/.well-known/jwks.json"),
                            }))
                        }
                    }),
                )
                .route("/.well-known/jwks.json", get(|| async { Json(json!({"keys": []})) }))
                .route("/v1/events/stream", get(|| async { StatusCode::SERVICE_UNAVAILABLE }))
                .route(
                    "/v1/oauth/token",
                    post({
                        let state = state.clone();
                        move |headers: HeaderMap, body: String| {
                            let state = state.clone();
                            async move {
                                let form: HashMap<String, String> = url::form_urlencoded::parse(body.as_bytes()).into_owned().collect();
                                let key = headers.get("idempotency-key").and_then(|v| v.to_str().ok()).map(str::to_owned);
                                let code = form.get("code").cloned().unwrap_or_default();
                                let delay = {
                                    let mut s = state.lock().unwrap();
                                    s.exchanges.push((code.clone(), key.clone()));
                                    s.exchange_delay_ms.load(Ordering::Relaxed)
                                };
                                if delay > 0 {
                                    tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                                }
                                let mut s = state.lock().unwrap();
                                let reply = if let Some(cached) = key.as_ref().and_then(|k| s.answers.get(k).cloned()) {
                                    cached
                                } else {
                                    if code.is_empty() || s.used_codes.contains(&code) {
                                        return (StatusCode::BAD_REQUEST, Json(json!({"error":"invalid_grant","error_description":"Code already used."}))).into_response();
                                    }
                                    s.used_codes.insert(code.clone());
                                    let name = code.split('-').nth(1).unwrap_or("asha");
                                    let account = AccountsState::account(name);
                                    // The client reads a signed token itself. One that starts like this it always asks about.
                                    let access = format!("sar_{}", random());
                                    let refresh = format!("ref_{}", random());
                                    s.tokens.insert(access.clone(), account);
                                    let reply = json!({
                                        "access_token": access,
                                        "token_type": "Bearer",
                                        "expires_in": 1800,
                                        "access_token_expires_at": (chrono::Utc::now() + chrono::Duration::seconds(1800)).to_rfc3339(),
                                        "refresh_token": refresh,
                                    });
                                    if let Some(k) = key {
                                        s.answers.insert(k, reply.clone());
                                    }
                                    reply
                                };
                                if s.drop_replies.load(Ordering::Relaxed) > 0 {
                                    s.drop_replies.fetch_sub(1, Ordering::Relaxed);
                                    return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"error":{"code":"unavailable","message":"Dropped reply"}}))).into_response();
                                }
                                Json(reply).into_response()
                            }
                        }
                    }),
                )
                .route(
                    "/v1/oauth/introspect",
                    post({
                        let state = state.clone();
                        move |body: String| {
                            let state = state.clone();
                            async move {
                                let form: HashMap<String, String> = url::form_urlencoded::parse(body.as_bytes()).into_owned().collect();
                                let tok = form.get("token").map(String::as_str).unwrap_or_default();
                                let s = state.lock().unwrap();
                                if let Some(acct) = s.tokens.get(tok) {
                                    Json(json!({"active": true, "sub": acct["uuid"], "exp": chrono::Utc::now().timestamp() + 1800, "token_type": "access_token"}))
                                } else {
                                    Json(json!({"active": false}))
                                }
                            }
                        }
                    }),
                )
                .route(
                    "/v1/oauth/revoke",
                    post({
                        let state = state.clone();
                        move |body: String| {
                            let state = state.clone();
                            async move {
                                let form: HashMap<String, String> = url::form_urlencoded::parse(body.as_bytes()).into_owned().collect();
                                if let Some(tok) = form.get("token") {
                                    state.lock().unwrap().tokens.remove(tok);
                                }
                                Json(json!({}))
                            }
                        }
                    }),
                )
                .route(
                    "/v1/userinfo",
                    get({
                        let state = state.clone();
                        move |headers: HeaderMap| {
                            let state = state.clone();
                            async move {
                                let tok = headers.get("authorization").and_then(|v| v.to_str().ok()).and_then(|s| s.strip_prefix("Bearer ")).unwrap_or_default();
                                let s = state.lock().unwrap();
                                if let Some(acct) = s.tokens.get(tok) {
                                    Json(acct.clone()).into_response()
                                } else {
                                    (StatusCode::UNAUTHORIZED, Json(json!({"error":{"code":"invalid_token","message":"Sign in."}}))).into_response()
                                }
                            }
                        }
                    }),
                );
            tokio::spawn(axum::serve(listener, app).into_future());
            (base, state)
        }

        /// A new database for each test, so they can run side by side and never touch a table that was there.
        async fn test_db() -> PgPool {
            let url = std::env::var("PAYMENTS_TEST_DATABASE_URL").expect("Set PAYMENTS_TEST_DATABASE_URL to a disposable Postgres server");
            let options: sqlx::postgres::PgConnectOptions = url.parse().unwrap();
            let server = sqlx::postgres::PgPoolOptions::new().max_connections(1).connect_with(options.clone()).await.unwrap();
            let name = format!("signin_{}", &random()[..20]);
            sqlx::query(sqlx::AssertSqlSafe(format!("CREATE DATABASE {name}"))).execute(&server).await.unwrap();
            let db = sqlx::postgres::PgPoolOptions::new().max_connections(10).connect_with(options.database(&name)).await.unwrap();
            MIGRATIONS.run(&db).await.unwrap();
            db
        }

        async fn spawn_copy(db: PgPool, accounts_url: &str) -> String {
            let endpoints = endpoints::Endpoints::read(|name| match name {
                "SILICON_PAYMENTS_URL" => Some(PAGES.to_owned()),
                "SILICON_ACCOUNTS_BACKEND_URL" => Some(accounts_url.to_owned()),
                "PAYMENTS_ENVIRONMENT" => Some("development".to_owned()),
                _ => None,
            })
            .unwrap();
            let accounts = AccountsClient::builder()
                .base_url(accounts_url)
                .allow_insecure_http(true)
                .timeout(std::time::Duration::from_secs(5))
                .build()
                .unwrap();
            let app = App {
                sign_ins: TokenChecker::new(accounts.clone(), APP_ID, "test-secret"),
                accounts,
                http: reqwest::Client::new(),
                db,
                config: Arc::new(Config {
                    app_secret: "test-secret".into(),
                    endpoints,
                    postmark_token: String::new(),
                    postmark_url: "http://127.0.0.1:9".into(),
                    environment: "development".into(),
                    delivery: "local".into(),
                    admins: vec![],
                    key: vec![7; 32],
                    rzp_key_id: String::new(),
                    gstin: String::new(),
                    legal_name: String::new(),
                    address: String::new(),
                    rzp_key_secret: "made-up".into(),
                    rzp_webhook_secret: "made-up".into(),
                    rzp_url: "http://127.0.0.1:9".into(),
                    fx_url: "http://127.0.0.1:9".into(),
                }),
                life: pod::Life::new(),
            };
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = format!("http://{}", listener.local_addr().unwrap());
            tokio::spawn(axum::serve(listener, router(app)).into_future());
            addr
        }

        fn client() -> reqwest::Client {
            reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap()
        }

        fn set_cookies(resp: &Response) -> Vec<(String, String, String)> {
            resp.headers()
                .get_all("set-cookie")
                .iter()
                .map(|v| {
                    let full = v.to_str().unwrap().to_owned();
                    let pair = full.split(';').next().unwrap();
                    let (k, val) = pair.split_once('=').unwrap();
                    (k.to_owned(), val.to_owned(), full)
                })
                .collect()
        }

        fn find_cookie(resp: &Response, name: &str) -> Option<String> {
            set_cookies(resp).into_iter().find(|(k, _, _)| k == name).map(|(_, v, _)| v)
        }

        fn state_from(resp: &Response) -> String {
            let loc = url::Url::parse(says(resp, "location").unwrap()).unwrap();
            loc.query_pairs().find(|(k, _)| k == "state").unwrap().1.into_owned()
        }

        fn start_cookie(resp: &Response) -> (String, String) {
            let cookies = set_cookies(resp);
            let (name, val, _) = cookies.into_iter().next().expect("start must set a login cookie");
            (name, val)
        }

        #[tokio::test]
        #[ignore = "needs PAYMENTS_TEST_DATABASE_URL"]
        async fn each_sign_in_finishes_once() {
            let db = test_db().await;
            let (accounts_url, accounts) = start_mock_accounts().await;
            let base = spawn_copy(db.clone(), &accounts_url).await;
            let http = client();

            let started = http.get(format!("{base}/v1/auth/start?return_to=/history?mode=test")).send().await.unwrap();
            assert_eq!(started.status(), 303);
            let state = state_from(&started);
            let (login_name, login_val) = start_cookie(&started);
            let cb_url = format!("{base}/v1/auth/callback?state={state}&code=code-asha-once1");

            // First callback finishes sign-in and issues sp_session once.
            let first = http.get(&cb_url).header("cookie", format!("{login_name}={login_val}")).send().await.unwrap();
            assert_eq!(first.status(), 303);
            assert_eq!(says(&first, "location"), Some("https://payments.example.test/history?mode=test"));
            let session = find_cookie(&first, COOKIE).expect("first callback sets session cookie");
            assert!(!session.is_empty());

            // Repeating the finished callback with the same login cookie never sets sp_session again.
            let repeat = http.get(&cb_url).header("cookie", format!("{login_name}={login_val}")).send().await.unwrap();
            assert_eq!(repeat.status(), 303);
            assert_eq!(says(&repeat, "location"), Some("https://payments.example.test/history?mode=test"));
            assert!(find_cookie(&repeat, COOKIE).is_none(), "finished sign-in must not issue session cookie again");

            // Reloading the callback URL after the browser already holds sp_session returns to the page with no Set-Cookie.
            let reload = http.get(&cb_url).header("cookie", format!("{login_name}={login_val}; {COOKIE}={session}")).send().await.unwrap();
            assert_eq!(reload.status(), 303);
            assert_eq!(says(&reload, "location"), Some("https://payments.example.test/history?mode=test"));
            assert!(set_cookies(&reload).is_empty(), "reload must not set or clear cookies");

            // The browser is still signed in on the page.
            let me = http.get(format!("{base}/v1/me")).header("cookie", format!("{COOKIE}={session}")).send().await.unwrap();
            assert_eq!(me.status(), 200);
            assert_eq!(me.json::<Value>().await.unwrap()["account"]["id"], "c:asha");

            // Another browser without cookies is refused and gets no cookies.
            let stranger = http.get(&cb_url).send().await.unwrap();
            assert_eq!(stranger.status(), 400);
            assert!(set_cookies(&stranger).is_empty());

            // Only one exchange and one session row exist.
            assert_eq!(accounts.lock().unwrap().exchanges.len(), 1);
            let sessions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sessions").fetch_one(&db).await.unwrap();
            assert_eq!(sessions, 1);
        }

        #[tokio::test]
        #[ignore = "needs PAYMENTS_TEST_DATABASE_URL"]
        async fn browser_cookie_is_separate_from_state() {
            let db = test_db().await;
            let (accounts_url, _) = start_mock_accounts().await;
            let base = spawn_copy(db.clone(), &accounts_url).await;
            let http = client();

            let started = http.get(format!("{base}/v1/auth/start?return_to=/budgets")).send().await.unwrap();
            assert_eq!(started.status(), 303);
            let location = says(&started, "location").unwrap().to_owned();
            let state = state_from(&started);
            let (login_name, login_val) = start_cookie(&started);

            // The cookie holds a separate random secret, never equal to or present in the address.
            assert_ne!(login_val, state, "cookie secret must not equal state");
            assert!(!location.contains(&login_val), "cookie secret must not appear in redirect URL");

            // Only the digest is stored in Postgres, never the raw cookie secret.
            let row_text: String = sqlx::query_scalar("SELECT row_to_json(oauth_flows)::text FROM oauth_flows WHERE state_hash=$1")
                .bind(hash(&state))
                .fetch_one(&db)
                .await
                .unwrap();
            assert!(!row_text.contains(&login_val), "raw cookie secret must not be stored in database");
            assert!(row_text.contains(&hash(&login_val)), "digest of cookie secret must be stored in database");

            let cb_url = format!("{base}/v1/auth/callback?state={state}&code=code-asha-sep1");

            // The cookie belongs to this server's address alone, and no other one can set it.
            let sent = says(&started, "set-cookie").unwrap();
            assert!(login_name.starts_with("__Host-") && sent.ends_with("; Path=/; HttpOnly; SameSite=Lax; Max-Age=600; Secure"), "{sent}");

            // Any other value is refused.
            for forged in [format!("{login_name}={state}"), format!("{login_name}={}", random())] {
                let refused = http.get(&cb_url).header("cookie", forged.clone()).send().await.unwrap();
                assert_eq!(refused.status(), 400, "forged cookie {forged} must be refused");
                assert!(find_cookie(&refused, COOKIE).is_none());
                let body = refused.text().await.unwrap();
                assert!(!body.contains(&login_val), "cookie secret must not appear in error body");
            }

            // The real cookie finishes the sign-in.
            let ok = http.get(&cb_url).header("cookie", format!("{login_name}={login_val}")).send().await.unwrap();
            assert_eq!(ok.status(), 303);
            assert!(find_cookie(&ok, COOKIE).is_some());
        }

        #[tokio::test]
        #[ignore = "needs PAYMENTS_TEST_DATABASE_URL"]
        async fn two_tabs_sign_in_without_interfering() {
            let db = test_db().await;
            let (accounts_url, _) = start_mock_accounts().await;
            let base = spawn_copy(db.clone(), &accounts_url).await;
            let http = client();

            // Tab 1 and Tab 2 start sign-in in the same browser.
            let s1 = http.get(format!("{base}/v1/auth/start?return_to=/balance")).send().await.unwrap();
            let (state1, (name1, val1)) = (state_from(&s1), start_cookie(&s1));
            let s2 = http
                .get(format!("{base}/v1/auth/start?return_to=/budgets"))
                .header("cookie", format!("{name1}={val1}"))
                .send()
                .await
                .unwrap();
            let (state2, (name2, val2)) = (state_from(&s2), start_cookie(&s2));
            assert_ne!(name1, name2, "each attempt gets its own cookie");

            // Starting a 3rd and 4th attempt caps the browser at 3 login cookies by clearing the oldest.
            let s3 = http
                .get(format!("{base}/v1/auth/start?return_to=/history"))
                .header("cookie", format!("{name1}={val1}; {name2}={val2}"))
                .send()
                .await
                .unwrap();
            let (name3, val3) = start_cookie(&s3);
            let s4 = http
                .get(format!("{base}/v1/auth/start?return_to=/"))
                .header("cookie", format!("{name1}={val1}; {name2}={val2}; {name3}={val3}"))
                .send()
                .await
                .unwrap();
            let s4_cookies = set_cookies(&s4);
            assert!(s4_cookies.iter().any(|(k, v, full)| k == &name1 && v.is_empty() && full.contains("Max-Age=0")), "4th attempt clears oldest login cookie");

            // Both Tab 1 and Tab 2 finish cleanly with their respective cookies.
            let cb1 = http
                .get(format!("{base}/v1/auth/callback?state={state1}&code=code-asha-tab1"))
                .header("cookie", format!("{name1}={val1}; {name2}={val2}"))
                .send()
                .await
                .unwrap();
            assert_eq!(cb1.status(), 303);
            assert_eq!(says(&cb1, "location"), Some("https://payments.example.test/balance"));
            let tok1 = find_cookie(&cb1, COOKIE).expect("tab 1 sets session");

            let cb2 = http
                .get(format!("{base}/v1/auth/callback?state={state2}&code=code-bela-tab2"))
                .header("cookie", format!("{name2}={val2}; {COOKIE}={tok1}"))
                .send()
                .await
                .unwrap();
            assert_eq!(cb2.status(), 303);
            assert_eq!(says(&cb2, "location"), Some("https://payments.example.test/budgets"));
            let tok2 = find_cookie(&cb2, COOKIE).expect("tab 2 sets session");
            assert_ne!(tok1, tok2);
            assert_eq!(find_cookie(&cb2, super::super::OTHERS).as_deref(), Some(tok1.as_str()));
        }

        #[tokio::test]
        #[ignore = "needs PAYMENTS_TEST_DATABASE_URL"]
        async fn concurrent_callbacks_across_two_copies_make_one_session() {
            let db = test_db().await;
            let (accounts_url, accounts) = start_mock_accounts().await;
            accounts.lock().unwrap().exchange_delay_ms.store(150, Ordering::Relaxed);
            let copy1 = spawn_copy(db.clone(), &accounts_url).await;
            let copy2 = spawn_copy(db.clone(), &accounts_url).await;
            let http = client();

            let started = http.get(format!("{copy1}/v1/auth/start?return_to=/history")).send().await.unwrap();
            let state = state_from(&started);
            let (login_name, login_val) = start_cookie(&started);
            let cookie_hdr = format!("{login_name}={login_val}");

            let mut joins = Vec::new();
            for target in [&copy1, &copy2, &copy1, &copy2] {
                let url = format!("{target}/v1/auth/callback?state={state}&code=code-asha-race1");
                let hdr = cookie_hdr.clone();
                let c = http.clone();
                joins.push(tokio::spawn(async move { c.get(url).header("cookie", hdr).send().await.unwrap() }));
            }
            let mut session_cookies = Vec::new();
            for j in joins {
                let resp = j.await.unwrap();
                assert_eq!(resp.status(), 303);
                assert_eq!(says(&resp, "location"), Some("https://payments.example.test/history"));
                if let Some(tok) = find_cookie(&resp, COOKIE) {
                    session_cookies.push(tok);
                }
            }
            assert_eq!(session_cookies.len(), 1, "exactly one concurrent callback may issue sp_session");
            assert_eq!(accounts.lock().unwrap().exchanges.len(), 1, "Accounts code exchange runs once");
            let sessions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sessions").fetch_one(&db).await.unwrap();
            assert_eq!(sessions, 1);
        }

        #[tokio::test]
        #[ignore = "needs PAYMENTS_TEST_DATABASE_URL"]
        async fn a_lease_that_ran_out_still_makes_one_session() {
            let db = test_db().await;
            let (accounts_url, accounts) = start_mock_accounts().await;
            accounts.lock().unwrap().exchange_delay_ms.store(1_000, Ordering::Relaxed);
            let (copy1, copy2) = (spawn_copy(db.clone(), &accounts_url).await, spawn_copy(db.clone(), &accounts_url).await);
            let http = client();
            let started = http.get(format!("{copy1}/v1/auth/start")).send().await.unwrap();
            let (state, (name, val)) = (state_from(&started), start_cookie(&started));
            let ask = |copy: &str| http.get(format!("{copy}/v1/auth/callback?state={state}&code=code-asha-lease1")).header("cookie", format!("{name}={val}")).send();
            let late = async {
                // The first copy is at Accounts by now. Its lease ends, so the second one goes there too.
                while accounts.lock().unwrap().exchanges.is_empty() {
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
                sqlx::query("DELETE FROM leases").execute(&db).await.unwrap();
                ask(&copy2).await
            };
            let (first, second) = tokio::join!(ask(&copy1), late);
            let answers = [first.unwrap(), second.unwrap()];
            assert_eq!(answers.each_ref().map(|a| a.status().as_u16()), [303, 303]);
            assert_eq!(answers.iter().filter(|a| find_cookie(a, COOKIE).is_some()).count(), 1);
            let exchanges = accounts.lock().unwrap().exchanges.clone();
            assert!(exchanges.len() == 2 && exchanges[0] == exchanges[1], "both ask with the same key: {exchanges:?}");
            let sessions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sessions").fetch_one(&db).await.unwrap();
            assert_eq!(sessions, 1);
        }

        #[tokio::test]
        #[ignore = "needs PAYMENTS_TEST_DATABASE_URL"]
        async fn retried_callback_after_lost_accounts_reply_reuses_key() {
            let db = test_db().await;
            let (accounts_url, accounts) = start_mock_accounts().await;
            // Drop enough replies to exhaust client retries on the first browser attempt.
            accounts.lock().unwrap().drop_replies.store(4, Ordering::Relaxed);
            let base = spawn_copy(db.clone(), &accounts_url).await;
            let http = client();

            let started = http.get(format!("{base}/v1/auth/start?return_to=/history")).send().await.unwrap();
            let state = state_from(&started);
            let (login_name, login_val) = start_cookie(&started);
            let cb_url = format!("{base}/v1/auth/callback?state={state}&code=code-asha-lost1");

            let failed = http.get(&cb_url).header("cookie", format!("{login_name}={login_val}")).send().await.unwrap();
            assert_eq!(failed.status(), 503);
            assert!(set_cookies(&failed).is_empty(), "failed attempt must not clear login cookie");

            // Same browser retries after Accounts' reply was lost.
            accounts.lock().unwrap().drop_replies.store(0, Ordering::Relaxed);
            let retried = http.get(&cb_url).header("cookie", format!("{login_name}={login_val}")).send().await.unwrap();
            assert_eq!(retried.status(), 303);
            let tok = find_cookie(&retried, COOKIE).expect("retry finishes sign-in");

            let exchanges = accounts.lock().unwrap().exchanges.clone();
            assert!(exchanges.len() >= 2, "must have retried after lost reply");
            let keys: HashSet<_> = exchanges.iter().map(|(_, k)| k.clone()).collect();
            assert_eq!(keys.len(), 1, "all attempts must send the same Idempotency-Key");
            assert!(keys.into_iter().next().unwrap().is_some());

            let sessions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sessions").fetch_one(&db).await.unwrap();
            assert_eq!(sessions, 1, "retry must not create a second session");

            let me = http.get(format!("{base}/v1/me")).header("cookie", format!("{COOKIE}={tok}")).send().await.unwrap();
            assert_eq!(me.status(), 200);
        }

        #[tokio::test]
        #[ignore = "needs PAYMENTS_TEST_DATABASE_URL"]
        async fn sign_in_from_earlier_version_asks_to_start_again() {
            let db = test_db().await;
            let (accounts_url, _) = start_mock_accounts().await;
            let base = spawn_copy(db.clone(), &accounts_url).await;
            let http = client();

            // Simulate a row inserted by the old server version (no browser_hash / session_hash columns).
            let old_state = random();
            sqlx::query("INSERT INTO oauth_flows(state_hash,verifier,session_token,return_to,created_at) VALUES($1,$2,$3,$4,$5)")
                .bind(hash(&old_state))
                .bind("sealed-verifier")
                .bind("sealed-token")
                .bind("/history")
                .bind(now())
                .execute(&db)
                .await
                .unwrap();

            let resp = http
                .get(format!("{base}/v1/auth/callback?state={old_state}&code=code-asha-old1"))
                .header("cookie", format!("sp_login={old_state}"))
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), 400);
            assert!(set_cookies(&resp).is_empty());
            let body: Value = resp.json().await.unwrap();
            let msg = body["error"]["message"].as_str().unwrap_or_default();
            assert!(msg.contains("Start again"), "{body}");

            // Confirm the old server's SELECT still works on rows created and finished by the new version.
            let started = http.get(format!("{base}/v1/auth/start?return_to=/")).send().await.unwrap();
            let state = state_from(&started);
            let (login_name, login_val) = start_cookie(&started);
            let done = http
                .get(format!("{base}/v1/auth/callback?state={state}&code=code-asha-compat1"))
                .header("cookie", format!("{login_name}={login_val}"))
                .send()
                .await
                .unwrap();
            assert_eq!(done.status(), 303);
            let old_row = sqlx::query("SELECT verifier,session_token,return_to,finished FROM oauth_flows WHERE state_hash=$1")
                .bind(hash(&state))
                .fetch_one(&db)
                .await
                .unwrap();
            assert!(old_row.get::<bool, _>("finished"));
            assert!(old_row.get::<String, _>("session_token").is_empty());
        }

        #[tokio::test]
        #[ignore = "needs PAYMENTS_TEST_DATABASE_URL"]
        async fn callback_return_to_only_accepts_paths_of_the_page() {
            let db = test_db().await;
            let (accounts_url, _) = start_mock_accounts().await;
            let base = spawn_copy(db.clone(), &accounts_url).await;
            let http = client();

            for (idx, (asked, expected)) in [
                ("/checkout/chk_1?x=1", "/checkout/chk_1?x=1"),
                ("//evil.example", "/"),
                ("https://evil.example/path", "/"),
                ("/\\evil.example", "/"),
                ("/é", "/"),
            ]
            .into_iter()
            .enumerate()
            {
                let started = http
                    .get(format!("{base}/v1/auth/start"))
                    .query(&[("return_to", asked)])
                    .send()
                    .await
                    .unwrap();
                assert_eq!(started.status(), 303, "{asked}");
                let state = state_from(&started);
                let (login_name, login_val) = start_cookie(&started);
                let done = http
                    .get(format!("{base}/v1/auth/callback?state={state}&code=code-asha-ret{idx}"))
                    .header("cookie", format!("{login_name}={login_val}"))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(done.status(), 303, "{asked}");
                assert_eq!(says(&done, "location"), Some(format!("{PAGES}{expected}").as_str()), "{asked}");
            }
        }

        #[tokio::test]
        #[ignore = "needs PAYMENTS_TEST_DATABASE_URL"]
        async fn multiple_accounts_can_sign_in_and_switch() {
            let db = test_db().await;
            let (accounts_url, _) = start_mock_accounts().await;
            let base = spawn_copy(db.clone(), &accounts_url).await;
            let http = client();

            // Sign in first account: asha.
            let s1 = http.get(format!("{base}/v1/auth/start?return_to=/")).send().await.unwrap();
            let (state1, (n1, v1)) = (state_from(&s1), start_cookie(&s1));
            let c1 = http
                .get(format!("{base}/v1/auth/callback?state={state1}&code=code-asha-multi1"))
                .header("cookie", format!("{n1}={v1}"))
                .send()
                .await
                .unwrap();
            assert_eq!(c1.status(), 303);
            let tok_asha = find_cookie(&c1, COOKIE).unwrap();
            let me1: Value = http.get(format!("{base}/v1/me")).header("cookie", format!("{COOKIE}={tok_asha}")).send().await.unwrap().json().await.unwrap();
            assert_eq!(me1["account"]["id"], "c:asha");
            let asha_uuid = me1["account"]["uuid"].as_str().unwrap().to_owned();

            // Add second account: bela.
            let s2 = http
                .get(format!("{base}/v1/auth/start?prompt=select_account&return_to=/budgets"))
                .header("cookie", format!("{COOKIE}={tok_asha}"))
                .send()
                .await
                .unwrap();
            let (state2, (n2, v2)) = (state_from(&s2), start_cookie(&s2));
            let cb2_url = format!("{base}/v1/auth/callback?state={state2}&code=code-bela-multi2");
            let c2 = http
                .get(&cb2_url)
                .header("cookie", format!("{COOKIE}={tok_asha}; {n2}={v2}"))
                .send()
                .await
                .unwrap();
            assert_eq!(c2.status(), 303);
            assert_eq!(says(&c2, "location"), Some("https://payments.example.test/budgets"));
            let tok_bela = find_cookie(&c2, COOKIE).unwrap();
            assert_eq!(find_cookie(&c2, super::super::OTHERS).as_deref(), Some(tok_asha.as_str()));

            // Current account is bela; /v1/auth/accounts lists asha.
            let jar_bela = format!("{COOKIE}={tok_bela}; {}={tok_asha}", super::super::OTHERS);
            let me2: Value = http.get(format!("{base}/v1/me")).header("cookie", &jar_bela).send().await.unwrap().json().await.unwrap();
            assert_eq!(me2["account"]["id"], "c:bela");
            let bela_uuid = me2["account"]["uuid"].as_str().unwrap().to_owned();
            let listed: Value = http.get(format!("{base}/v1/auth/accounts")).header("cookie", &jar_bela).send().await.unwrap().json().await.unwrap();
            assert_eq!(listed["accounts"].as_array().unwrap().len(), 1);
            assert_eq!(listed["accounts"][0]["uuid"], asha_uuid);

            // Switch back to asha.
            let switched = http
                .post(format!("{base}/v1/auth/switch"))
                .header("origin", PAGES)
                .header("cookie", &jar_bela)
                .json(&json!({"account_uuid": asha_uuid}))
                .send()
                .await
                .unwrap();
            assert_eq!(switched.status(), 200);
            assert_eq!(find_cookie(&switched, COOKIE).as_deref(), Some(tok_asha.as_str()));
            assert_eq!(find_cookie(&switched, super::super::OTHERS).as_deref(), Some(tok_bela.as_str()));

            // Keep re-issues both cookies and returns to the page.
            let jar_asha = format!("{COOKIE}={tok_asha}; {}={tok_bela}", super::super::OTHERS);
            let kept = http
                .get(format!("{base}/v1/auth/keep?return_to=/history"))
                .header("cookie", &jar_asha)
                .send()
                .await
                .unwrap();
            assert_eq!(kept.status(), 303);
            assert_eq!(says(&kept, "location"), Some("https://payments.example.test/history"));
            assert_eq!(find_cookie(&kept, COOKIE).as_deref(), Some(tok_asha.as_str()));
            assert_eq!(find_cookie(&kept, super::super::OTHERS).as_deref(), Some(tok_bela.as_str()));

            // Current account is asha; /v1/auth/accounts lists bela.
            let me3: Value = http.get(format!("{base}/v1/me")).header("cookie", &jar_asha).send().await.unwrap().json().await.unwrap();
            assert_eq!(me3["account"]["id"], "c:asha");
            let listed2: Value = http.get(format!("{base}/v1/auth/accounts")).header("cookie", &jar_asha).send().await.unwrap().json().await.unwrap();
            assert_eq!(listed2["accounts"][0]["uuid"], bela_uuid);

            // Reloading bela's callback URL while switched to asha redirects cleanly without disturbing the current account.
            let late_reload = http.get(&cb2_url).header("cookie", format!("{n2}={v2}; {jar_asha}")).send().await.unwrap();
            assert_eq!(late_reload.status(), 303);
            assert_eq!(says(&late_reload, "location"), Some("https://payments.example.test/budgets"));
            assert!(set_cookies(&late_reload).is_empty());

            // Signing in as asha again replaces asha's token without duplicating asha in sp_accounts.
            let s3 = http.get(format!("{base}/v1/auth/start?return_to=/")).header("cookie", &jar_asha).send().await.unwrap();
            let (state3, (n3, v3)) = (state_from(&s3), start_cookie(&s3));
            let c3 = http
                .get(format!("{base}/v1/auth/callback?state={state3}&code=code-asha-multi3"))
                .header("cookie", format!("{jar_asha}; {n3}={v3}"))
                .send()
                .await
                .unwrap();
            assert_eq!(c3.status(), 303);
            let tok_asha2 = find_cookie(&c3, COOKIE).unwrap();
            assert_ne!(tok_asha2, tok_asha);
            assert_eq!(find_cookie(&c3, super::super::OTHERS).as_deref(), Some(tok_bela.as_str()));

            // Authorization header always takes precedence over browser cookies.
            let bearer = http
                .get(format!("{base}/v1/me"))
                .header("authorization", format!("Bearer {tok_bela}"))
                .header("cookie", format!("{COOKIE}={tok_asha2}"))
                .send()
                .await
                .unwrap()
                .json::<Value>()
                .await
                .unwrap();
            assert_eq!(bearer["account"]["id"], "c:bela");

            // Logout ends all accounts on the browser.
            let out = http
                .post(format!("{base}/v1/auth/logout"))
                .header("origin", PAGES)
                .header("cookie", format!("{COOKIE}={tok_asha2}; {}={tok_bela}", super::super::OTHERS))
                .json(&json!({}))
                .send()
                .await
                .unwrap();
            assert_eq!(out.status(), 200);
            for tok in [tok_asha2, tok_bela] {
                let dead = http.get(format!("{base}/v1/me")).header("cookie", format!("{COOKIE}={tok}")).send().await.unwrap();
                assert_eq!(dead.status(), 401);
            }
        }
    }
}
