//! The OneDrive / SharePoint backend against a mock Microsoft Graph. These
//! check the requests this app sends and how it reads the answers; they do
//! not prove Graph itself behaves as mocked.

use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use azure_blob_core::{
    accounts::new_account_id,
    backends::graph::{DriveSet, GraphClient, TokenSource, CHUNK_SIZE},
    listing::list_flat,
    ops::{self, OpError, PasteMode},
    storage::{self, CancelToken, ContinueFrom, LinkRequest, SessionSlot, UploadSession},
    transfers::{download_blob, download_version},
    ErrorKind, Storage,
};
use serde_json::json;
use wiremock::{
    matchers::{body_partial_json, header, method, path, query_param},
    Mock, MockServer, Request, ResponseTemplate,
};

struct FixedToken;

#[async_trait]
impl TokenSource for FixedToken {
    async fn token(&self) -> storage::Result<String> {
        Ok("tok".into())
    }
}

/// A mock Graph with one drive, "Documents" (id `d1`), and a client for it.
async fn setup() -> (MockServer, GraphClient) {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/me/drives"))
        .and(header("authorization", "Bearer tok"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "value": [
            { "id": "d1", "name": "Documents" }, { "id": "d2", "name": "Archive" }, { "id": "d3", "name": "Archive" }
        ] })))
        .mount(&server)
        .await;
    let client = GraphClient::with_base(Arc::new(FixedToken), DriveSet::Mine, &server.uri());
    (server, client)
}

fn file(name: &str, size: u64) -> serde_json::Value {
    json!({ "id": format!("id-{name}"), "name": name, "size": size, "lastModifiedDateTime": "2024-01-02T03:04:05Z",
            "file": { "mimeType": "text/plain" } })
}

fn folder(name: &str) -> serde_json::Value {
    json!({ "id": format!("id-{name}"), "name": name, "size": 0, "folder": { "childCount": 1 } })
}

fn temp_file(bytes: &[u8]) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("abc-graph-{}", new_account_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("f.txt");
    std::fs::write(&p, bytes).unwrap();
    p
}

async fn requests(server: &MockServer, verb: &str) -> Vec<Request> {
    server.received_requests().await.unwrap().into_iter().filter(|r| r.method.as_str() == verb).collect()
}

#[tokio::test]
async fn drives_are_listed_by_unique_name() {
    let (_server, c) = setup().await;
    assert_eq!(c.list_roots().await.unwrap(), ["Documents", "Archive", "Archive (2)"]);
    assert_eq!(c.exists("Nope", "a.txt").await.unwrap_err().kind(), ErrorKind::NotFound);
}

#[tokio::test]
async fn sharepoint_site_is_resolved_and_its_libraries_listed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/sites/contoso.sharepoint.com:/sites/Team%20A"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "contoso.sharepoint.com,1,2", "displayName": "Team A" })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/sites/contoso.sharepoint.com%2C1%2C2/drives"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "value": [{ "id": "lib1", "name": "Shared Documents" }] })))
        .mount(&server)
        .await;
    let lookup = GraphClient::with_base(Arc::new(FixedToken), DriveSet::Mine, &server.uri());
    let site = lookup.resolve_site("https://contoso.sharepoint.com/sites/Team A/").await.unwrap();
    assert_eq!((site.id.as_str(), site.display_name.as_deref()), ("contoso.sharepoint.com,1,2", Some("Team A")));
    let c = GraphClient::with_base(Arc::new(FixedToken), DriveSet::Site { site_id: site.id }, &server.uri());
    assert_eq!(c.list_roots().await.unwrap(), ["Shared Documents"]);
    assert!(lookup.resolve_site("not a url at all ://").await.is_err());
}

#[tokio::test]
async fn followed_and_searched_sites_are_listed() {
    let (server, c) = setup().await;
    let site = |id: &str| json!({ "value": [{ "id": id, "displayName": id, "webUrl": format!("https://x.sharepoint.com/sites/{id}") }] });
    Mock::given(method("GET"))
        .and(path("/me/followedSites"))
        .respond_with(ResponseTemplate::new(200).set_body_json(site("mine")))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/sites"))
        .and(query_param("search", "R&D team"))
        .respond_with(ResponseTemplate::new(200).set_body_json(site("rd")))
        .mount(&server)
        .await;
    assert_eq!(c.followed_sites().await.unwrap()[0].id, "mine");
    let found = c.search_sites(" R&D team ").await.unwrap();
    assert_eq!(found[0].web_url.as_deref(), Some("https://x.sharepoint.com/sites/rd"));
}

#[tokio::test]
async fn folders_list_with_encoded_paths_and_paging() {
    let (server, c) = setup().await;
    let next = format!("{}/drives/d1/items/x/children?$skiptoken=abc", server.uri());
    Mock::given(method("GET"))
        .and(path("/drives/d1/root:/dir%20one/a%23b:/children"))
        .and(query_param("$top", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "value": [folder("sub"), file("x.txt", 5)], "@odata.nextLink": next })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/drives/d1/items/x/children"))
        .and(query_param("$skiptoken", "abc"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "value": [file("y.txt", 7)] })))
        .mount(&server)
        .await;

    let page = c.list_folder("Documents", "dir one/a#b/", None, 2, false).await.unwrap();
    assert_eq!(page.folders, ["dir one/a#b/sub/"]);
    assert_eq!(page.blobs.len(), 1);
    let b = &page.blobs[0];
    assert_eq!((b.name.as_str(), b.size, b.last_modified_ms), ("dir one/a#b/x.txt", 5, Some(1_704_164_645_000)));
    assert_eq!(b.content_type.as_deref(), Some("text/plain"));

    let page2 = c.list_folder("Documents", "dir one/a#b/", page.next_marker.as_deref(), 2, false).await.unwrap();
    assert_eq!(page2.blobs[0].name, "dir one/a#b/y.txt");
    assert_eq!(page2.next_marker, None);

    // A marker from somewhere else is never followed.
    assert!(c.list_folder("Documents", "", Some("https://evil.example/steal"), 2, false).await.is_err());
}

#[tokio::test]
async fn recursive_listing_walks_every_folder() {
    let (server, c) = setup().await;
    let kids = |p: &str, body: serde_json::Value| {
        Mock::given(method("GET")).and(path(p.to_string())).respond_with(ResponseTemplate::new(200).set_body_json(body))
    };
    kids("/drives/d1/root:/top:/children", json!({ "value": [folder("a"), file("x.txt", 1), folder("b")] })).mount(&server).await;
    kids("/drives/d1/root:/top/a:/children", json!({ "value": [file("y.txt", 2), folder("deep")] })).mount(&server).await;
    kids("/drives/d1/root:/top/a/deep:/children", json!({ "value": [file("z.txt", 3)] })).mount(&server).await;
    kids("/drives/d1/root:/top/b:/children", json!({ "value": [] })).mount(&server).await;
    Mock::given(method("GET"))
        .and(path("/drives/d1/root:/missing:/children"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({ "error": { "code": "itemNotFound", "message": "gone" } })))
        .mount(&server)
        .await;

    let mut all = list_flat(&c, "Documents", "top/", false).await.unwrap();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    let seen: Vec<(&str, bool)> = all.iter().map(|e| (e.name.as_str(), e.is_directory)).collect();
    assert_eq!(
        seen,
        [("top/a", true), ("top/a/deep", true), ("top/a/deep/z.txt", false), ("top/a/y.txt", false), ("top/b", true), ("top/x.txt", false)]
    );
    assert!(list_flat(&c, "Documents", "missing/", false).await.unwrap().is_empty(), "nothing under a missing folder");

    // Folder totals count files only.
    let stats = azure_blob_core::folder_stats(&c, "Documents", "top/", 20).await.unwrap();
    assert_eq!((stats.files, stats.bytes, stats.truncated), (3, 6, false));
}

#[tokio::test]
async fn small_upload_is_one_put_and_parent_folder_is_checked_once() {
    let (server, c) = setup().await;
    Mock::given(method("GET"))
        .and(path("/drives/d1/root:/docs"))
        .respond_with(ResponseTemplate::new(200).set_body_json(folder("docs")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/drives/d1/root:/docs/note%201.txt:/content"))
        .and(query_param("@microsoft.graph.conflictBehavior", "replace"))
        .and(header("authorization", "Bearer tok"))
        .and(header("content-type", "text/plain"))
        .respond_with(ResponseTemplate::new(201).set_body_json(file("note 1.txt", 5)))
        .expect(2)
        .mount(&server)
        .await;
    let local = temp_file(b"hello");
    for _ in 0..2 {
        let sent = c.upload_file("Documents", "docs/note 1.txt", &local, Arc::new(|_| {}), &CancelToken::new()).await.unwrap();
        assert_eq!(sent, 5);
    }
    assert_eq!(requests(&server, "PUT").await[0].body, b"hello");
}

#[tokio::test]
async fn missing_parent_folders_are_created_before_upload() {
    let (server, c) = setup().await;
    let not_found = || ResponseTemplate::new(404).set_body_json(json!({ "error": { "code": "itemNotFound", "message": "no" } }));
    Mock::given(method("GET")).and(path("/drives/d1/root:/a/b")).respond_with(not_found()).mount(&server).await;
    Mock::given(method("GET")).and(path("/drives/d1/root:/a")).respond_with(not_found()).mount(&server).await;
    Mock::given(method("GET")).and(path("/drives/d1/root")).respond_with(ResponseTemplate::new(200).set_body_json(folder("root"))).mount(&server).await;
    Mock::given(method("POST"))
        .and(path("/drives/d1/root/children"))
        .and(body_partial_json(json!({ "name": "a", "folder": {}, "@microsoft.graph.conflictBehavior": "fail" })))
        .respond_with(ResponseTemplate::new(201).set_body_json(folder("a")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/drives/d1/root:/a:/children"))
        .and(body_partial_json(json!({ "name": "b" })))
        .respond_with(ResponseTemplate::new(201).set_body_json(folder("b")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT")).and(path("/drives/d1/root:/a/b/f.txt:/content")).respond_with(ResponseTemplate::new(201)).expect(1).mount(&server).await;
    c.upload_file("Documents", "a/b/f.txt", &temp_file(b"x"), Arc::new(|_| {}), &CancelToken::new()).await.unwrap();
}

#[tokio::test]
async fn large_upload_goes_through_a_session_in_ordered_chunks() {
    let (server, c) = setup().await;
    Mock::given(method("GET")).and(path("/drives/d1/root")).respond_with(ResponseTemplate::new(200).set_body_json(folder("root"))).mount(&server).await;
    Mock::given(method("POST"))
        .and(path("/drives/d1/root:/big.bin:/createUploadSession"))
        .and(body_partial_json(json!({ "item": { "@microsoft.graph.conflictBehavior": "replace" } })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "uploadUrl": format!("{}/upload/s1", server.uri()) })))
        .mount(&server)
        .await;
    Mock::given(method("PUT")).and(path("/upload/s1")).respond_with(ResponseTemplate::new(202)).mount(&server).await;

    let size = CHUNK_SIZE + 5;
    let local = temp_file(&vec![7u8; size as usize]);
    let reported = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let r2 = reported.clone();
    let progress = Arc::new(move |n| {
        r2.fetch_add(n, std::sync::atomic::Ordering::Relaxed);
    });
    assert_eq!(c.upload_file("Documents", "big.bin", &local, progress, &CancelToken::new()).await.unwrap(), size);
    assert_eq!(reported.load(std::sync::atomic::Ordering::Relaxed), size);

    let puts = requests(&server, "PUT").await;
    let ranges: Vec<&str> = puts.iter().map(|r| r.headers["content-range"].to_str().unwrap()).collect();
    assert_eq!(ranges, [format!("bytes 0-{}/{size}", CHUNK_SIZE - 1), format!("bytes {CHUNK_SIZE}-{}/{size}", size - 1)]);
    assert_eq!((puts[0].body.len() as u64, puts[1].body.len()), (CHUNK_SIZE, 5));
    assert!(puts.iter().all(|r| !r.headers.contains_key("authorization")), "the upload URL is pre-authorised");
}

#[tokio::test]
async fn cancelled_session_upload_is_dropped() {
    let (server, c) = setup().await;
    Mock::given(method("GET")).and(path("/drives/d1/root")).respond_with(ResponseTemplate::new(200).set_body_json(folder("root"))).mount(&server).await;
    Mock::given(method("POST"))
        .and(path("/drives/d1/root:/big.bin:/createUploadSession"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "uploadUrl": format!("{}/upload/s2", server.uri()) })))
        .mount(&server)
        .await;
    Mock::given(method("PUT")).and(path("/upload/s2")).respond_with(ResponseTemplate::new(202)).mount(&server).await;
    Mock::given(method("DELETE")).and(path("/upload/s2")).respond_with(ResponseTemplate::new(204)).expect(1).mount(&server).await;

    let local = temp_file(&vec![1u8; (2 * CHUNK_SIZE + 1) as usize]);
    let cancel = CancelToken::new();
    let stop = cancel.clone();
    let r = c.upload_file("Documents", "big.bin", &local, Arc::new(move |_| stop.cancel()), &cancel).await;
    assert!(matches!(r, Err(azure_blob_core::storage::TransferError::Cancelled)), "{r:?}");
    assert_eq!(requests(&server, "PUT").await.len(), 1, "no chunk is sent after cancelling");
}

#[tokio::test]
async fn copy_is_started_then_watched_until_it_completes() {
    let (server, c) = setup().await;
    Mock::given(method("GET")).and(path("/drives/d2/root:/in")).respond_with(ResponseTemplate::new(200).set_body_json(folder("in"))).mount(&server).await;
    Mock::given(method("POST"))
        .and(path("/drives/d1/root:/docs/a.txt:/copy"))
        .and(query_param("@microsoft.graph.conflictBehavior", "replace"))
        .and(body_partial_json(json!({ "parentReference": { "driveId": "d2", "id": "id-in" }, "name": "b.txt" })))
        .respond_with(ResponseTemplate::new(202).insert_header("location", format!("{}/monitor/1", server.uri())))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/monitor/1"))
        .respond_with(ResponseTemplate::new(202).set_body_json(json!({ "status": "inProgress" })))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/monitor/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": "completed" })))
        .mount(&server)
        .await;
    c.copy("Documents", "docs/a.txt", "Archive", "in/b.txt").await.unwrap();
    let polls: Vec<_> = requests(&server, "GET").await.into_iter().filter(|r| r.url.path() == "/monitor/1").collect();
    assert_eq!(polls.len(), 2);
    assert!(polls.iter().all(|r| !r.headers.contains_key("authorization")), "the monitor URL is pre-authorised");
}

#[tokio::test]
async fn failed_copy_reports_graphs_reason() {
    let (server, c) = setup().await;
    Mock::given(method("GET")).and(path("/drives/d1/root")).respond_with(ResponseTemplate::new(200).set_body_json(folder("root"))).mount(&server).await;
    Mock::given(method("POST"))
        .and(path("/drives/d1/root:/a.txt:/copy"))
        .respond_with(ResponseTemplate::new(202).insert_header("location", format!("{}/monitor/2", server.uri())))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/monitor/2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "status": "failed", "error": { "code": "quota", "message": "out of space" } })))
        .mount(&server)
        .await;
    let e = c.copy("Documents", "a.txt", "Documents", "b.txt").await.unwrap_err();
    assert_eq!(e.to_string(), "copy of a.txt failed: out of space");
}

#[tokio::test]
async fn rename_folder_delete_and_new_folder_use_real_folder_calls() {
    let (server, c) = setup().await;
    let not_found = || ResponseTemplate::new(404).set_body_json(json!({ "error": { "code": "itemNotFound", "message": "no" } }));
    Mock::given(method("GET")).and(path("/drives/d1/root:/docs/new%20name")).respond_with(not_found()).mount(&server).await;
    Mock::given(method("GET")).and(path("/drives/d1/root:/docs")).respond_with(ResponseTemplate::new(200).set_body_json(folder("docs"))).mount(&server).await;
    Mock::given(method("PATCH"))
        .and(path("/drives/d1/root:/docs/old"))
        .and(query_param("@microsoft.graph.conflictBehavior", "fail"))
        .and(body_partial_json(json!({ "name": "new name", "parentReference": { "id": "id-docs" } })))
        .respond_with(ResponseTemplate::new(200).set_body_json(folder("new name")))
        .expect(1)
        .mount(&server)
        .await;
    // Renaming a folder is one request, not a copy of each file.
    let plan = ops::plan_rename(&c, "Documents", "docs/old/", "new name").await.unwrap();
    assert_eq!((plan.len(), plan[0].to.as_str(), plan[0].exists), (1, "docs/new name/", false));
    let r = ops::run_renames(&c, "Documents", plan).await;
    assert_eq!((r.succeeded, r.failed.len()), (1, 0));

    // Deleting a folder is one request too.
    Mock::given(method("DELETE")).and(path("/drives/d1/root:/docs/new%20name")).respond_with(ResponseTemplate::new(204)).expect(1).mount(&server).await;
    Mock::given(method("DELETE")).and(path("/drives/d1/root:/top.txt")).respond_with(ResponseTemplate::new(204)).expect(1).mount(&server).await;
    let r = ops::delete_selection(&c, "Documents", &["top.txt".into()], &["docs/new name/".into()]).await.unwrap();
    assert_eq!((r.succeeded, r.failed.len()), (2, 0));

    // New folder: a real directory; a taken name is reported as such.
    Mock::given(method("POST"))
        .and(path("/drives/d1/root:/docs:/children"))
        .and(body_partial_json(json!({ "name": "fresh" })))
        .respond_with(ResponseTemplate::new(201).set_body_json(folder("fresh")))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/drives/d1/root:/docs:/children"))
        .respond_with(ResponseTemplate::new(409).set_body_json(json!({ "error": { "code": "nameAlreadyExists", "message": "exists" } })))
        .mount(&server)
        .await;
    assert_eq!(ops::create_folder(&c, "Documents", "docs/", "fresh").await.unwrap(), "docs/fresh/");
    match ops::create_folder(&c, "Documents", "docs/", "taken").await {
        Err(OpError::Invalid(m)) => assert_eq!(m, "a file or folder named taken already exists"),
        other => panic!("expected a name clash, got {other:?}"),
    }

    let policy = c.delete_policy().await;
    assert!(policy.known && policy.recycle_bin && !policy.soft_delete_enabled);
}

#[tokio::test]
async fn move_within_a_drive_is_one_request_per_item() {
    let (server, c) = setup().await;
    let not_found = || ResponseTemplate::new(404).set_body_json(json!({ "error": { "code": "itemNotFound", "message": "no" } }));
    Mock::given(method("GET")).and(path("/drives/d1/root:/dest/a.txt")).respond_with(not_found()).mount(&server).await;
    Mock::given(method("GET")).and(path("/drives/d1/root:/dest")).respond_with(ResponseTemplate::new(200).set_body_json(folder("dest"))).mount(&server).await;
    Mock::given(method("PATCH"))
        .and(path("/drives/d1/root:/src/a.txt"))
        .and(body_partial_json(json!({ "name": "a.txt", "parentReference": { "id": "id-dest" } })))
        .respond_with(ResponseTemplate::new(200).set_body_json(file("a.txt", 1)))
        .expect(1)
        .mount(&server)
        .await;
    let plan = ops::plan_paste(&c, "Documents", &["src/a.txt".into()], &[], "Documents", "dest/", PasteMode::Move).await.unwrap();
    let r = ops::run_paste(&c, "Documents", "Documents", plan, &[], PasteMode::Move).await;
    assert_eq!((r.succeeded, r.failed.len()), (1, 0));
}

#[tokio::test]
async fn throttled_requests_are_repeated() {
    let (server, c) = setup().await;
    Mock::given(method("GET"))
        .and(path("/drives/d1/root:/a.txt"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "0"))
        .up_to_n_times(2)
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/drives/d1/root:/a.txt")).respond_with(ResponseTemplate::new(200).set_body_json(file("a.txt", 9))).mount(&server).await;
    let p = c.properties("Documents", "a.txt").await.unwrap();
    assert_eq!((p.size, p.content_type.as_deref(), p.last_modified_ms), (Some(9), Some("text/plain"), Some(1_704_164_645_000)));
}

#[tokio::test]
async fn errors_keep_their_meaning() {
    let (server, c) = setup().await;
    Mock::given(method("GET"))
        .and(path("/drives/d1/root:/gone.txt"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({ "error": { "code": "itemNotFound", "message": "The resource could not be found." } })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/drives/d1/root:/locked.txt"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({ "error": { "code": "InvalidAuthenticationToken", "message": "Access token has expired." } })))
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/drives/d1/root:/odd.txt")).respond_with(ResponseTemplate::new(500)).mount(&server).await;

    assert!(!c.exists("Documents", "gone.txt").await.unwrap());
    let e = c.properties("Documents", "gone.txt").await.unwrap_err();
    assert_eq!((e.kind(), e.to_string().as_str()), (ErrorKind::NotFound, "The resource could not be found. (itemNotFound)"));
    let e = c.properties("Documents", "locked.txt").await.unwrap_err();
    assert!(e.is_auth(), "an expired token asks for sign-in: {e}");
    let e = c.properties("Documents", "odd.txt").await.unwrap_err();
    assert_eq!((e.kind(), e.to_string().as_str()), (ErrorKind::Interrupted, "the request failed (HTTP 500)"));
    assert!(c.create_root("x").await.is_err() && c.delete_root("Documents").await.is_err());
}

#[tokio::test]
async fn download_follows_the_redirect_to_the_content() {
    let (server, c) = setup().await;
    Mock::given(method("GET"))
        .and(path("/drives/d1/root:/docs/a.txt:/content"))
        .and(header("authorization", "Bearer tok"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", format!("{}/dl/1", server.uri())))
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/dl/1")).respond_with(ResponseTemplate::new(200).set_body_bytes(b"file body".to_vec())).mount(&server).await;
    let dest = std::env::temp_dir().join(format!("abc-graph-dl-{}", new_account_id()));
    let n = download_blob(&c, "Documents", "docs/a.txt", &dest, Arc::new(|_| {}), &CancelToken::new()).await.unwrap();
    assert_eq!((n, std::fs::read(&dest).unwrap()), (9, b"file body".to_vec()));
    let _ = std::fs::remove_file(dest);
}

#[tokio::test]
async fn share_link_asks_for_a_view_link_and_reports_the_real_expiry() {
    let (server, c) = setup().await;
    Mock::given(method("POST"))
        .and(path("/drives/d1/root:/dir%20a/f.txt:/createLink"))
        .and(body_partial_json(json!({ "type": "view", "scope": "organization" })))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "id": "p", "roles": ["read"], "expirationDateTime": "2030-01-02T03:04:05Z",
            "link": { "type": "view", "webUrl": "https://contoso.sharepoint.com/x" } })))
        .mount(&server)
        .await;
    // An older link without an expiry comes back for the folder.
    Mock::given(method("POST"))
        .and(path("/drives/d1/root:/dir%20a:/createLink"))
        .and(body_partial_json(json!({ "scope": "anonymous" })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "p", "link": { "webUrl": "https://1drv.ms/y" } })))
        .mount(&server)
        .await;
    let ask = |organization| LinkRequest { lifetime: Duration::from_secs(3600), organization };
    let link = ops::share_link(&c, "Documents", "dir a/f.txt", &ask(true)).await.unwrap();
    assert_eq!((link.url.as_str(), link.expires_ms), ("https://contoso.sharepoint.com/x", Some(1_893_553_445_000)));
    let link = ops::share_link(&c, "Documents", "dir a/", &ask(false)).await.unwrap();
    assert_eq!((link.url.as_str(), link.expires_ms), ("https://1drv.ms/y", None));

    let sent: serde_json::Value = requests(&server, "POST").await[0].body_json().unwrap();
    let expiry = sent["expirationDateTime"].as_str().unwrap();
    assert!(expiry.len() == 20 && expiry.starts_with("20") && expiry.ends_with('Z'), "{expiry}");
}

#[tokio::test]
async fn versions_are_listed_saved_and_restored() {
    let (server, c) = setup().await;
    let next = format!("{}/more", server.uri());
    Mock::given(method("GET"))
        .and(path("/drives/d1/root:/f.txt:/versions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "@odata.nextLink": next, "value": [
            { "id": "3.0", "size": 9, "lastModifiedDateTime": "2024-01-02T03:04:05Z", "lastModifiedBy": { "user": { "displayName": "Ann" } } },
            { "id": "2.0", "size": 5, "lastModifiedDateTime": "2024-01-01T00:00:00Z" } ] })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/more"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "value": [{ "id": "1.0" }] })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/drives/d1/root:/f.txt:/versions/2.0/content"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"older"))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/drives/d1/root:/f.txt:/versions/2.0/restoreVersion"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let v = c.list_versions("Documents", "f.txt").await.unwrap();
    let seen: Vec<_> = v.iter().map(|v| (v.id.as_str(), v.current, v.size, v.modified_by.as_deref())).collect();
    assert_eq!(seen, [("3.0", true, Some(9), Some("Ann")), ("2.0", false, Some(5), None), ("1.0", false, None, None)]);

    let dest = temp_file(b"");
    download_version(&c, "Documents", "f.txt", "2.0", &dest, Arc::new(|_| {}), &CancelToken::new()).await.unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), b"older");
    c.restore_version("Documents", "f.txt", "2.0").await.unwrap();
    assert!(matches!(ops::set_tier(&c, "Documents", &["f.txt".into()], &[], "Cool").await, Err(OpError::Invalid(_))));
}

// ---- resuming ----

#[tokio::test]
async fn an_upload_session_goes_on_at_the_byte_graph_waits_for() {
    let (server, c) = setup().await;
    let url = format!("{}/upload/s3", server.uri());
    let size = 2 * CHUNK_SIZE + 5;
    Mock::given(method("GET"))
        .and(path("/upload/s3"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "nextExpectedRanges": [format!("{CHUNK_SIZE}-")] })))
        .mount(&server)
        .await;
    Mock::given(method("PUT")).and(path("/upload/s3")).respond_with(ResponseTemplate::new(202)).mount(&server).await;
    let slot = SessionSlot::new(Some(UploadSession { id: url, secret: true }), |_| {});
    let local = temp_file(&vec![7u8; size as usize]);
    c.upload("Documents", "big.bin", &local, &slot, Arc::new(|_| {}), &CancelToken::new()).await.unwrap();
    let ranges: Vec<String> = requests(&server, "PUT").await.iter().map(|r| r.headers["content-range"].to_str().unwrap().into()).collect();
    assert_eq!(ranges[0], format!("bytes {CHUNK_SIZE}-{}/{size}", 2 * CHUNK_SIZE - 1));
    assert_eq!(ranges.len(), 2);
    assert!(requests(&server, "GET").await.iter().all(|r| !r.url.path().starts_with("/upload") || !r.headers.contains_key("authorization")));
}

#[tokio::test]
async fn an_expired_upload_session_is_replaced() {
    let (server, c) = setup().await;
    Mock::given(method("GET")).and(path("/drives/d1/root")).respond_with(ResponseTemplate::new(200).set_body_json(folder("root"))).mount(&server).await;
    Mock::given(method("GET")).and(path("/upload/old")).respond_with(ResponseTemplate::new(404)).mount(&server).await;
    Mock::given(method("POST"))
        .and(path("/drives/d1/root:/big.bin:/createUploadSession"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "uploadUrl": format!("{}/upload/new", server.uri()) })))
        .mount(&server)
        .await;
    Mock::given(method("PUT")).and(path("/upload/new")).respond_with(ResponseTemplate::new(202)).expect(2).mount(&server).await;
    let slot = SessionSlot::new(Some(UploadSession { id: format!("{}/upload/old", server.uri()), secret: true }), |_| {});
    let local = temp_file(&vec![7u8; CHUNK_SIZE as usize + 1]);
    c.upload("Documents", "big.bin", &local, &slot, Arc::new(|_| {}), &CancelToken::new()).await.unwrap();
    let now = slot.get().unwrap();
    assert!(now.secret && now.id.ends_with("/upload/new"));
}

#[tokio::test]
async fn downloads_ask_for_the_rest_and_say_where_it_starts() {
    let (server, c) = setup().await;
    Mock::given(method("GET"))
        .and(path("/drives/d1/root:/f.bin:/content"))
        .and(wiremock::matchers::header("range", "bytes=3-"))
        .and(wiremock::matchers::header("accept-encoding", "identity"))
        .respond_with(ResponseTemplate::new(206).insert_header("content-range", "bytes 3-6/7").insert_header("etag", "\"e1\"").set_body_bytes(b"defg"))
        .mount(&server)
        .await;
    let from = ContinueFrom { offset: 3, etag: "\"e1\"".into() };
    let d = c.download_from("Documents", "f.bin", Some(&from)).await.unwrap();
    assert_eq!((d.start, d.size, d.etag.as_deref()), (3, Some(7), Some("\"e1\"")));
}

#[tokio::test]
async fn upload_addresses_never_show_in_errors() {
    let (_server, c) = setup().await;
    // Nothing listens here.
    let url = "http://127.0.0.1:9/upload/top-secret".to_string();
    let slot = SessionSlot::new(Some(UploadSession { id: url, secret: true }), |_| {});
    let e = c.upload("Documents", "big.bin", &temp_file(b"x"), &slot, Arc::new(|_| {}), &CancelToken::new()).await.unwrap_err();
    assert!(e.is_interrupted());
    assert!(!format!("{e} {e:?}").contains("top-secret"), "{e:?}");
}
