//! Entra ID interactive sign-in: OAuth 2.0 authorization code + PKCE with a
//! loopback redirect, exposed as an azure_core `TokenCredential` that
//! refreshes itself with the refresh token. The same sign-in serves Azure
//! Storage and Microsoft Graph; [`EntraConfig::scope`] says which.
//!
//! azure_identity 1.0 has no interactive/browser credential, hence this module.
//! The app registration must be a public client with redirect URI
//! `http://localhost` (any port is accepted for loopback).

use std::{fmt, time::Duration as StdDuration};

use async_trait::async_trait;
use azure_core::{
    credentials::{AccessToken, TokenCredential, TokenRequestOptions},
    error::ErrorKind,
    time::{Duration, OffsetDateTime},
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64URL, Engine};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    sync::Mutex,
};
use url::Url;

pub const STORAGE_SCOPE: &str = "https://storage.azure.com/user_impersonation offline_access";
/// Microsoft Graph: the signed-in user's own files. Unlike [`ONEDRIVE_SCOPE`], Microsoft's
/// default consent policy does not reserve this one for administrators.
pub const OWN_FILES_SCOPE: &str = "https://graph.microsoft.com/Files.ReadWrite offline_access";
/// Microsoft Graph: every file the signed-in user can reach.
pub const ONEDRIVE_SCOPE: &str = "https://graph.microsoft.com/Files.ReadWrite.All offline_access";
/// Microsoft Graph: files in SharePoint sites the user can reach, and looking a site up by address.
pub const SHAREPOINT_SCOPE: &str =
    "https://graph.microsoft.com/Files.ReadWrite.All https://graph.microsoft.com/Sites.Read.All offline_access";
/// This app's own multi-tenant registration ("Azure Blob Client"): a public
/// client, so the id is no secret. It covers Microsoft Graph only.
pub const SHARED_CLIENT_ID: &str = "530856c3-958d-46bc-8c27-d3528f8b0c44";
const AUTHORITY: &str = "https://login.microsoftonline.com";
/// Refresh this long before the access token expires.
const REFRESH_MARGIN: Duration = Duration::minutes(5);
const SIGN_IN_TIMEOUT: StdDuration = StdDuration::from_secs(5 * 60);

#[derive(Debug, thiserror::Error)]
pub enum EntraError {
    #[error("could not start local sign-in listener: {0}")]
    Listener(#[source] std::io::Error),
    #[error("could not open the browser: {0}")]
    Browser(#[source] std::io::Error),
    #[error("sign-in timed out after {} seconds", SIGN_IN_TIMEOUT.as_secs())]
    Timeout,
    #[error("sign-in was rejected by Entra ID: {error}: {description}")]
    Authorize { error: String, description: String },
    #[error("sign-in response state did not match (possible CSRF); try again")]
    StateMismatch,
    #[error("sign-in response contained no authorization code")]
    NoCode,
    #[error("token request failed: {error}: {description}")]
    Token { error: String, description: String },
    #[error("network error talking to Entra ID: {0}")]
    Http(#[from] reqwest::Error),
}

impl EntraError {
    /// The browser's existing sign-in was too old to use (AADSTS70008, seen once
    /// with the account picker): entering credentials gets past it.
    pub fn is_stale_browser_session(&self) -> bool {
        matches!(self, EntraError::Token { description, .. } if description.contains("AADSTS70008"))
    }

    /// Entra ID could not be reached: signing in again would not help.
    pub fn is_network(&self) -> bool {
        matches!(self, EntraError::Http(e) if e.is_connect() || e.is_timeout() || e.is_request())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntraConfig {
    pub tenant_id: String,
    pub client_id: String,
    /// What to ask access for: one of the `*_SCOPE` constants.
    pub scope: &'static str,
    pub prompt: Prompt,
}

/// What the sign-in page starts with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prompt {
    /// Always ask for credentials.
    Login,
    /// Offer the accounts the browser is already signed in to.
    SelectAccount,
}

/// Page where an administrator approves the shared registration for the whole
/// organization. `scope` is one of the Microsoft Graph `*_SCOPE` constants.
pub fn admin_approval_url(scope: &str) -> Url {
    Url::parse_with_params(
        &format!("{AUTHORITY}/organizations/v2.0/adminconsent"),
        [("client_id", SHARED_CLIENT_ID), ("scope", scope), ("redirect_uri", "http://localhost")],
    )
    .expect("static authority url")
}

impl EntraConfig {
    /// Sign-in for Azure Storage.
    pub fn storage(tenant_id: impl Into<String>, client_id: impl Into<String>) -> Self {
        Self { tenant_id: tenant_id.into(), client_id: client_id.into(), scope: STORAGE_SCOPE, prompt: Prompt::Login }
    }

    fn endpoint(&self, kind: &str) -> String {
        format!("{AUTHORITY}/{}/oauth2/v2.0/{kind}", self.tenant_id)
    }
}

/// PKCE verifier/challenge pair (RFC 7636, S256).
pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
}

impl Pkce {
    pub fn generate() -> Self {
        Self::from_verifier(random_b64url(32))
    }

    pub fn from_verifier(verifier: String) -> Self {
        let challenge = B64URL.encode(Sha256::digest(verifier.as_bytes()));
        Self { verifier, challenge }
    }
}

fn random_b64url(n: usize) -> String {
    let mut buf = vec![0u8; n];
    getrandom::fill(&mut buf).expect("OS random number generator unavailable");
    B64URL.encode(buf)
}

pub fn authorize_url(cfg: &EntraConfig, redirect_uri: &str, state: &str, challenge: &str) -> Url {
    let mut url = Url::parse(&cfg.endpoint("authorize")).expect("static authority url");
    url.query_pairs_mut()
        .append_pair("client_id", &cfg.client_id)
        .append_pair("response_type", "code")
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("response_mode", "query")
        .append_pair("scope", cfg.scope)
        .append_pair("state", state)
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair(
            "prompt",
            match cfg.prompt {
                Prompt::Login => "login",
                Prompt::SelectAccount => "select_account",
            },
        );
    url
}

/// Parse the query pairs from an HTTP request line like
/// `GET /?code=x&state=y HTTP/1.1`. Empty for requests without a query.
pub fn parse_redirect_request_line(line: &str) -> Vec<(String, String)> {
    let target = line.split_whitespace().nth(1).unwrap_or("/");
    Url::parse(&format!("http://localhost{target}"))
        .map(|u| u.query_pairs().into_owned().collect())
        .unwrap_or_default()
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<i64>,
    error: Option<String>,
    error_description: Option<String>,
}

struct TokenState {
    access_token: String,
    expires_on: OffsetDateTime,
    refresh_token: String,
}

/// A self-refreshing Entra credential for Azure Storage.
/// Called with the new refresh token whenever a background refresh rotates it.
pub type RefreshListener = std::sync::Arc<dyn Fn(&str) + Send + Sync>;

pub struct EntraCredential {
    cfg: EntraConfig,
    http: reqwest::Client,
    state: Mutex<TokenState>,
    on_refresh: Option<RefreshListener>,
}

impl fmt::Debug for EntraCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EntraCredential").field("cfg", &self.cfg).finish_non_exhaustive()
    }
}

async fn post_token(
    http: &reqwest::Client,
    cfg: &EntraConfig,
    form: &[(&str, &str)],
) -> Result<TokenState, EntraError> {
    let resp: TokenResponse = http.post(cfg.endpoint("token")).form(form).send().await?.json().await?;
    match (resp.access_token, resp.refresh_token) {
        (Some(access_token), Some(refresh_token)) => Ok(TokenState {
            access_token,
            refresh_token,
            expires_on: OffsetDateTime::now_utc() + Duration::seconds(resp.expires_in.unwrap_or(3600)),
        }),
        (Some(_), None) => Err(EntraError::Token {
            error: "no_refresh_token".into(),
            description: "response lacked a refresh token; is offline_access allowed?".into(),
        }),
        _ => Err(EntraError::Token {
            error: resp.error.unwrap_or_else(|| "unknown".into()),
            description: resp.error_description.unwrap_or_default(),
        }),
    }
}

impl EntraCredential {
    /// Run the interactive browser sign-in. `open_browser` is given the
    /// authorize URL (the app decides how to open it).
    pub async fn sign_in_interactive(
        cfg: EntraConfig,
        open_browser: impl FnOnce(&Url) -> std::io::Result<()>,
    ) -> Result<Self, EntraError> {
        let listener = TcpListener::bind("127.0.0.1:0").await.map_err(EntraError::Listener)?;
        let port = listener.local_addr().map_err(EntraError::Listener)?.port();
        let redirect_uri = format!("http://localhost:{port}");
        let pkce = Pkce::generate();
        let state = random_b64url(16);

        open_browser(&authorize_url(&cfg, &redirect_uri, &state, &pkce.challenge)).map_err(EntraError::Browser)?;

        let pairs = tokio::time::timeout(SIGN_IN_TIMEOUT, wait_for_redirect(listener))
            .await
            .map_err(|_| EntraError::Timeout)?
            .map_err(EntraError::Listener)?;
        let get = |k: &str| pairs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());

        if let Some(error) = get("error") {
            return Err(EntraError::Authorize { error, description: get("error_description").unwrap_or_default() });
        }
        if get("state").as_deref() != Some(state.as_str()) {
            return Err(EntraError::StateMismatch);
        }
        let code = get("code").ok_or(EntraError::NoCode)?;

        let http = reqwest::Client::new();
        let tokens = post_token(
            &http,
            &cfg,
            &[
                ("client_id", cfg.client_id.as_str()),
                ("grant_type", "authorization_code"),
                ("code", code.as_str()),
                ("redirect_uri", redirect_uri.as_str()),
                ("code_verifier", pkce.verifier.as_str()),
                ("scope", cfg.scope),
            ],
        )
        .await?;
        Ok(Self { cfg, http, state: Mutex::new(tokens), on_refresh: None })
    }

    /// Restore a session from a stored refresh token (exchanges it immediately).
    /// The stored token may now be stale: persist `refresh_token()` afterwards.
    pub async fn from_refresh_token(cfg: EntraConfig, refresh_token: &str) -> Result<Self, EntraError> {
        let http = reqwest::Client::new();
        let tokens = refresh(&http, &cfg, refresh_token).await?;
        Ok(Self { cfg, http, state: Mutex::new(tokens), on_refresh: None })
    }

    /// Register a listener for refresh-token rotation during background refreshes.
    pub fn with_refresh_listener(mut self, listener: RefreshListener) -> Self {
        self.on_refresh = Some(listener);
        self
    }

    /// Current refresh token, for persisting to the OS keychain. Entra may
    /// rotate it on every refresh, so re-read after use.
    pub async fn refresh_token(&self) -> String {
        self.state.lock().await.refresh_token.clone()
    }

    /// A valid access token and when it expires, refreshing first if it is
    /// about to run out.
    async fn current_token(&self) -> Result<(String, OffsetDateTime), EntraError> {
        let mut st = self.state.lock().await;
        if OffsetDateTime::now_utc() + REFRESH_MARGIN >= st.expires_on {
            let old_rt = st.refresh_token.clone();
            *st = refresh(&self.http, &self.cfg, &st.refresh_token).await?;
            if st.refresh_token != old_rt {
                if let Some(listener) = &self.on_refresh {
                    listener(&st.refresh_token);
                }
            }
        }
        Ok((st.access_token.clone(), st.expires_on))
    }

    /// A valid access token for the configured scope.
    pub async fn access_token(&self) -> Result<String, EntraError> {
        Ok(self.current_token().await?.0)
    }
}

async fn refresh(http: &reqwest::Client, cfg: &EntraConfig, refresh_token: &str) -> Result<TokenState, EntraError> {
    post_token(
        http,
        cfg,
        &[
            ("client_id", cfg.client_id.as_str()),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("scope", cfg.scope),
        ],
    )
    .await
}

async fn wait_for_redirect(listener: TcpListener) -> std::io::Result<Vec<(String, String)>> {
    loop {
        let (stream, _) = listener.accept().await?;
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        if reader.read_line(&mut line).await.is_err() {
            continue; // speculative/aborted browser connection
        }
        let pairs = parse_redirect_request_line(&line);
        let mut stream = reader.into_inner();
        if pairs.is_empty() {
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await;
            continue; // favicon etc.
        }
        let ok = !pairs.iter().any(|(k, _)| k == "error");
        let body = if ok {
            "<html><body style=\"font-family:sans-serif\"><h3>Signed in. You can close this tab.</h3></body></html>"
        } else {
            "<html><body style=\"font-family:sans-serif\"><h3>Sign-in failed. Return to the app for details.</h3></body></html>"
        };
        let resp = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(resp.as_bytes()).await;
        let _ = stream.shutdown().await;
        return Ok(pairs);
    }
}

#[async_trait]
impl TokenCredential for EntraCredential {
    async fn get_token(
        &self,
        _scopes: &[&str],
        _options: Option<TokenRequestOptions<'_>>,
    ) -> azure_core::Result<AccessToken> {
        let (token, expires_on) = self
            .current_token()
            .await
            .map_err(|e| {
                let kind = if e.is_network() { ErrorKind::Io } else { ErrorKind::Credential };
                azure_core::Error::with_message(kind, e.to_string())
            })?;
        Ok(AccessToken::new(token, expires_on))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_matches_rfc7636_appendix_b() {
        let p = Pkce::from_verifier("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk".into());
        assert_eq!(p.challenge, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    #[test]
    fn generated_pkce_is_unique_and_url_safe() {
        let (a, b) = (Pkce::generate(), Pkce::generate());
        assert_ne!(a.verifier, b.verifier);
        assert_eq!(a.verifier.len(), 43); // 32 bytes, base64url no pad
        assert!(a.verifier.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
    }

    #[test]
    fn authorize_url_has_required_params() {
        let cfg = EntraConfig::storage("tid", "cid");
        let url = authorize_url(&cfg, "http://localhost:1234", "st", "ch");
        assert_eq!(url.as_str().split('?').next().unwrap(), "https://login.microsoftonline.com/tid/oauth2/v2.0/authorize");
        let q: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(q["client_id"], "cid");
        assert_eq!(q["redirect_uri"], "http://localhost:1234");
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["code_challenge"], "ch");
        assert_eq!(q["state"], "st");
        assert_eq!(q["scope"], STORAGE_SCOPE);
        assert_eq!(q["prompt"], "login");
    }

    #[test]
    fn the_account_picker_is_offered_when_asked_for() {
        let cfg = EntraConfig { prompt: Prompt::SelectAccount, ..EntraConfig::storage("common", "cid") };
        assert!(authorize_url(&cfg, "http://localhost:1", "st", "ch").as_str().ends_with("&prompt=select_account"));
    }

    #[test]
    fn admin_approval_names_the_shared_app_and_scope() {
        let url = admin_approval_url(OWN_FILES_SCOPE);
        assert_eq!(url.path(), "/organizations/v2.0/adminconsent");
        let q: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!((q["client_id"].as_str(), q["scope"].as_str()), (SHARED_CLIENT_ID, OWN_FILES_SCOPE));
        assert_eq!(q["redirect_uri"], "http://localhost");
    }

    #[test]
    fn parses_redirect_lines() {
        let p = parse_redirect_request_line("GET /?code=a%2Bb&state=s HTTP/1.1\r\n");
        assert_eq!(p, vec![("code".into(), "a+b".into()), ("state".into(), "s".into())]);
        assert!(parse_redirect_request_line("GET /favicon.ico HTTP/1.1").is_empty());
        assert!(parse_redirect_request_line("").is_empty());
    }

    #[tokio::test]
    async fn loopback_listener_returns_query_and_skips_empty_requests() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(wait_for_redirect(listener));

        for target in ["/favicon.ico", "/?code=c1&state=s1"] {
            let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
            s.write_all(format!("GET {target} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes()).await.unwrap();
            let mut resp = String::new();
            let _ = tokio::io::AsyncReadExt::read_to_string(&mut s, &mut resp).await;
        }
        let pairs = server.await.unwrap().unwrap();
        assert_eq!(pairs, vec![("code".into(), "c1".into()), ("state".into(), "s1".into())]);
    }
}
