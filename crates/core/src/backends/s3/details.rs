//! Reading and changing an object's headers, metadata and tags.
//!
//! S3 can't edit an object, only write it again: headers and metadata are
//! changed by copying the object onto itself. Whatever such a copy would
//! reset is read first and sent along: storage class, encryption, redirect
//! and permissions. S3 keeps the tags itself. Where versioning is on, the
//! object as it was stays behind as a version.

use std::collections::BTreeMap;

use aws_sdk_s3::{
    operation::head_object::HeadObjectOutput,
    types::{MetadataDirective, Permission, StorageClass, Tag, Tagging},
    Client,
};

use super::{copy_source, s3_error, SINGLE_COPY_MAX};
use crate::storage::{changed, Details, DetailsChange, Headers, Result, StorageError, MAX_TAGS};

fn headers(h: &HeadObjectOutput) -> Headers {
    let own = |v: Option<&str>| v.map(str::to_owned);
    Headers {
        content_type: own(h.content_type()),
        content_encoding: own(h.content_encoding()),
        content_language: own(h.content_language()),
        content_disposition: own(h.content_disposition()),
        cache_control: own(h.cache_control()),
    }
}

fn metadata(h: &HeadObjectOutput) -> BTreeMap<String, String> {
    h.metadata().map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default()
}

async fn tags(client: &Client, bucket: &str, key: &str) -> Result<BTreeMap<String, String>> {
    let out = client.get_object_tagging().bucket(bucket).key(key).send().await.map_err(s3_error)?;
    Ok(out.tag_set().iter().map(|t| (t.key().to_string(), t.value().to_string())).collect())
}

pub async fn read(client: &Client, bucket: &str, key: &str) -> Result<Details> {
    let head = client.head_object().bucket(bucket).key(key).send().await.map_err(s3_error)?;
    let (tags, no_tags_reason) = match tags(client, bucket, key).await {
        Ok(t) => (Some(t), None),
        // Not every S3-compatible service has them, and reading them is a
        // permission of its own.
        Err(e) => (None, Some(e.to_string())),
    };
    Ok(Details { headers: headers(&head), metadata: metadata(&head), tags, no_tags_reason })
}

pub async fn change(client: &Client, bucket: &str, key: &str, change: &DetailsChange) -> Result<()> {
    if change.headers != Headers::default() || !change.metadata.is_empty() {
        let head = client.head_object().bucket(bucket).key(key).send().await.map_err(s3_error)?;
        let (old, old_meta) = (headers(&head), metadata(&head));
        let new = old.clone().with(&change.headers);
        let new_meta = changed(&old_meta, &change.metadata);
        if new != old || new_meta.is_some() {
            write_again(client, bucket, key, &head, new, new_meta.unwrap_or(old_meta)).await?;
        }
    }
    if !change.tags.is_empty() {
        if let Some(new) = changed(&tags(client, bucket, key).await?, &change.tags) {
            if new.len() > MAX_TAGS {
                return Err(StorageError::other(format!("it would have {} tags; {MAX_TAGS} is the most", new.len())));
            }
            if new.is_empty() {
                client.delete_object_tagging().bucket(bucket).key(key).send().await.map_err(s3_error)?;
                return Ok(());
            }
            let set: std::result::Result<Vec<Tag>, _> = new.into_iter().map(|(k, v)| Tag::builder().key(k).value(v).build()).collect();
            let tagging = set.and_then(|t| Tagging::builder().set_tag_set(Some(t)).build()).map_err(|e| StorageError::other(e.to_string()))?;
            client.put_object_tagging().bucket(bucket).key(key).tagging(tagging).send().await.map_err(s3_error)?;
        }
    }
    Ok(())
}

async fn write_again(
    client: &Client,
    bucket: &str,
    key: &str,
    head: &HeadObjectOutput,
    headers: Headers,
    metadata: BTreeMap<String, String>,
) -> Result<()> {
    if head.content_length().unwrap_or(0) as u64 > SINGLE_COPY_MAX {
        return Err(StorageError::other("S3 can't change the headers or metadata of a file over 5 GB"));
    }
    let grants = own_permissions(client, bucket, key).await;
    #[allow(deprecated)] // the text form can't be sent
    let expires = head.expires().cloned();
    client
        .copy_object()
        .bucket(bucket)
        .key(key)
        .copy_source(copy_source(bucket, key))
        .set_copy_source_if_match(head.e_tag().map(str::to_owned))
        .metadata_directive(MetadataDirective::Replace)
        .set_metadata(Some(metadata.into_iter().collect()))
        .set_content_type(headers.content_type)
        .set_content_encoding(headers.content_encoding)
        .set_content_language(headers.content_language)
        .set_content_disposition(headers.content_disposition)
        .set_cache_control(headers.cache_control)
        .set_expires(expires)
        // S3 leaves its default class out.
        .storage_class(head.storage_class().cloned().unwrap_or(StorageClass::Standard))
        .set_server_side_encryption(head.server_side_encryption().cloned())
        .set_ssekms_key_id(head.ssekms_key_id().map(str::to_owned))
        .set_bucket_key_enabled(head.bucket_key_enabled())
        .set_website_redirect_location(head.website_redirect_location().map(str::to_owned))
        .set_grant_full_control(grants.to(&Permission::FullControl))
        .set_grant_read(grants.to(&Permission::Read))
        .set_grant_read_acp(grants.to(&Permission::ReadAcp))
        .set_grant_write_acp(grants.to(&Permission::WriteAcp))
        .send()
        .await
        .map_err(s3_error)?;
    Ok(())
}

/// Who may do what with an object, as the headers that grant it.
#[derive(Default)]
struct Grants(Vec<(Permission, String)>);

impl Grants {
    fn to(&self, permission: &Permission) -> Option<String> {
        let who: Vec<&str> = self.0.iter().filter(|(p, _)| p == permission).map(|(_, w)| w.as_str()).collect();
        (!who.is_empty()).then(|| who.join(", "))
    }
}

/// The object's own permissions, if it is open to anyone but its owner. Most
/// buckets don't use them, and some services don't have them.
async fn own_permissions(client: &Client, bucket: &str, key: &str) -> Grants {
    let Ok(acl) = client.get_object_acl().bucket(bucket).key(key).send().await else { return Grants::default() };
    let owner = acl.owner().and_then(|o| o.id());
    let grants: Vec<(Permission, String)> = acl
        .grants()
        .iter()
        .filter_map(|g| {
            let to = g.grantee()?;
            let who = to.uri().map(|u| format!("uri=\"{u}\"")).or_else(|| to.id().map(|id| format!("id=\"{id}\"")))?;
            Some((g.permission()?.clone(), who))
        })
        .collect();
    let others = acl.grants().iter().any(|g| g.grantee().is_some_and(|g| g.id().is_none() || g.id() != owner));
    if others { Grants(grants) } else { Grants::default() }
}
