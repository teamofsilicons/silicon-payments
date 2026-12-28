//! Sign-in is Silicon Accounts' job. Every request checks the sign-in with Accounts at that moment,
//! so a revoked sign-in can never spend.
use super::*;
use axum::{
    extract::Query,
    http::HeaderValue,
    response::Redirect,
};
use silicon_accounts_client::{AuthorizeParams, ProofVerification, pkce_pair, types::ProofKind};
use std::collections::HashMap;

pub const SIGN_IN_SECONDS: i64 = 600;
const COOKIE: &str = "sp_session";
/// The other accounts signed in on this browser: their session tokens, joined with dots.
const OTHERS: &str = "sp_accounts";
const COOKIE_SECONDS: i64 = 77_760_000;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/auth/start", get(start))
        .route("/auth/callback", get(callback))
        .route("/v1/auth/slt", post(slt))
        .route("/v1/auth/logout", post(logout))
        .route("/v1/auth/accounts", get(accounts))
        .route("/v1/auth/switch", post(switch))
        .route("/v1/me", get(me))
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

fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    header(headers, "cookie")?.split(';').find_map(|part| {
        let (k, v) = part.trim().split_once('=')?;
        (k == name).then(|| v.to_owned())
    })
}
fn session_token(headers: &HeaderMap) -> Option<String> {
    header(headers, "authorization").and_then(|s| s.strip_prefix("Bearer ")).map(str::to_owned).or_else(|| cookie(headers, COOKIE))
}
/// What identifies the caller for idempotency keys.
pub fn credential(headers: &HeaderMap) -> Option<String> {
    header(headers, "authorization").map(str::to_owned).or_else(|| cookie(headers, COOKIE))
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
                .hint("In a browser open /auth/start. In the CLI run `silicon-payments login --slt TOKEN`.")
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

/// Who is calling. Checked live with Silicon Accounts on every request.
pub async fn actor(app: &App, h: &HeaderMap) -> Result<Actor> {
    let token = session_token(h).ok_or_else(|| {
        Error::new(401, "sign_in_required", "Sign in to Silicon Payments.")
            .hint("In a browser open /auth/start. In the CLI run `silicon-payments login --slt TOKEN`.")
    })?;
    let value = tokens(app, &hash(&token)).await?;
    let access = string(&value, "access_token")?;
    if !app.app().introspect(access).await?.active {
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
/// Sign-in only ever returns to a page of this site. Browsers read `\` as `/` and skip control characters.
fn own_page(path: &str) -> bool {
    path.starts_with('/') && !path.starts_with("//") && path.len() <= 2_000 && !path.contains(|c: char| c == '\\' || c.is_control())
}
async fn start(State(app): State<App>, Query(q): Query<HashMap<String, String>>) -> Result<Response> {
    let (state, pkce, token) = (random(), pkce_pair(), random());
    let mut asked = AuthorizeParams::new(APP_ID, format!("{}/auth/callback", app.config.endpoints.pages))
        .scopes(["profile", "email", "timezone"])
        .state(&state)
        .pkce(&pkce);
    asked.prompt = q.get("prompt").filter(|p| matches!(p.as_str(), "login" | "select_account")).cloned();
    let url = app.accounts.authorize_url(&asked).await?;
    let return_to = q.get("return_to").filter(|p| own_page(p)).cloned().unwrap_or("/".into());
    sqlx::query("INSERT INTO oauth_flows(state_hash,verifier,session_token,return_to,created_at) VALUES($1,$2,$3,$4,$5)")
        .bind(hash(&state))
        .bind(app.seal(&json!({"verifier":pkce.verifier}))?)
        .bind(app.seal(&json!({"token":token}))?)
        .bind(return_to)
        .bind(now())
        .execute(&app.db)
        .await?;
    let mut r = Redirect::to(url.as_str()).into_response();
    r.headers_mut().insert("set-cookie", set_cookie(&app, "sp_login", &state, SIGN_IN_SECONDS).parse().map_err(|_| internal())?);
    Ok(r)
}
/// Makes the session of a sign-in that comes back from Accounts, once, whichever copies the browser reaches.
/// Answers its token and the page to return to.
async fn finish_sign_in(app: &App, flow: &str, code: Option<String>) -> Result<(String, String)> {
    let mut mine = None;
    for _ in 0..150 {
        let row = sqlx::query("SELECT verifier,session_token,return_to,finished FROM oauth_flows WHERE state_hash=$1 AND created_at>$2")
            .bind(flow)
            .bind(now() - SIGN_IN_SECONDS)
            .fetch_optional(&app.db)
            .await?
            .ok_or_else(|| Error::new(400, "expired_state", "This sign-in expired. Start again."))?;
        let saved = app.unseal(row.get("session_token"))?;
        let token = string(&saved, "token")?.to_owned();
        if row.get::<bool, _>("finished") {
            if let Some(lease) = mine {
                app.give_back(lease).await;
            }
            return Ok((token, row.get("return_to")));
        }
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
            sqlx::query("UPDATE oauth_flows SET finished=true WHERE state_hash=$1").bind(flow).execute(&app.db).await?;
            Ok(())
        }
        .await;
        if let Err(e) = made {
            if let Some(lease) = mine {
                app.give_back(lease).await;
            }
            return Err(e);
        }
    }
    Err(Error::new(503, "accounts_unavailable", "Silicon Accounts could not be reached, so nothing was changed.").hint("Restart sign-in."))
}
async fn callback(State(app): State<App>, h: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Result<Response> {
    let state = q.get("state").ok_or_else(|| Error::new(400, "invalid_state", "Restart sign-in."))?;
    if cookie(&h, "sp_login").as_deref() != Some(state) {
        return Err(Error::new(400, "invalid_state", "This sign-in belongs to another browser. Restart sign-in."));
    }
    let (mine, code, flow) = (app.clone(), q.get("code").cloned(), hash(state));
    // On its own task: the code works once, so a browser that hangs up must not lose what it was exchanged for.
    let (token, return_to) = app.life.spawn(async move { finish_sign_in(&mine, &flow, code).await }).await.unwrap_or_else(|_| Err(internal()))?;
    let token = token.as_str();
    // The account that was signed in until now stays on this browser, to switch back to.
    let kept = others(&app, cookie(&h, COOKIE).into_iter().chain(remembered(&h)).collect(), token).await?;
    let mut r = Redirect::to(&return_to).into_response();
    set_accounts(&app, &mut r, token, kept.iter().map(|(t, _)| t.as_str()))?;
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
    #[test]
    fn sign_in_returns_only_to_this_site() {
        for ok in ["/", "/checkout/chk_1", "/budgets?for=si:nova"] {
            assert!(super::own_page(ok), "{ok}");
        }
        for bad in ["", "https://evil.example", "//evil.example", "/\\evil.example", "/\t/evil.example", &format!("/{}", "a".repeat(2_000))] {
            assert!(!super::own_page(bad), "{bad}");
        }
    }
}
