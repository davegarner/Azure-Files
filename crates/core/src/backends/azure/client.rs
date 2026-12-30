//! Per-account client: the SDK `BlobServiceClient` plus an `azure_core`
//! pipeline with the same auth, for REST calls the SDK lacks (e.g.
//! hierarchical listing, removed in azure_storage_blob 1.1.0-beta.2).

use std::sync::Arc;

use azure_core::{
    credentials::TokenCredential,
    error::ErrorKind,
    error::CheckSuccessOptions,
    http::{
        policies::auth::BearerTokenAuthorizationPolicy, policies::Policy, ClientOptions, Context, Pipeline,
        PipelineSendOptions, RawResponse, Request, Url,
    },
};
use azure_storage_blob::{
    models::{BlobContainerClientGetAccountInfoResultHeaders, BlobServiceClientGetAccountInfoResultHeaders},
    BlobServiceClient, BlobServiceClientOptions,
};
use futures::TryStreamExt;

use super::sas::LinkSigner;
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
    pub(super) signer: LinkSigner,
}

impl AccountClient {
    fn new(
        endpoint: Url,
        auth_policy: Option<Arc<dyn Policy>>,
        credential: Option<Arc<dyn TokenCredential>>,
        signer: LinkSigner,
    ) -> azure_core::Result<Self> {
        let transport = super::http::transport()?;
        let sdk_options = BlobServiceClientOptions {
            client_options: ClientOptions {
                per_try_policies: auth_policy.iter().cloned().collect(),
                transport: Some(transport.clone()),
                ..Default::default()
            },
            ..Default::default()
        };
        let service = BlobServiceClient::new(endpoint.clone(), credential.clone(), Some(sdk_options))?;

        let mut per_try: Vec<Arc<dyn Policy>> = Vec::new();
        if let Some(cred) = credential {
            per_try.push(Arc::new(BearerTokenAuthorizationPolicy::new(cred, [STORAGE_SCOPE_DEFAULT])));
        }
        let options = ClientOptions { per_try_policies: auth_policy.into_iter().collect(), transport: Some(transport), ..Default::default() };
        let pipeline = Pipeline::new(
            option_env!("CARGO_PKG_NAME"),
            option_env!("CARGO_PKG_VERSION"),
            options,
            Vec::new(),
            per_try,
            None,
        );
        Ok(Self { service, pipeline, endpoint, hns: tokio::sync::OnceCell::new(), signer })
    }

    /// Send a REST request the SDK has no call for, through the account's own
    /// pipeline (same auth as the SDK client) at [`SERVICE_VERSION`], unless
    /// the request names another version. Any
    /// status not in `success` is an error.
    pub(crate) async fn send_raw(&self, request: &mut Request, success: &'static [u16]) -> azure_core::Result<RawResponse> {
        if !request.headers().iter().any(|(name, _)| name.as_str() == "x-ms-version") {
            request.insert_header("x-ms-version", SERVICE_VERSION);
        }
        let options =
            PipelineSendOptions { check_success: CheckSuccessOptions { success_codes: success }, ..Default::default() };
        self.pipeline.send(&Context::new(), request, Some(options)).await
    }

    pub fn endpoint(&self) -> &Url {
        &self.endpoint
    }

    /// True when the account has a hierarchical namespace (folders are real
    /// directories). Asked once per client: at the account first, then via
    /// `container`, because a container-scoped SAS can only ask there. Only a
    /// real answer is remembered. If neither answers, this is an error rather
    /// than a guess: guessing "flat" makes rename copy file by file and delete
    /// leave empty directories behind on a hierarchical account.
    pub async fn is_hns(&self, container: &str) -> azure_core::Result<bool> {
        self.hns
            .get_or_try_init(|| async {
                if let Ok(info) = self.service.get_account_info(None).await {
                    return Ok(info.is_hierarchical_namespace_enabled()?.unwrap_or(false));
                }
                match self.service.blob_container_client(container).get_account_info(None).await {
                    Ok(info) => Ok(info.is_hierarchical_namespace_enabled()?.unwrap_or(false)),
                    // Same kind, so an expired sign-in still asks to sign in.
                    Err(e) => {
                        let kind = e.kind().clone();
                        let msg = format!("couldn't tell whether this account has a hierarchical namespace (Data Lake Gen2): {e}");
                        Err(azure_core::Error::with_error(kind, e, msg))
                    }
                }
            })
            .await
            .copied()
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
        return AccountClient::new(cs.blob_endpoint.clone(), Some(policy.clone().into_policy()), None, LinkSigner::AccountKey(policy));
    }
    if let Some(sas) = &cs.sas {
        let mut url = cs.blob_endpoint.clone();
        url.set_query(Some(sas));
        return AccountClient::new(url, None, None, LinkSigner::None);
    }
    Err(azure_core::Error::with_message(ErrorKind::Credential, "connection string has no credential"))
}

/// Client for an Entra-authenticated account, e.g. `https://acct.blob.core.windows.net/`.
pub fn client_from_entra(blob_endpoint: Url, credential: Arc<dyn TokenCredential>) -> azure_core::Result<AccountClient> {
    // `https://acct.blob…`: the account is the first label of the host.
    let account = blob_endpoint.host_str().and_then(|h| h.split('.').next()).unwrap_or_default().to_string();
    AccountClient::new(blob_endpoint, None, Some(credential), LinkSigner::Delegation { account })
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
