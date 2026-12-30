//! Links to one file that anyone can read until they expire: shared access
//! signatures (SAS). Specs:
//! <https://learn.microsoft.com/rest/api/storageservices/create-service-sas>
//! <https://learn.microsoft.com/rest/api/storageservices/create-user-delegation-sas>
//!
//! With an account key the key itself signs the link. Signed in with Entra,
//! the service first issues a "user delegation key", valid for up to 7 days,
//! and that signs it; the link can do no more than the user can.

use azure_core::{
    error::ErrorKind,
    http::{Method, Request, StatusCode},
};
use serde::Deserialize;
use url::Url;

use super::client::AccountClient;
use crate::{
    auth::shared_key::SharedKeyPolicy,
    time::{ms_to_rfc3339, now_ms, rfc3339_to_ms},
};

/// Service version links are made for. Fixed, whatever version the rest of
/// the app speaks: it decides the text that is signed.
const SAS_VERSION: &str = "2022-11-02";
/// Longest life of a user delegation key, and so of a link signed with one.
pub const DELEGATION_MAX_DAYS: u32 = 7;
/// Keys start a little in the past, in case this computer's clock is ahead.
const CLOCK_SKEW_MS: i64 = 5 * 60_000;

/// What can sign links for an account.
pub(crate) enum LinkSigner {
    AccountKey(SharedKeyPolicy),
    /// Signed in with Entra: `account` is the storage account's name.
    Delegation { account: String },
    /// Connected with a SAS, which can't make another.
    None,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DelegationKey {
    signed_oid: String,
    signed_tid: String,
    signed_start: String,
    signed_expiry: String,
    signed_service: String,
    signed_version: String,
    value: String,
}

/// The fields every read-only link to one blob has.
struct Link<'a> {
    account: &'a str,
    container: &'a str,
    blob: &'a str,
    expiry: &'a str,
    /// `https`, except for the local emulator.
    protocol: &'a str,
}

impl Link<'_> {
    fn resource(&self) -> String {
        format!("/blob/{}/{}/{}", self.account, self.container, self.blob)
    }

    /// Text an account key signs (version 2020-12-06 and later).
    fn key_text(&self) -> String {
        [
            "r", "", self.expiry, &self.resource(), // permissions, start, expiry, resource
            "", "", self.protocol, SAS_VERSION, "b", // policy id, IP, protocol, version, kind
            "", "", // snapshot, encryption scope
            "", "", "", "", "", // response header overrides
        ]
        .join("\n")
    }

    /// Text a user delegation key signs (version 2020-12-06 up to 2025-07-05).
    fn delegation_text(&self, key: &DelegationKey) -> String {
        [
            "r", "", self.expiry, &self.resource(),
            &key.signed_oid, &key.signed_tid, &key.signed_start, &key.signed_expiry, &key.signed_service, &key.signed_version,
            "", "", "", // authorised user, unauthorised user, correlation id
            "", self.protocol, SAS_VERSION, "b",
            "", "",
            "", "", "", "", "",
        ]
        .join("\n")
    }

    /// `url` with the link's fields and signature added.
    fn sign(&self, mut url: Url, delegation: Option<&DelegationKey>, signature: &str) -> Url {
        let mut q = url.query_pairs_mut();
        q.append_pair("sv", SAS_VERSION)
            .append_pair("sr", "b")
            .append_pair("sp", "r")
            .append_pair("se", self.expiry)
            .append_pair("spr", self.protocol);
        if let Some(k) = delegation {
            q.append_pair("skoid", &k.signed_oid)
                .append_pair("sktid", &k.signed_tid)
                .append_pair("skt", &k.signed_start)
                .append_pair("ske", &k.signed_expiry)
                .append_pair("sks", &k.signed_service)
                .append_pair("skv", &k.signed_version);
        }
        q.append_pair("sig", signature);
        drop(q);
        url
    }
}

async fn delegation_key(client: &AccountClient, start_ms: i64, expiry_ms: i64) -> azure_core::Result<DelegationKey> {
    let mut url = client.endpoint().clone();
    url.query_pairs_mut().append_pair("restype", "service").append_pair("comp", "userdelegationkey");
    let mut request = Request::new(url, Method::Post);
    request.insert_header("x-ms-version", SAS_VERSION);
    request.insert_header("content-type", "application/xml");
    request.set_body(format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><KeyInfo><Start>{}</Start><Expiry>{}</Expiry></KeyInfo>",
        ms_to_rfc3339(start_ms),
        ms_to_rfc3339(expiry_ms)
    ));
    let rsp = client.send_raw(&mut request, &[200]).await.map_err(|e| {
        if e.http_status() != Some(StatusCode::Forbidden) {
            return e;
        }
        let why = "Azure doesn't let you make links with this sign-in. Ask for the \"Storage Blob Delegator\" role on the storage account";
        azure_core::Error::with_error(e.kind().clone(), e, why)
    })?;
    let text = String::from_utf8_lossy(rsp.body().as_ref()).into_owned();
    parse_delegation_key(&text)
        .map_err(|e| azure_core::Error::with_message(ErrorKind::DataConversion, format!("could not read the signing key: {e}")))
}

fn parse_delegation_key(xml: &str) -> Result<DelegationKey, quick_xml::DeError> {
    quick_xml::de::from_str(xml.trim_start_matches('\u{feff}'))
}

/// A link to read `container/blob` for `lifetime_ms` from now, and when it expires.
pub async fn read_link(client: &AccountClient, container: &str, blob: &str, lifetime_ms: i64) -> azure_core::Result<(Url, i64)> {
    let mut url = client.service.blob_container_client(container).blob_client(blob).url().clone();
    url.set_query(None);
    let protocol = if url.scheme() == "https" { "https" } else { "https,http" };
    let now = now_ms();
    let mut expiry_ms = (now + lifetime_ms) / 1000 * 1000;
    let signed = match &client.signer {
        LinkSigner::AccountKey(key) => {
            let expiry = ms_to_rfc3339(expiry_ms);
            let link = Link { account: key.account(), container, blob, expiry: &expiry, protocol };
            link.sign(url, None, &key.signature(&link.key_text()))
        }
        LinkSigner::Delegation { account } => {
            let start = now - CLOCK_SKEW_MS;
            let latest = start + i64::from(DELEGATION_MAX_DAYS) * 86_400_000;
            let key = delegation_key(client, start, expiry_ms.min(latest)).await?;
            // The link can't outlive its key, whatever the service granted.
            expiry_ms = rfc3339_to_ms(&key.signed_expiry).map_or(expiry_ms, |granted| granted.min(expiry_ms)) / 1000 * 1000;
            let expiry = ms_to_rfc3339(expiry_ms);
            let link = Link { account, container, blob, expiry: &expiry, protocol };
            let signer = SharedKeyPolicy::new(account.clone(), &key.value).map_err(|e| {
                azure_core::Error::with_message(ErrorKind::DataConversion, format!("the signing key is not valid base64: {e}"))
            })?;
            link.sign(url, Some(&key), &signer.signature(&link.delegation_text(&key)))
        }
        LinkSigner::None => {
            return Err(azure_core::Error::with_message(ErrorKind::Other, "this account can't make links"));
        }
    };
    Ok((signed, expiry_ms))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINK: Link<'static> =
        Link { account: "acct", container: "c1", blob: "a b/é.txt", expiry: "2030-01-02T03:04:05Z", protocol: "https" };

    #[test]
    fn signed_text_has_the_documented_fields_in_order() {
        assert_eq!(
            LINK.key_text(),
            "r\n\n2030-01-02T03:04:05Z\n/blob/acct/c1/a b/é.txt\n\n\nhttps\n2022-11-02\nb\n\n\n\n\n\n\n"
        );
        // 16 and 24 fields.
        assert_eq!(LINK.key_text().matches('\n').count(), 15);
        let key = parse_delegation_key(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?><UserDelegationKey><SignedOid>oid</SignedOid><SignedTid>tid</SignedTid>\
             <SignedStart>s</SignedStart><SignedExpiry>e</SignedExpiry><SignedService>b</SignedService>\
             <SignedVersion>v</SignedVersion><Value>a2V5</Value></UserDelegationKey>",
        )
        .unwrap();
        let text = LINK.delegation_text(&key);
        assert_eq!(text.matches('\n').count(), 23);
        assert!(text.contains("/blob/acct/c1/a b/é.txt\noid\ntid\ns\ne\nb\nv\n\n\n\n\nhttps\n2022-11-02\nb\n"), "{text}");
        // This layout was accepted by Azurite's own check (2026-12-30); keep it.
        let signature = SharedKeyPolicy::new("acct", &key.value).unwrap().signature(&text);
        assert_eq!(signature, "aI+oAmkZEoO8gMbKOvusH2AA1+VF96HojIHoVt+WW2k=");
    }

    #[test]
    fn the_link_is_read_only_and_encoded() {
        let url = LINK.sign("https://acct.blob.core.windows.net/c1/a%20b/x".parse().unwrap(), None, "a+b/c=");
        assert_eq!(
            url.as_str(),
            "https://acct.blob.core.windows.net/c1/a%20b/x?sv=2022-11-02&sr=b&sp=r&se=2030-01-02T03%3A04%3A05Z&spr=https&sig=a%2Bb%2Fc%3D"
        );
    }
}
