//! What the user can do with accounts: add, sign in, remove, use. Keeps the
//! connected client of each account.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use tokio::sync::{Notify, OnceCell};

use super::{
    connect::{self, AccountError, BrowserOpener, Result, S3Keys},
    new_account_id, Account, AccountStore, AccountStoreError, AuthConfig, Provider, LOCAL_ACCOUNT_ID,
};
use crate::{
    backends::{
        graph::{GraphClient, Site},
        local::LocalDisk,
        s3,
    },
    secrets::{self, SecretKind},
    storage::{self, Storage},
    ConnectionString, EntraConfig, EntraCredential,
};

/// A client being built (or built) for one account; building it may refresh
/// an Entra token, so each account builds alone without blocking others.
type ClientCell = Arc<OnceCell<Arc<dyn Storage>>>;

pub struct AccountService {
    store: Mutex<AccountStore>,
    /// Connected clients by account id. Dropped on remove / re-sign-in. The
    /// map lock is only held to look up or replace a cell, never while building.
    clients: Mutex<HashMap<String, ClientCell>>,
    open_browser: BrowserOpener,
    /// Wakes an add that waits for the browser, to give up.
    cancel: Notify,
    /// Signed in to SharePoint, no site chosen yet.
    sharepoint: Mutex<Option<SharePointSession>>,
    /// This computer, when it is offered next to the accounts.
    local: Option<(Account, Arc<dyn Storage>)>,
}

/// A sign-in to SharePoint that is not an account until a site is chosen.
#[derive(Clone)]
struct SharePointSession {
    tenant_id: String,
    client_id: String,
    cred: Arc<EntraCredential>,
}

impl SharePointSession {
    /// Client for finding sites; its own drives are not used.
    fn lookup(&self) -> GraphClient {
        GraphClient::new(self.cred.clone(), connect::drive_set(None))
    }
}

/// An Amazon S3 account to add, or an S3-compatible one when `endpoint` is
/// given. `bucket` limits it to one bucket, for keys that may not list buckets.
pub struct NewS3Account {
    pub display_name: String,
    pub access_key_id: String,
    pub secret_access_key: String,
    pub region: String,
    pub endpoint: Option<String>,
    pub bucket: Option<String>,
}

impl AccountService {
    /// `open_browser` shows the sign-in page when an account needs one.
    pub fn load(accounts_file: PathBuf, open_browser: BrowserOpener) -> std::result::Result<Self, AccountStoreError> {
        let store = AccountStore::load(accounts_file)?;
        Ok(Self {
            store: Mutex::new(store),
            clients: Mutex::new(HashMap::new()),
            open_browser,
            cancel: Notify::new(),
            sharepoint: Mutex::new(None),
            local: None,
        })
    }

    /// Also offer the disks of this computer, as an account that is always
    /// there: it is not saved and can't be removed.
    pub fn with_local(mut self, display_name: &str, disk: LocalDisk) -> Self {
        let account = Account {
            id: LOCAL_ACCOUNT_ID.to_string(),
            display_name: display_name.to_string(),
            provider: Provider::Local,
            account_name: String::new(),
            blob_endpoint: String::new(),
            auth: AuthConfig::None,
        };
        self.local = Some((account, Arc::new(disk)));
        self
    }

    /// The user's accounts, then this computer.
    pub fn accounts(&self) -> Vec<Account> {
        let mut all = self.store.lock().expect("account store lock").list().to_vec();
        all.extend(self.local.iter().map(|(a, _)| a.clone()));
        all
    }

    pub fn account(&self, id: &str) -> Result<Account> {
        if let Some((a, _)) = self.local.as_ref().filter(|(a, _)| a.id == id) {
            return Ok(a.clone());
        }
        self.store
            .lock()
            .expect("account store lock")
            .get(id)
            .cloned()
            .ok_or_else(|| AccountError::invalid(format!("no account with id {id}")))
    }

    // ---------- connected clients ----------

    /// The connected client for an account, built from stored secrets on first
    /// use. Concurrent callers for the same account share one build; a failed
    /// build is retried next call.
    pub async fn client(&self, account_id: &str) -> Result<Arc<dyn Storage>> {
        if let Some((_, disk)) = self.local.as_ref().filter(|(a, _)| a.id == account_id) {
            return Ok(disk.clone());
        }
        let account = self.account(account_id)?;
        self.client_cell(&account.id).get_or_try_init(|| connect::connect(&account)).await.cloned()
    }

    /// Pass on the result of using an account's client. After an auth failure
    /// the client is forgotten, so the next call (after sign-in) builds a new one.
    pub fn checked<T>(&self, account_id: &str, result: storage::Result<T>) -> Result<T> {
        if result.as_ref().is_err_and(|e| e.is_auth()) {
            self.drop_client(account_id);
        }
        Ok(result?)
    }

    fn client_cell(&self, account_id: &str) -> ClientCell {
        self.clients.lock().expect("clients lock").entry(account_id.to_string()).or_default().clone()
    }

    /// Use `client` for the account from now on (after sign-in / add).
    fn set_client(&self, account_id: &str, client: Arc<dyn Storage>) {
        let cell = Arc::new(OnceCell::new_with(Some(client)));
        self.clients.lock().expect("clients lock").insert(account_id.to_string(), cell);
    }

    /// Forget the account's client; the next use builds a new one.
    fn drop_client(&self, account_id: &str) {
        self.clients.lock().expect("clients lock").remove(account_id);
    }

    // ---------- add / sign in / remove ----------

    pub async fn add_connection_string(&self, display_name: &str, connection_string: &str) -> Result<Account> {
        let display_name = required_name(display_name)?;
        let cs = ConnectionString::parse(connection_string).map_err(AccountError::invalid)?;
        let client = connect::azure_key_client(&cs)?;
        // Prove the credentials work before saving anything.
        client.list_roots().await?;

        let account = Account {
            id: new_account_id(),
            display_name,
            provider: Provider::AzureBlob,
            account_name: cs.account_name.clone(),
            blob_endpoint: cs.blob_endpoint.to_string(),
            auth: AuthConfig::ConnectionString,
        };
        self.persist_new(&account, SecretKind::ConnectionString, connection_string.trim())?;
        self.set_client(&account.id, client);
        Ok(account)
    }

    /// Add an Azure account the user signs in to with Entra ID.
    pub async fn add_entra(&self, display_name: &str, account_name: &str, tenant_id: &str, client_id: &str) -> Result<Account> {
        let display_name = required_name(display_name)?;
        let account_name = account_name.trim().to_ascii_lowercase();
        if !valid_azure_account_name(&account_name) {
            return Err(AccountError::invalid("storage account name must be 3-24 lowercase letters or digits"));
        }
        let (tenant_id, client_id) = required_entra_ids(tenant_id, client_id)?;

        let cfg = EntraConfig::storage(tenant_id.clone(), client_id.clone());
        let cred = self.interactive_sign_in(cfg).await?;
        let refresh_token = cred.refresh_token().await;
        let account = Account {
            id: new_account_id(),
            display_name,
            provider: Provider::AzureBlob,
            blob_endpoint: format!("https://{account_name}.blob.core.windows.net/"),
            account_name,
            auth: AuthConfig::Entra { tenant_id, client_id },
        };
        let client = connect::azure_entra_client(&account, cred)?;
        // Prove access (RBAC data role) before saving anything.
        client.list_roots().await?;

        self.persist_new(&account, SecretKind::RefreshToken, &refresh_token)?;
        self.set_client(&account.id, client);
        Ok(account)
    }

    pub async fn add_s3(&self, new: NewS3Account) -> Result<Account> {
        let keys = S3Keys {
            access_key_id: new.access_key_id.trim().to_string(),
            secret_access_key: new.secret_access_key.trim().to_string(),
        };
        let (endpoint, bucket) = (non_empty(new.endpoint), non_empty(new.bucket));
        let region = non_empty(Some(new.region)).unwrap_or_else(|| s3::DEFAULT_REGION.to_string());
        let display_name = required_name(&new.display_name)?;
        if keys.access_key_id.is_empty() || keys.secret_access_key.is_empty() {
            return Err(AccountError::invalid("access key ID and secret access key are required"));
        }
        let host = match &endpoint {
            Some(e) => {
                Some(s3::endpoint_host(e).ok_or_else(|| AccountError::invalid("endpoint must be an http or https address"))?)
            }
            None => None,
        };
        if let Some(b) = &bucket {
            connect::validate_root_name(Provider::S3, b).map_err(AccountError::invalid)?;
        }

        let client = connect::s3_client(&keys, &region, endpoint.as_deref(), bucket.as_deref())?;
        // Prove the key works before saving anything.
        client.list_roots().await?;

        let account = Account {
            id: new_account_id(),
            display_name,
            provider: Provider::S3,
            // What the account list shows next to the name.
            account_name: host.unwrap_or_else(|| format!("Amazon S3 {region}")),
            blob_endpoint: endpoint.clone().unwrap_or_else(|| format!("https://s3.{region}.amazonaws.com/")),
            auth: AuthConfig::S3 { region, endpoint, bucket },
        };
        let secret = serde_json::to_string(&keys).map_err(AccountError::internal)?;
        self.persist_new(&account, SecretKind::S3Credentials, &secret)?;
        self.set_client(&account.id, client);
        Ok(account)
    }

    /// Add the signed-in user's OneDrive. Blank IDs use the shared app
    /// registration; a blank name is filled in.
    pub async fn add_onedrive(&self, display_name: &str, tenant_id: &str, client_id: &str) -> Result<Account> {
        let (tenant_id, client_id) = connect::graph_registration(Provider::OneDrive, tenant_id, client_id)?;
        let cfg = connect::graph_config(Provider::OneDrive, &tenant_id, &client_id);
        let cred = Arc::new(self.interactive_sign_in(cfg).await?);
        // Prove access before saving anything.
        GraphClient::new(cred.clone(), connect::drive_set(None)).list_roots().await?;

        let account = Account {
            id: new_account_id(),
            display_name: self.name_or(display_name, "OneDrive"),
            provider: Provider::OneDrive,
            // What the account list shows next to the name.
            account_name: "OneDrive".to_string(),
            blob_endpoint: "https://graph.microsoft.com/".to_string(),
            auth: AuthConfig::Graph { tenant_id, client_id, site_id: None, site_url: None },
        };
        // No client is kept: the first use builds one from the saved session,
        // which then saves its own token rotations.
        self.persist_new(&account, SecretKind::RefreshToken, &cred.refresh_token().await)?;
        Ok(account)
    }

    /// First step of adding a SharePoint site: sign in, or go on with the
    /// sign-in of the SharePoint account `reuse`. Returns the sites the user
    /// follows; [`Self::find_sites`] finds others.
    pub async fn open_sharepoint(&self, tenant_id: &str, client_id: &str, reuse: Option<&str>) -> Result<Vec<Site>> {
        let (tenant_id, client_id, cred) = match reuse {
            Some(id) => {
                let AuthConfig::Graph { tenant_id, client_id, site_id: Some(_), .. } = self.account(id)?.auth else {
                    return Err(AccountError::invalid("that account is not a SharePoint account"));
                };
                let cfg = connect::graph_config(Provider::SharePoint, &tenant_id, &client_id);
                let cred = connect::restore_session(id, cfg).await?;
                (tenant_id, client_id, cred)
            }
            None => {
                let (tenant_id, client_id) = connect::graph_registration(Provider::SharePoint, tenant_id, client_id)?;
                let cfg = connect::graph_config(Provider::SharePoint, &tenant_id, &client_id);
                let cred = self.interactive_sign_in(cfg).await?;
                (tenant_id, client_id, cred)
            }
        };
        let session = SharePointSession { tenant_id, client_id, cred: Arc::new(cred) };
        // Only a convenience: without it the user searches or enters an address.
        let followed = session.lookup().followed_sites().await.unwrap_or_default();
        *self.sharepoint.lock().expect("sharepoint session lock") = Some(session);
        Ok(followed)
    }

    /// Sites matching some words, or the one at a web address.
    pub async fn find_sites(&self, query: &str) -> Result<Vec<Site>> {
        let lookup = self.sharepoint_session()?.lookup();
        if query.contains("://") || query.contains(".sharepoint.") {
            return match lookup.resolve_site(query).await {
                Ok(site) => Ok(vec![site]),
                Err(e) => Err(AccountError::invalid(format!("Couldn't find a SharePoint site at that address: {e}"))),
            };
        }
        Ok(lookup.search_sites(query).await?)
    }

    /// Last step: add the document libraries of `site` as an account.
    pub async fn add_sharepoint(&self, display_name: &str, site: Site) -> Result<Account> {
        let session = self.sharepoint_session()?;
        // Prove access before saving anything.
        GraphClient::new(session.cred.clone(), connect::drive_set(Some(&site.id))).list_roots().await?;

        let site_name = non_empty(site.display_name).unwrap_or_else(|| "SharePoint".to_string());
        let account = Account {
            id: new_account_id(),
            display_name: self.name_or(display_name, &site_name),
            provider: Provider::SharePoint,
            account_name: site_name,
            blob_endpoint: site.web_url.clone().unwrap_or_else(|| "https://graph.microsoft.com/".to_string()),
            auth: AuthConfig::Graph {
                tenant_id: session.tenant_id,
                client_id: session.client_id,
                site_id: Some(site.id),
                site_url: site.web_url,
            },
        };
        self.persist_new(&account, SecretKind::RefreshToken, &session.cred.refresh_token().await)?;
        *self.sharepoint.lock().expect("sharepoint session lock") = None;
        Ok(account)
    }

    /// Stop waiting for the browser while an account is being added, and
    /// forget a SharePoint sign-in no site was chosen for.
    pub fn cancel_sign_in(&self) {
        self.cancel.notify_waiters();
        *self.sharepoint.lock().expect("sharepoint session lock") = None;
    }

    async fn interactive_sign_in(&self, cfg: EntraConfig) -> Result<EntraCredential> {
        tokio::select! {
            result = connect::interactive_sign_in(cfg, &self.open_browser) => result,
            () = self.cancel.notified() => Err(AccountError::sign_in("sign-in cancelled")),
        }
    }

    fn sharepoint_session(&self) -> Result<SharePointSession> {
        let session = self.sharepoint.lock().expect("sharepoint session lock").clone();
        session.ok_or_else(|| AccountError::sign_in("sign in to SharePoint first"))
    }

    /// The name the user gave, or else `fallback`, numbered when it is taken.
    fn name_or(&self, display_name: &str, fallback: &str) -> String {
        if let Some(name) = non_empty(Some(display_name.to_string())) {
            return name;
        }
        let taken: Vec<_> = self.accounts().into_iter().map(|a| a.display_name).collect();
        let free = |name: &String| !taken.iter().any(|t| t.eq_ignore_ascii_case(name));
        std::iter::once(fallback.to_string())
            .chain((2..).map(|n| format!("{fallback} ({n})")))
            .find(free)
            .expect("endless names")
    }

    /// Re-run interactive sign-in for an existing Entra account.
    pub async fn sign_in(&self, account_id: &str) -> Result<()> {
        let account = self.account(account_id)?;
        let client = connect::sign_in(&account, &self.open_browser).await?;
        self.set_client(&account.id, client);
        Ok(())
    }

    pub fn remove(&self, account_id: &str) -> Result<()> {
        self.store.lock().expect("account store lock").remove(account_id).map_err(AccountError::invalid)?;
        self.drop_client(account_id);
        secrets::delete_all(account_id).map_err(AccountError::internal)
    }

    /// Create a container, after checking its name against the provider's rules.
    pub async fn create_root(&self, account_id: &str, name: &str) -> Result<()> {
        connect::validate_root_name(self.account(account_id)?.provider, name).map_err(AccountError::invalid)?;
        Ok(self.client(account_id).await?.create_root(name).await?)
    }

    /// Save account + secret; roll back the secret if the account file write fails.
    fn persist_new(&self, account: &Account, kind: SecretKind, secret: &str) -> Result<()> {
        secrets::set(&account.id, kind, secret).map_err(AccountError::internal)?;
        if let Err(e) = self.store.lock().expect("account store lock").add(account.clone()) {
            let _ = secrets::delete_all(&account.id);
            return Err(AccountError::invalid(e));
        }
        Ok(())
    }
}

fn required_name(display_name: &str) -> Result<String> {
    non_empty(Some(display_name.to_string())).ok_or_else(|| AccountError::invalid("display name is required"))
}

fn required_entra_ids(tenant_id: &str, client_id: &str) -> Result<(String, String)> {
    let (tenant_id, client_id) = (tenant_id.trim().to_string(), client_id.trim().to_string());
    if tenant_id.is_empty() || client_id.is_empty() {
        return Err(AccountError::invalid("tenant ID and client ID are required"));
    }
    Ok((tenant_id, client_id))
}

/// Trimmed text, or `None` when nothing is left.
fn non_empty(s: Option<String>) -> Option<String> {
    s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn valid_azure_account_name(n: &str) -> bool {
    (3..=24).contains(&n.len()) && n.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{storage::ErrorKind, StorageError};
    use wiremock::{matchers::method, Mock, MockServer, ResponseTemplate};

    const NO_CONTAINERS: &str = r#"<?xml version="1.0" encoding="utf-8"?><EnumerationResults><Containers /><NextMarker /></EnumerationResults>"#;

    /// A service on an empty temp file whose browser always fails to open.
    fn service(name: &str) -> (AccountService, PathBuf) {
        secrets::use_mock_store();
        let dir = std::env::temp_dir().join(format!("abc-service-{name}-{}", new_account_id()));
        let open: BrowserOpener = Arc::new(|_| Err(std::io::Error::other("no browser")));
        (AccountService::load(dir.join("accounts.json"), open).unwrap(), dir)
    }

    async fn azure_answering(status: u16) -> (MockServer, String) {
        let server = MockServer::start().await;
        let body = ResponseTemplate::new(status).set_body_raw(NO_CONTAINERS, "application/xml");
        Mock::given(method("GET")).respond_with(body).mount(&server).await;
        let cs = format!("AccountName=acct;AccountKey=a2V5;BlobEndpoint={}/acct", server.uri());
        (server, cs)
    }

    #[tokio::test]
    async fn accounts_are_saved_only_once_access_is_proven() {
        let (s, dir) = service("proven");
        let (_refusing, cs) = azure_answering(403).await;
        assert!(matches!(s.add_connection_string("Prod", &cs).await, Err(AccountError::Storage(_))));
        assert!(s.accounts().is_empty());

        let (_server, cs) = azure_answering(200).await;
        let a = s.add_connection_string(" Prod ", &cs).await.unwrap();
        assert_eq!((a.display_name.as_str(), a.account_name.as_str()), ("Prod", "acct"));
        assert_eq!(secrets::get(&a.id, SecretKind::ConnectionString).unwrap().as_deref(), Some(cs.as_str()));

        // A second account of the same name is refused and leaves one account.
        assert!(matches!(s.add_connection_string("prod", &cs).await, Err(AccountError::Invalid(_))));
        assert_eq!(s.accounts(), vec![a.clone()]);

        s.remove(&a.id).unwrap();
        assert!(s.accounts().is_empty());
        assert_eq!(secrets::get(&a.id, SecretKind::ConnectionString).unwrap(), None);
        assert!(matches!(s.client(&a.id).await, Err(AccountError::Invalid(_))));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn this_computer_is_always_there_and_never_saved() {
        let (s, dir) = service("local");
        let s = s.with_local("This Mac", LocalDisk::new(vec![("Home".into(), dir.clone())], false));
        let (_server, cs) = azure_answering(200).await;
        s.add_connection_string("Prod", &cs).await.unwrap();
        let names: Vec<_> = s.accounts().into_iter().map(|a| a.display_name).collect();
        assert_eq!(names, ["Prod", "This Mac"]);
        assert_eq!(s.client(LOCAL_ACCOUNT_ID).await.unwrap().list_roots().await.unwrap(), ["Home"]);
        assert!(!std::fs::read_to_string(dir.join("accounts.json")).unwrap().contains("This Mac"));
        assert!(s.remove(LOCAL_ACCOUNT_ID).is_err());
        assert!(s.create_root(LOCAL_ACCOUNT_ID, "x").await.is_err());
        assert_eq!(s.accounts().len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn an_auth_failure_forgets_the_client_and_others_keep_it() {
        let (s, dir) = service("checked");
        let (_server, cs) = azure_answering(200).await;
        let id = s.add_connection_string("Prod", &cs).await.unwrap().id;
        let first = s.client(&id).await.unwrap();

        assert!(s.checked::<()>(&id, Err(StorageError::other("busy"))).is_err());
        assert!(Arc::ptr_eq(&first, &s.client(&id).await.unwrap()));

        assert!(s.checked::<()>(&id, Err(StorageError::new(ErrorKind::Auth, "expired"))).is_err());
        assert!(!Arc::ptr_eq(&first, &s.client(&id).await.unwrap()));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn bad_input_is_refused_before_signing_in() {
        let (s, dir) = service("input");
        let message = |r: Result<Account>| match r {
            Err(AccountError::Invalid(m)) => m,
            other => panic!("expected Invalid, got {other:?}"),
        };
        assert_eq!(message(s.add_entra(" ", "acct", "t", "c").await), "display name is required");
        assert!(message(s.add_entra("A", "no_underscores", "t", "c").await).starts_with("storage account name must be"));
        assert!(message(s.add_onedrive("A", " ", "c").await).starts_with("enter the tenant ID"));
        let s3 = |key: &str, endpoint: Option<&str>| NewS3Account {
            display_name: "A".into(),
            access_key_id: key.into(),
            secret_access_key: "s".into(),
            region: String::new(),
            endpoint: endpoint.map(str::to_owned),
            bucket: None,
        };
        assert_eq!(message(s.add_s3(s3("", None)).await), "access key ID and secret access key are required");
        assert_eq!(message(s.add_s3(s3("k", Some("ftp://x"))).await), "endpoint must be an http or https address");
        // Valid input gets as far as the browser.
        assert!(matches!(s.add_onedrive("", "", "").await, Err(AccountError::SignIn(_))));
        assert!(matches!(s.open_sharepoint("", "", None).await, Err(AccountError::SignIn(_))));
        assert!(matches!(s.add_entra("A", "acct", "t", "c").await, Err(AccountError::SignIn(_))));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn waiting_for_the_browser_can_be_cancelled() {
        let (_, dir) = service("cancel");
        let opened = Arc::new(Notify::new());
        let tell = opened.clone();
        let open: BrowserOpener = Arc::new(move |_| {
            tell.notify_one();
            Ok(())
        });
        let s = AccountService::load(dir.join("accounts.json"), open).unwrap();
        let (added, ()) = tokio::join!(s.add_onedrive("", "", ""), async {
            opened.notified().await;
            s.cancel_sign_in();
        });
        assert!(matches!(added, Err(AccountError::SignIn(m)) if m == "sign-in cancelled"));
        assert!(matches!(s.find_sites("x").await, Err(AccountError::SignIn(_))));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn names_are_filled_in_and_kept_apart() {
        let (s, dir) = service("names");
        let (_server, cs) = azure_answering(200).await;
        assert_eq!(s.name_or(" Mine ", "OneDrive"), "Mine");
        assert_eq!(s.name_or("", "OneDrive"), "OneDrive");
        s.add_connection_string("onedrive", &cs).await.unwrap();
        assert_eq!(s.name_or(" ", "OneDrive"), "OneDrive (2)");
        let _ = std::fs::remove_dir_all(dir);
    }
}
