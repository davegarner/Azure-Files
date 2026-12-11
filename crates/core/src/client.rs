//! Per-account client: the SDK `BlobServiceClient` plus an `azure_core`
//! pipeline with the same auth, for REST calls the SDK lacks (e.g.
//! hierarchical listing, removed in azure_storage_blob 1.1.0-beta.2).

use std::sync::Arc;

use azure_core::{
    credentials::TokenCredential,
    error::ErrorKind,
    http::{policies::auth::BearerTokenAuthorizationPolicy, policies::Policy, ClientOptions, Pipeline, Url},
};
use azure_storage_blob::{models::BlobServiceClientGetAccountInfoResultHeaders, BlobServiceClient, BlobServiceClientOptions};
use futures::TryStreamExt;

use crate::{auth::shared_key::SharedKeyPolicy, ConnectionString};

const STORAGE_SCOPE_DEFAULT: &str = "https://storage.azure.com/.default";
/// Same service version the SDK uses (azure_storage_blob 1.1.0 DEFAULT_VERSION).
pub const SERVICE_VERSION: &str = "2026-04-06";

pub struct AccountClient {
    pub service: BlobServiceClient,
    pipeline: Pipeline,
    /// Blob endpoint (see `ConnectionString::blob_endpoint`); carries the SAS
    /// query when SAS auth.
    endpoint: Url,
    /// Hierarchical namespace (ADLS Gen2), detected on first use.
    hns: tokio::sync::OnceCell<bool>,
}

impl AccountClient {
    fn new(endpoint: Url, auth_policy: Option<Arc<dyn Policy>>, credential: Option<Arc<dyn TokenCredential>>) -> azure_core::Result<Self> {
        let sdk_options = auth_policy.as_ref().map(|p| BlobServiceClientOptions {
            client_options: ClientOptions { per_try_policies: vec![p.clone()], ..Default::default() },
            ..Default::default()
        });
        let service = BlobServiceClient::new(endpoint.clone(), credential.clone(), sdk_options)?;

        let mut per_try: Vec<Arc<dyn Policy>> = Vec::new();
        if let Some(cred) = credential {
            per_try.push(Arc::new(BearerTokenAuthorizationPolicy::new(cred, [STORAGE_SCOPE_DEFAULT])));
        }
        let options = ClientOptions { per_try_policies: auth_policy.into_iter().collect(), ..Default::default() };
        let pipeline = Pipeline::new(
            option_env!("CARGO_PKG_NAME"),
            option_env!("CARGO_PKG_VERSION"),
            options,
            Vec::new(),
            per_try,
            None,
        );
        Ok(Self { service, pipeline, endpoint, hns: tokio::sync::OnceCell::new() })
    }

    pub(crate) fn pipeline(&self) -> &Pipeline {
        &self.pipeline
    }

    pub fn endpoint(&self) -> &Url {
        &self.endpoint
    }

    /// True when the account has a hierarchical namespace (folders are real
    /// directories). Errors are not cached: a failed check returns false and
    /// is retried next time.
    pub async fn is_hns(&self) -> bool {
        self.hns
            .get_or_try_init(|| async {
                let info = self.service.get_account_info(None).await?;
                Ok::<_, azure_core::Error>(info.is_hierarchical_namespace_enabled()?.unwrap_or(false))
            })
            .await
            .copied()
            .unwrap_or(false)
    }

    /// URL of a container (keeps any SAS query from the endpoint).
    pub fn container_url(&self, container: &str) -> Url {
        let mut url = self.endpoint.clone();
        url.path_segments_mut().expect("endpoint is a base URL").pop_if_empty().push(container);
        url
    }
}

/// Client for a connection string: Shared Key if it has an account key,
/// otherwise the SAS token is appended to the endpoint URL.
pub fn client_from_conn_string(cs: &ConnectionString) -> azure_core::Result<AccountClient> {
    if let Some(key) = &cs.account_key {
        let policy = SharedKeyPolicy::new(cs.account_name.clone(), key).map_err(|e| {
            azure_core::Error::with_message(ErrorKind::Credential, format!("account key is not valid base64: {e}"))
        })?;
        return AccountClient::new(cs.blob_endpoint.clone(), Some(policy.into_policy()), None);
    }
    if let Some(sas) = &cs.sas {
        let mut url = cs.blob_endpoint.clone();
        url.set_query(Some(sas));
        return AccountClient::new(url, None, None);
    }
    Err(azure_core::Error::with_message(ErrorKind::Credential, "connection string has no credential"))
}

/// Client for an Entra-authenticated account, e.g. `https://acct.blob.core.windows.net/`.
pub fn client_from_entra(blob_endpoint: Url, credential: Arc<dyn TokenCredential>) -> azure_core::Result<AccountClient> {
    AccountClient::new(blob_endpoint, None, Some(credential))
}

/// All container names in the account (follows paging).
pub async fn list_container_names(client: &AccountClient) -> azure_core::Result<Vec<String>> {
    let mut pager = client.service.list_containers(None)?;
    let mut names = Vec::new();
    while let Some(c) = pager.try_next().await? {
        if let Some(n) = c.name {
            names.push(n);
        }
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn container_url_keeps_sas_and_encodes_name() {
        let cs = ConnectionString::parse(
            "BlobEndpoint=https://a.blob.core.windows.net;SharedAccessSignature=sv=1&sig=x",
        )
        .unwrap();
        let c = client_from_conn_string(&cs).unwrap();
        assert_eq!(c.container_url("photos").as_str(), "https://a.blob.core.windows.net/photos?sv=1&sig=x");
    }

    #[test]
    fn container_url_for_azurite_path_style() {
        let c = client_from_conn_string(&ConnectionString::parse("UseDevelopmentStorage=true").unwrap()).unwrap();
        assert_eq!(c.container_url("c1").as_str(), "http://127.0.0.1:10000/devstoreaccount1/c1");
    }
}
