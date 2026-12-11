//! Data Lake Storage (DFS endpoint) path operations for accounts with a
//! hierarchical namespace, where folders are real directories:
//! - atomic rename of files and directories (Path - Create + x-ms-rename-source)
//! - real directory creation (Path - Create ?resource=directory)
//! - directory delete (Path - Delete ?recursive=)
//!
//! Requests go through the account's azure_core pipeline, so Shared Key,
//! SAS and Entra auth all apply unchanged.
//! Spec: <https://learn.microsoft.com/rest/api/storageservices/datalakestoragegen2/path/create>

use azure_core::{
    error::{CheckSuccessOptions, ErrorKind},
    http::{headers::HeaderName, Context, Method, PipelineSendOptions, Request, Url},
};

use crate::client::{AccountClient, SERVICE_VERSION};

const CONTINUATION: HeaderName = HeaderName::from_static("x-ms-continuation");

/// `https://acct.blob.core.windows.net/` -> `https://acct.dfs.core.windows.net/`.
pub fn dfs_endpoint(blob_endpoint: &Url) -> Option<Url> {
    let host = blob_endpoint.host_str()?;
    let (account, rest) = host.split_once(".blob.")?;
    let mut url = blob_endpoint.clone();
    url.set_host(Some(&format!("{account}.dfs.{rest}"))).ok()?;
    Some(url)
}

/// DFS URL of `container/path`, one URL segment per path segment.
pub fn path_url(client: &AccountClient, container: &str, path: &str) -> azure_core::Result<Url> {
    let mut url = dfs_endpoint(client.endpoint()).ok_or_else(|| {
        azure_core::Error::with_message(ErrorKind::Other, "this account has no Data Lake (dfs) endpoint")
    })?;
    {
        let mut segs = url.path_segments_mut().expect("endpoint is a base URL");
        segs.pop_if_empty().push(container);
        for s in path.trim_matches('/').split('/') {
            segs.push(s);
        }
    }
    Ok(url)
}

/// `/{container}/{path}` percent-encoded, plus `?sas` for SAS auth, as
/// required by `x-ms-rename-source`.
fn rename_source(client: &AccountClient, container: &str, path: &str) -> String {
    let mut u = Url::parse("http://x/").expect("static url");
    {
        let mut segs = u.path_segments_mut().expect("base");
        segs.pop_if_empty().push(container);
        for s in path.trim_matches('/').split('/') {
            segs.push(s);
        }
    }
    match client.endpoint().query() {
        Some(sas) if !sas.is_empty() => format!("{}?{sas}", u.path()),
        _ => u.path().to_string(),
    }
}

async fn send(client: &AccountClient, mut request: Request, success: &'static [u16]) -> azure_core::Result<Option<String>> {
    request.insert_header("x-ms-version", SERVICE_VERSION);
    let rsp = client
        .pipeline()
        .send(
            &Context::new(),
            &mut request,
            Some(PipelineSendOptions { check_success: CheckSuccessOptions { success_codes: success }, ..Default::default() }),
        )
        .await?;
    Ok(rsp.headers().get_optional_string(&CONTINUATION).filter(|c| !c.is_empty()))
}

/// Rename a file or directory (atomic; large directories continue in
/// batches). With `overwrite == false` the call fails if `to` exists.
pub async fn rename(client: &AccountClient, container: &str, from: &str, to: &str, overwrite: bool) -> azure_core::Result<()> {
    let source = rename_source(client, container, from);
    let mut continuation: Option<String> = None;
    loop {
        let mut url = path_url(client, container, to)?;
        url.query_pairs_mut().append_pair("mode", "legacy");
        if let Some(c) = &continuation {
            url.query_pairs_mut().append_pair("continuation", c);
        }
        let mut request = Request::new(url, Method::Put);
        request.insert_header("x-ms-rename-source", source.clone());
        if !overwrite && continuation.is_none() {
            request.insert_header("if-none-match", "*");
        }
        continuation = send(client, request, &[201]).await?;
        if continuation.is_none() {
            return Ok(());
        }
    }
}

/// Create a directory; fails if anything already exists at `path`.
pub async fn create_directory(client: &AccountClient, container: &str, path: &str) -> azure_core::Result<()> {
    let mut url = path_url(client, container, path)?;
    url.query_pairs_mut().append_pair("resource", "directory");
    let mut request = Request::new(url, Method::Put);
    request.insert_header("if-none-match", "*");
    send(client, request, &[201]).await.map(|_| ())
}

/// Delete a file or directory (`recursive` for non-empty directories).
pub async fn delete_path(client: &AccountClient, container: &str, path: &str, recursive: bool) -> azure_core::Result<()> {
    let mut continuation: Option<String> = None;
    loop {
        let mut url = path_url(client, container, path)?;
        url.query_pairs_mut().append_pair("recursive", if recursive { "true" } else { "false" });
        if let Some(c) = &continuation {
            url.query_pairs_mut().append_pair("continuation", c);
        }
        continuation = send(client, Request::new(url, Method::Delete), &[200, 202]).await?;
        if continuation.is_none() {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{client_from_conn_string, ConnectionString};

    #[test]
    fn dfs_endpoint_from_blob_endpoint() {
        let u = Url::parse("https://acct.blob.core.windows.net/").unwrap();
        assert_eq!(dfs_endpoint(&u).unwrap().as_str(), "https://acct.dfs.core.windows.net/");
        let cn = Url::parse("https://acct.blob.core.chinacloudapi.cn/?sv=1").unwrap();
        assert_eq!(dfs_endpoint(&cn).unwrap().as_str(), "https://acct.dfs.core.chinacloudapi.cn/?sv=1");
        assert!(dfs_endpoint(&Url::parse("http://127.0.0.1:10000/devstoreaccount1").unwrap()).is_none());
    }

    #[test]
    fn urls_and_rename_source_are_segment_encoded() {
        let c = client_from_conn_string(&ConnectionString::parse("AccountName=acct;AccountKey=a2V5").unwrap()).unwrap();
        assert_eq!(
            path_url(&c, "fs", "dir one/a#b.txt").unwrap().as_str(),
            "https://acct.dfs.core.windows.net/fs/dir%20one/a%23b.txt"
        );
        assert_eq!(rename_source(&c, "fs", "dir one/x/"), "/fs/dir%20one/x");

        let sas = client_from_conn_string(
            &ConnectionString::parse("BlobEndpoint=https://acct.blob.core.windows.net;SharedAccessSignature=sv=1&sig=x").unwrap(),
        )
        .unwrap();
        assert_eq!(rename_source(&sas, "fs", "a"), "/fs/a?sv=1&sig=x");
    }
}
