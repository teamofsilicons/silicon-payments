//! Every teamofsilicons.com address the server knows. Nothing else spells one out.
//!
//! Servers talk to servers: every call goes to `backend.<app>`. The other addresses are pages, only for people to open.
//! Each one can be set when the server starts, so one build works for any company that runs its own.
use serde_json::Value;
use silicon_accounts_client::AccountsClient;
use url::Url;

const PAYMENTS_BACKEND: &str = "https://backend.payments.teamofsilicons.com";
const PAYMENTS: &str = "https://payments.teamofsilicons.com";
const ACCOUNTS_BACKEND: &str = "https://backend.accounts.teamofsilicons.com";
const ACCOUNTS: &str = "https://accounts.teamofsilicons.com";
const ORGANIZATIONS_BACKEND: &str = "https://backend.organizations.teamofsilicons.com";
const APPS_BACKEND: &str = "https://backend.apps.teamofsilicons.com";
const TING_BACKEND: &str = "https://backend.ting.teamofsilicons.com";
const DEVELOPERS: &str = "https://developers.teamofsilicons.com";

pub struct Endpoints {
    /// This server, as apps and the CLI reach it.
    pub backend: String,
    /// The pages of Silicon Payments: where sign-in returns to, and what checkouts and receipts link to.
    pub pages: String,
    pub accounts_backend: String,
    /// Silicon Organizations, Silicon Apps and Silicon Ting. Empty when there is none.
    pub organizations_backend: String,
    pub apps_backend: String,
    pub ting_backend: String,
    /// Where an app author manages their apps, as a link. Empty when there is none.
    pub developers: String,
}
impl Endpoints {
    pub fn read(var: impl Fn(&str) -> Option<String>) -> anyhow::Result<Self> {
        let read = |name: &str, default: &str| -> anyhow::Result<String> {
            match var(name).map(|v| v.trim().to_owned()).filter(|v| !v.is_empty()) {
                Some(value) => address(&value).map_err(|why| anyhow::anyhow!("{name} {why}")),
                None => Ok(default.to_owned()),
            }
        };
        let accounts_backend = read("SILICON_ACCOUNTS_BACKEND_URL", ACCOUNTS_BACKEND)?;
        // Another company's Accounts signs people in for that company's own apps. Its tokens are never sent to ours.
        let beside = |ours: &'static str| if accounts_backend == ACCOUNTS_BACKEND { ours } else { "" };
        Ok(Self {
            backend: read("SILICON_PAYMENTS_BACKEND_URL", PAYMENTS_BACKEND)?,
            pages: read("SILICON_PAYMENTS_URL", PAYMENTS)?,
            organizations_backend: read("SILICON_ORGANIZATIONS_BACKEND_URL", beside(ORGANIZATIONS_BACKEND))?,
            apps_backend: read("SILICON_APPS_BACKEND_URL", beside(APPS_BACKEND))?,
            ting_backend: read("SILICON_TING_BACKEND_URL", beside(TING_BACKEND))?,
            developers: read("SILICON_DEVELOPERS_URL", beside(DEVELOPERS))?,
            accounts_backend,
        })
    }
}

/// The pages of Silicon Accounts, for people only.
pub struct AccountsPages {
    /// Where a browser goes to sign in.
    pub sign_in: String,
    /// The site itself, for links.
    pub site: String,
}
impl AccountsPages {
    /// Ours are known. Any other Accounts names its own in `/.well-known/openid-configuration`.
    pub async fn of(accounts: &AccountsClient, backend: &str) -> anyhow::Result<Self> {
        if backend == ACCOUNTS_BACKEND {
            return Ok(Self { sign_in: format!("{ACCOUNTS}/authorize"), site: ACCOUNTS.into() });
        }
        let unusable = |why: String| anyhow::anyhow!("SILICON_ACCOUNTS_BACKEND_URL: {backend} did not say where people sign in: {why}");
        let discovery = accounts.oidc_discovery().await.map_err(|e| unusable(e.to_string()))?;
        Self::at(&discovery.authorization_endpoint).map_err(unusable)
    }
    fn at(sign_in: &str) -> Result<Self, String> {
        let url = Url::parse(sign_in).map_err(|_| "its authorization_endpoint is not a URL".to_owned())?;
        if !private(&url) {
            return Err("its authorization_endpoint is not https".into());
        }
        Ok(Self { sign_in: sign_in.to_owned(), site: url.origin().ascii_serialization() })
    }
}

/// Photos uploaded to Silicon Accounts are served by its backend. What was saved before still has the old address:
/// it stays as it was saved, and is turned into today's here, whenever a saved profile or a list of people is read.
pub fn photos(mut read: Value) -> Value {
    for field in ["pfp_url", "holder_pfp"] {
        if let Some(path) = read[field].as_str().and_then(|url| url.strip_prefix(ACCOUNTS)).filter(|path| path.starts_with("/v1/photos/")) {
            read[field] = Value::String(format!("{ACCOUNTS_BACKEND}{path}"));
        }
    }
    read
}

/// `https`, or anything on this machine.
fn private(url: &Url) -> bool {
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    url.scheme() == "https" && url.host_str().is_some() || url.scheme() == "http" && local
}
fn address(value: &str) -> Result<String, String> {
    let url = Url::parse(value).map_err(|_| "is not a URL.".to_owned())?;
    if !private(&url) {
        return Err("must start with https://. Plain http is only accepted for localhost.".into());
    }
    if !url.username().is_empty() || url.password().is_some() || url.query().is_some() || url.fragment().is_some() {
        return Err("must be an address only: no user name, query or fragment.".into());
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(set: &[(&str, &str)]) -> anyhow::Result<Endpoints> {
        Endpoints::read(|name| set.iter().find(|(k, _)| *k == name).map(|(_, v)| (*v).to_owned()))
    }

    #[test]
    fn calls_go_to_backends_and_links_to_pages() {
        let e = with(&[]).unwrap();
        for called in [&e.backend, &e.accounts_backend, &e.organizations_backend, &e.apps_backend, &e.ting_backend] {
            assert!(called.starts_with("https://backend."), "{called}");
        }
        assert_eq!((e.pages.as_str(), e.developers.as_str()), (PAYMENTS, DEVELOPERS));
    }
    #[test]
    fn another_accounts_never_brings_our_other_apps() {
        let e = with(&[("SILICON_ACCOUNTS_BACKEND_URL", "https://backend.accounts.acme.example/")]).unwrap();
        assert_eq!(e.accounts_backend, "https://backend.accounts.acme.example");
        assert_eq!((e.organizations_backend.as_str(), e.apps_backend.as_str(), e.ting_backend.as_str(), e.developers.as_str()), ("", "", "", ""));
        let e = with(&[("SILICON_ACCOUNTS_BACKEND_URL", "https://backend.accounts.acme.example"), ("SILICON_TING_BACKEND_URL", "https://backend.ting.acme.example")]).unwrap();
        assert_eq!(e.ting_backend, "https://backend.ting.acme.example");
    }
    #[test]
    fn only_https_or_localhost() {
        for good in ["https://backend.payments.acme.example", "http://localhost:8860", "http://127.0.0.1:8860/", "http://[::1]:8860"] {
            assert!(with(&[("SILICON_PAYMENTS_BACKEND_URL", good)]).is_ok(), "{good}");
        }
        for bad in ["http://backend.payments.acme.example", "http://localhost.evil.example", "backend.payments.acme.example", "ftp://localhost", "https://a:b@acme.example", "https://acme.example/?x=1"] {
            let error = with(&[("SILICON_PAYMENTS_BACKEND_URL", bad)]).err().unwrap_or_else(|| panic!("{bad}"));
            assert!(error.to_string().starts_with("SILICON_PAYMENTS_BACKEND_URL "), "{error}");
        }
    }
    #[test]
    fn a_saved_photo_is_read_at_todays_address() {
        use serde_json::json;
        let old = json!({"id":"c:asha","pfp_url":"https://accounts.teamofsilicons.com/v1/photos/a.png","holder_pfp":"https://accounts.teamofsilicons.com/v1/photos/b.png"});
        assert_eq!(photos(old), json!({"id":"c:asha","pfp_url":"https://backend.accounts.teamofsilicons.com/v1/photos/a.png","holder_pfp":"https://backend.accounts.teamofsilicons.com/v1/photos/b.png"}));
        for same in [json!({"pfp_url":"https://accounts.teamofsilicons.com.evil.example/v1/photos/a.png"}), json!({"pfp_url":"https://backend.accounts.teamofsilicons.com/v1/photos/a.png"}), json!({"pfp_url":null}), json!({"pfp_url":""})] {
            assert_eq!(photos(same.clone())["pfp_url"], same["pfp_url"]);
        }
    }
    #[test]
    fn another_accounts_names_its_own_pages() {
        let pages = AccountsPages::at("https://accounts.acme.example/authorize").unwrap();
        assert_eq!((pages.sign_in.as_str(), pages.site.as_str()), ("https://accounts.acme.example/authorize", "https://accounts.acme.example"));
        assert!(AccountsPages::at("http://accounts.acme.example/authorize").is_err());
        assert!(AccountsPages::at("").is_err());
    }
}
