//! Building blob service clients for each auth type, and basic listing.

use std::sync::Arc;

use azure_core::{
    credentials::TokenCredential,
    error::ErrorKind,
    http::{ClientOptions, Url},
};
use azure_storage_blob::{BlobServiceClient, BlobServiceClientOptions};
use futures::TryStreamExt;

use crate::{auth::shared_key::SharedKeyPolicy, ConnectionString};

/// Client for a connection string: Shared Key if it has an account key,
/// otherwise the SAS token is appended to the endpoint URL.
pub fn service_client_from_conn_string(cs: &ConnectionString) -> azure_core::Result<BlobServiceClient> {
    if let Some(key) = &cs.account_key {
        let policy = SharedKeyPolicy::new(cs.account_name.clone(), key).map_err(|e| {
            azure_core::Error::with_message(ErrorKind::Credential, format!("account key is not valid base64: {e}"))
        })?;
        let options = BlobServiceClientOptions {
            client_options: ClientOptions { per_try_policies: vec![policy.into_policy()], ..Default::default() },
            ..Default::default()
        };
        return BlobServiceClient::new(cs.blob_endpoint.clone(), None, Some(options));
    }
    if let Some(sas) = &cs.sas {
        let mut url = cs.blob_endpoint.clone();
        url.set_query(Some(sas));
        return BlobServiceClient::new(url, None, None);
    }
    Err(azure_core::Error::with_message(ErrorKind::Credential, "connection string has no credential"))
}

/// Client for an Entra-authenticated account, e.g. `https://acct.blob.core.windows.net/`.
pub fn service_client_from_entra(
    blob_endpoint: Url,
    credential: Arc<dyn TokenCredential>,
) -> azure_core::Result<BlobServiceClient> {
    BlobServiceClient::new(blob_endpoint, Some(credential), None)
}

/// All container names in the account (follows paging).
pub async fn list_container_names(client: &BlobServiceClient) -> azure_core::Result<Vec<String>> {
    let mut pager = client.list_containers(None)?;
    let mut names = Vec::new();
    while let Some(c) = pager.try_next().await? {
        if let Some(n) = c.name {
            names.push(n);
        }
    }
    Ok(names)
}
