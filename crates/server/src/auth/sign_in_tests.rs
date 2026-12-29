//! Signing in with a browser, on a real Postgres and a stand-in for Silicon Accounts.
use super::tests::{PAGES, says};
use super::*;
use reqwest::Response;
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
    assert_eq!(find_cookie(&cb2, OTHERS).as_deref(), Some(tok1.as_str()));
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
    assert_eq!(find_cookie(&c2, OTHERS).as_deref(), Some(tok_asha.as_str()));

    // Current account is bela; /v1/auth/accounts lists asha.
    let jar_bela = format!("{COOKIE}={tok_bela}; {}={tok_asha}", OTHERS);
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
    assert_eq!(find_cookie(&switched, OTHERS).as_deref(), Some(tok_bela.as_str()));

    // Keep re-issues both cookies and returns to the page.
    let jar_asha = format!("{COOKIE}={tok_asha}; {}={tok_bela}", OTHERS);
    let kept = http
        .get(format!("{base}/v1/auth/keep?return_to=/history"))
        .header("cookie", &jar_asha)
        .send()
        .await
        .unwrap();
    assert_eq!(kept.status(), 303);
    assert_eq!(says(&kept, "location"), Some("https://payments.example.test/history"));
    assert_eq!(find_cookie(&kept, COOKIE).as_deref(), Some(tok_asha.as_str()));
    assert_eq!(find_cookie(&kept, OTHERS).as_deref(), Some(tok_bela.as_str()));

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
    assert_eq!(find_cookie(&c3, OTHERS).as_deref(), Some(tok_bela.as_str()));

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
        .header("cookie", format!("{COOKIE}={tok_asha2}; {}={tok_bela}", OTHERS))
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
