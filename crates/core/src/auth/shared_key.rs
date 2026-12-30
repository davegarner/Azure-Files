//! Shared Key (account key) request signing as an azure_core pipeline policy.
//!
//! azure_storage_blob 1.1 only accepts a `TokenCredential`, so account-key
//! auth is done by adding this policy to `ClientOptions::per_try_policies`.
//! User per-try policies run last before transport, so all `x-ms-*` headers
//! set by the SDK are present when we sign. Spec:
//! <https://learn.microsoft.com/rest/api/storageservices/authorize-with-shared-key>

use std::{collections::BTreeMap, fmt, sync::Arc};

use async_trait::async_trait;
use azure_core::http::{
    policies::{Policy, PolicyResult},
    Context, Request,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

#[derive(Clone)]
pub struct SharedKeyPolicy {
    account: String,
    key: Vec<u8>,
}

impl fmt::Debug for SharedKeyPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SharedKeyPolicy")
            .field("account", &self.account)
            .field("key", &"<redacted>")
            .finish()
    }
}

impl SharedKeyPolicy {
    /// `key_b64` is the account key exactly as shown in the portal.
    pub fn new(account: impl Into<String>, key_b64: &str) -> Result<Self, base64::DecodeError> {
        Ok(Self { account: account.into(), key: B64.decode(key_b64.trim())? })
    }

    pub(crate) fn account(&self) -> &str {
        &self.account
    }

    pub fn into_policy(self) -> Arc<dyn Policy> {
        Arc::new(self)
    }

    /// Build the Shared Key string-to-sign for `req` (spec version 2009-09-19+).
    pub fn string_to_sign(&self, req: &Request) -> String {
        let header = |name: &str| -> String {
            req.headers()
                .iter()
                .find(|(k, _)| k.as_str().eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str().to_string())
                .unwrap_or_default()
        };
        // Content-Length must be empty when zero.
        let content_length = match req.body().len() {
            Some(0) | None => String::new(),
            Some(n) => n.to_string(),
        };

        let mut ms: BTreeMap<String, String> = BTreeMap::new();
        for (k, v) in req.headers().iter() {
            let k = k.as_str().to_ascii_lowercase();
            if k.starts_with("x-ms-") {
                ms.insert(k, v.as_str().trim().to_string());
            }
        }
        let canon_headers: String = ms.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();

        let url = req.url();
        let mut canon_res = format!("/{}{}", self.account, url.path());
        let mut q: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (k, v) in url.query_pairs() {
            q.entry(k.to_ascii_lowercase()).or_default().push(v.into_owned());
        }
        for (k, mut vs) in q {
            vs.sort();
            canon_res.push('\n');
            canon_res.push_str(&k);
            canon_res.push(':');
            canon_res.push_str(&vs.join(","));
        }

        // Date line is empty: x-ms-date (in canonical headers) is used instead.
        format!(
            "{}\n{}\n{}\n{}\n{}\n{}\n\n{}\n{}\n{}\n{}\n{}\n{}{}",
            req.method(),
            header("content-encoding"),
            header("content-language"),
            content_length,
            header("content-md5"),
            header("content-type"),
            header("if-modified-since"),
            header("if-match"),
            header("if-none-match"),
            header("if-unmodified-since"),
            header("range"),
            canon_headers,
            canon_res
        )
    }

    pub fn signature(&self, string_to_sign: &str) -> String {
        let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(&self.key)
            .expect("HMAC accepts keys of any length");
        mac.update(string_to_sign.as_bytes());
        B64.encode(mac.finalize().into_bytes())
    }

    fn sign(&self, req: &mut Request) {
        req.insert_header("x-ms-date", httpdate::fmt_http_date(std::time::SystemTime::now()));
        req.headers_mut().remove("authorization");
        let sig = self.signature(&self.string_to_sign(req));
        req.insert_header("authorization", format!("SharedKey {}:{}", self.account, sig));
    }
}

#[async_trait]
impl Policy for SharedKeyPolicy {
    async fn send(&self, ctx: &Context, request: &mut Request, next: &[Arc<dyn Policy>]) -> PolicyResult {
        // Re-signed on every try: x-ms-date must be fresh (15 min skew limit).
        self.sign(request);
        next[0].send(ctx, request, &next[1..]).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use azure_core::http::{Method, Url};

    fn policy() -> SharedKeyPolicy {
        // base64("testkey")
        SharedKeyPolicy::new("myaccount", "dGVzdGtleQ==").unwrap()
    }

    #[test]
    fn list_containers_string_to_sign() {
        let mut req = Request::new(
            Url::parse("https://myaccount.blob.core.windows.net/?comp=list&maxresults=5").unwrap(),
            Method::Get,
        );
        req.insert_header("x-ms-version", "2025-11-05");
        req.insert_header("x-ms-date", "Fri, 26 Jun 2015 23:39:12 GMT");
        req.insert_header("x-ms-client-request-id", "abc");
        req.insert_header("user-agent", "ignored");

        let expected = "GET\n\n\n\n\n\n\n\n\n\n\n\n\
x-ms-client-request-id:abc\n\
x-ms-date:Fri, 26 Jun 2015 23:39:12 GMT\n\
x-ms-version:2025-11-05\n\
/myaccount/\ncomp:list\nmaxresults:5";
        assert_eq!(policy().string_to_sign(&req), expected);
    }

    #[test]
    fn put_with_body_includes_length_type_and_sorted_query() {
        let mut req = Request::new(
            Url::parse("https://myaccount.blob.core.windows.net/c/dir/a%20b.txt?comp=block&blockid=QQ%3D%3D")
                .unwrap(),
            Method::Put,
        );
        req.insert_header("content-type", "text/plain");
        req.insert_header("x-ms-date", "d");
        req.set_body(b"hello".to_vec());

        let expected = "PUT\n\n\n5\n\ntext/plain\n\n\n\n\n\n\n\
x-ms-date:d\n\
/myaccount/c/dir/a%20b.txt\nblockid:QQ==\ncomp:block";
        assert_eq!(policy().string_to_sign(&req), expected);
    }

    #[test]
    fn signature_matches_independent_hmac() {
        // Expected computed with: printf 'GET\n' | openssl dgst -sha256 -hmac testkey -binary | base64
        assert_eq!(policy().signature("GET\n"), "TdAXRL0xAtENrJPLf4LYE2eV+Xt5nHj0lPlZ41ss9ag=");
    }

    #[test]
    fn debug_redacts_key() {
        assert!(!format!("{:?}", policy()).contains("dGVzdGtleQ"));
    }
}
