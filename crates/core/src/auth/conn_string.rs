//! Azure Storage connection string parsing.

use std::fmt;

use url::Url;

/// Well-known Azurite / storage emulator account.
const DEV_ACCOUNT: &str = "devstoreaccount1";
const DEV_KEY: &str =
    "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==";
const DEV_BLOB_ENDPOINT: &str = "http://127.0.0.1:10000/devstoreaccount1";

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ConnStringError {
    #[error("connection string is empty")]
    Empty,
    #[error("malformed segment (expected Key=Value): {0}")]
    MalformedSegment(String),
    #[error("connection string has no AccountName and no BlobEndpoint")]
    MissingAccount,
    #[error("connection string has neither AccountKey nor SharedAccessSignature")]
    MissingCredential,
    #[error("invalid BlobEndpoint URL: {0}")]
    InvalidEndpoint(String),
}

/// Parsed connection string. `Debug` redacts secrets.
#[derive(Clone, PartialEq, Eq)]
pub struct ConnectionString {
    pub account_name: String,
    /// Base64 account key, if Shared Key auth.
    pub account_key: Option<String>,
    /// SAS token (without leading `?`), if SAS auth.
    pub sas: Option<String>,
    /// Blob service endpoint: `https://acct.blob.core.windows.net/` (root
    /// path) or path-style without a trailing slash (Azurite).
    pub blob_endpoint: Url,
}

impl fmt::Debug for ConnectionString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectionString")
            .field("account_name", &self.account_name)
            .field("account_key", &self.account_key.as_ref().map(|_| "<redacted>"))
            .field("sas", &self.sas.as_ref().map(|_| "<redacted>"))
            .field("blob_endpoint", &self.blob_endpoint.as_str())
            .finish()
    }
}

/// Root endpoints keep "/"; path-style endpoints (Azurite, custom domains
/// with a path) lose any trailing slash. The SDK appends container/blob
/// names as path segments, so `…/devstoreaccount1/` would become
/// `…/devstoreaccount1//container`, which the service rejects.
fn normalize_endpoint(mut url: Url) -> Url {
    let trimmed = url.path().trim_end_matches('/').to_string();
    url.set_path(if trimmed.is_empty() { "/" } else { &trimmed });
    url
}

impl ConnectionString {
    pub fn parse(input: &str) -> Result<Self, ConnStringError> {
        let input = input.trim();
        if input.is_empty() {
            return Err(ConnStringError::Empty);
        }

        let mut protocol = "https".to_string();
        let mut account_name: Option<String> = None;
        let mut account_key: Option<String> = None;
        let mut suffix = "core.windows.net".to_string();
        let mut blob_endpoint: Option<String> = None;
        let mut sas: Option<String> = None;
        let mut dev = false;

        for seg in input.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            // Split on first '=' only: keys and SAS values contain '='.
            let (k, v) = seg
                .split_once('=')
                .ok_or_else(|| ConnStringError::MalformedSegment(seg.to_string()))?;
            match k.trim().to_ascii_lowercase().as_str() {
                "defaultendpointsprotocol" => protocol = v.trim().to_string(),
                "accountname" => account_name = Some(v.trim().to_string()),
                "accountkey" => account_key = Some(v.trim().to_string()),
                "endpointsuffix" => suffix = v.trim().to_string(),
                "blobendpoint" => blob_endpoint = Some(v.trim().to_string()),
                "sharedaccesssignature" => sas = Some(v.trim().trim_start_matches('?').to_string()),
                "usedevelopmentstorage" => dev = v.trim().eq_ignore_ascii_case("true"),
                _ => {} // QueueEndpoint, TableEndpoint, etc. are irrelevant for blob.
            }
        }

        if dev {
            return Ok(Self {
                account_name: DEV_ACCOUNT.into(),
                account_key: Some(DEV_KEY.into()),
                sas: None,
                blob_endpoint: Url::parse(DEV_BLOB_ENDPOINT).expect("static url"),
            });
        }

        let endpoint = match (&blob_endpoint, &account_name) {
            (Some(e), _) => {
                Url::parse(e).map_err(|_| ConnStringError::InvalidEndpoint(e.clone()))?
            }
            (None, Some(name)) => Url::parse(&format!("{protocol}://{name}.blob.{suffix}/"))
                .map_err(|_| ConnStringError::InvalidEndpoint(format!("{protocol}://{name}.blob.{suffix}/")))?,
            (None, None) => return Err(ConnStringError::MissingAccount),
        };

        // Account name: explicit, else first label of endpoint host.
        let account_name = match account_name {
            Some(n) => n,
            None => endpoint
                .host_str()
                .and_then(|h| h.split('.').next())
                .map(str::to_string)
                .ok_or(ConnStringError::MissingAccount)?,
        };

        if account_key.is_none() && sas.is_none() {
            return Err(ConnStringError::MissingCredential);
        }

        Ok(Self { account_name, account_key, sas, blob_endpoint: normalize_endpoint(endpoint) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_account_key_string() {
        let cs = ConnectionString::parse(
            "DefaultEndpointsProtocol=https;AccountName=acct1;AccountKey=a2V5==;EndpointSuffix=core.windows.net",
        )
        .unwrap();
        assert_eq!(cs.account_name, "acct1");
        assert_eq!(cs.account_key.as_deref(), Some("a2V5=="));
        assert_eq!(cs.sas, None);
        assert_eq!(cs.blob_endpoint.as_str(), "https://acct1.blob.core.windows.net/");
    }

    #[test]
    fn honours_custom_suffix_and_order_insensitive_keys() {
        let cs = ConnectionString::parse(
            "accountkey=eA==;EndpointSuffix=core.chinacloudapi.cn;AccountName=cn1",
        )
        .unwrap();
        assert_eq!(cs.blob_endpoint.as_str(), "https://cn1.blob.core.chinacloudapi.cn/");
    }

    #[test]
    fn parses_blob_endpoint_with_sas() {
        let cs = ConnectionString::parse(
            "BlobEndpoint=https://acct2.blob.core.windows.net;SharedAccessSignature=sv=2024-11-04&sig=abc%3D",
        )
        .unwrap();
        assert_eq!(cs.account_name, "acct2");
        assert_eq!(cs.account_key, None);
        assert_eq!(cs.sas.as_deref(), Some("sv=2024-11-04&sig=abc%3D"));
        assert_eq!(cs.blob_endpoint.as_str(), "https://acct2.blob.core.windows.net/");
    }

    #[test]
    fn dev_storage_maps_to_azurite() {
        let cs = ConnectionString::parse("UseDevelopmentStorage=true").unwrap();
        assert_eq!(cs.account_name, "devstoreaccount1");
        assert_eq!(cs.blob_endpoint.as_str(), "http://127.0.0.1:10000/devstoreaccount1");
        assert!(cs.account_key.is_some());
    }

    #[test]
    fn errors() {
        assert_eq!(ConnectionString::parse("  "), Err(ConnStringError::Empty));
        assert_eq!(
            ConnectionString::parse("AccountName=x;garbage"),
            Err(ConnStringError::MalformedSegment("garbage".into()))
        );
        assert_eq!(ConnectionString::parse("AccountKey=eA=="), Err(ConnStringError::MissingAccount));
        assert_eq!(ConnectionString::parse("AccountName=x"), Err(ConnStringError::MissingCredential));
    }

    #[test]
    fn debug_redacts_secrets() {
        let cs = ConnectionString::parse("AccountName=x;AccountKey=SUPERSECRET==").unwrap();
        let dbg = format!("{cs:?}");
        assert!(!dbg.contains("SUPERSECRET"), "{dbg}");
        assert!(dbg.contains("<redacted>"));
    }
}
