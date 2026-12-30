//! Reading and changing a blob's HTTP headers, metadata and index tags.
//!
//! Set Blob Properties and Set Blob Metadata replace everything they cover,
//! so what stays is read first and sent back. The etag makes sure nothing
//! changed in between. Metadata names come and go as HTTP header names, so
//! editing metadata leaves all names in lower case (Azure ignores case).

use std::collections::{BTreeMap, HashMap};

use azure_storage_blob::{
    models::{
        BlobClientGetPropertiesResultHeaders, BlobClientSetMetadataOptions, BlobClientSetPropertiesOptions, BlobTags,
    },
    BlobClient,
};

use super::client::AccountClient;
use crate::storage::{changed, Details, DetailsChange, Headers, Result, StorageError, MAX_TAGS};

fn blob(client: &AccountClient, container: &str, name: &str) -> BlobClient {
    client.service.blob_container_client(container).blob_client(name)
}

fn headers(p: &impl BlobClientGetPropertiesResultHeaders) -> azure_core::Result<Headers> {
    Ok(Headers {
        content_type: p.content_type()?,
        content_encoding: p.content_encoding()?,
        content_language: p.content_language()?,
        content_disposition: p.content_disposition()?,
        cache_control: p.cache_control()?,
    })
}

async fn tags(blob: &BlobClient) -> azure_core::Result<BTreeMap<String, String>> {
    let set = blob.get_tags(None).await?.into_model()?.blob_tag_set.unwrap_or_default();
    Ok(set.into_iter().filter_map(|t| Some((t.key?, t.value.unwrap_or_default()))).collect())
}

pub async fn read(client: &AccountClient, container: &str, name: &str) -> Result<Details> {
    let blob = blob(client, container, name);
    let p = blob.get_properties(None).await?;
    let (tags, no_tags_reason) = match tags(&blob).await.map_err(StorageError::from) {
        Ok(t) => (Some(t), None),
        Err(e) if e.is_auth() => return Err(e),
        // Accounts with a hierarchical namespace have none, and reading them
        // is a permission of its own.
        Err(e) => (None, Some(e.to_string())),
    };
    Ok(Details { headers: headers(&p)?, metadata: p.metadata()?.into_iter().collect(), tags, no_tags_reason })
}

pub async fn change(client: &AccountClient, container: &str, name: &str, change: &DetailsChange) -> Result<()> {
    let blob = blob(client, container, name);
    if change.headers != Headers::default() || !change.metadata.is_empty() {
        let p = blob.get_properties(None).await?;
        let mut etag = p.etag()?;
        let old = headers(&p)?;
        let new = old.clone().with(&change.headers);
        if new != old {
            let options = BlobClientSetPropertiesOptions {
                blob_content_type: new.content_type,
                blob_content_encoding: new.content_encoding,
                blob_content_language: new.content_language,
                blob_content_disposition: new.content_disposition,
                blob_cache_control: new.cache_control,
                blob_content_md5: p.content_md5()?,
                if_match: etag,
                ..Default::default()
            };
            let done = blob.set_properties(Some(options)).await?;
            etag = done.headers().get_optional_string(&"etag".into()).map(Into::into);
        }
        if let Some(new) = changed(&p.metadata()?.into_iter().collect(), &change.metadata) {
            let new: HashMap<String, String> = new.into_iter().collect();
            blob.set_metadata(&new, Some(BlobClientSetMetadataOptions { if_match: etag, ..Default::default() })).await?;
        }
    }
    if !change.tags.is_empty() {
        if let Some(new) = changed(&tags(&blob).await?, &change.tags) {
            if new.len() > MAX_TAGS {
                return Err(StorageError::other(format!("it would have {} tags; {MAX_TAGS} is the most", new.len())));
            }
            let new: HashMap<String, String> = new.into_iter().collect();
            blob.set_tags(BlobTags::from(new).try_into()?, None).await?;
        }
    }
    Ok(())
}
