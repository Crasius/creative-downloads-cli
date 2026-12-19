//! `cdl post apply` end to end against a loopback gateway: the first run creates, uploads, saves
//! and publishes; a rerun with the same file reads only; `--dry-run` writes nothing.

use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::commands::media_tests::{
    COMMUNITY, PNG, POST, PUBLISHER, asset, calls, community_json, gateway, request_body, run,
    write,
};

const CREATION: &str = "00000000-0000-0000-0000-000000000001";
const VARIANT: &str = "00000000-0000-0000-0000-000000000002";
const PACKAGE: &str = "00000000-0000-0000-0000-000000000003";

fn post_file() -> String {
    format!(
        "---\nkey: release-1.4.0\ncommunity: {COMMUNITY}\ntitle: Version 1.4.0\naccess: members\n\
         tiers: [Builder, Studio]\ntags: [release]\ncollection: Release notes\npackage: last\n\
         publish: true\nmail: false\n---\n# Version 1.4.0\n\n![Boss](boss.png)\n\n\
         <!-- paywall tiers=\"Studio\" -->\n\nThe studio notes.\n\n<!-- download package=\"last\" -->\n"
    )
}

fn publish_result() -> String {
    json!({
        "state": "handedOff", "planId": asset(9), "creationId": CREATION, "variantId": VARIANT,
        "packageId": PACKAGE, "version": 4
    })
    .to_string()
}

async fn mount_reads(server: &MockServer, found: &[Value]) {
    Mock::given(method("GET"))
        .and(path(format!("/creators/v1/communities/{COMMUNITY}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(community_json(5)))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/creators/v1/posts"))
        .and(query_param("communityId", COMMUNITY))
        .and(query_param("key", "release-1.4.0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(found))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/creators/v1/communities/{COMMUNITY}/tiers")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "tiers": [
                { "id": "101", "title": "Builder", "providerKey": "patreon", "amountCents": 500 },
                { "id": "102", "title": "Studio", "providerKey": "patreon", "amountCents": 1500 }
            ],
            "isComplete": true
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/creators/v1/communities/{COMMUNITY}/collections")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            { "id": asset(40), "title": "Release notes", "communityId": COMMUNITY }
        ])))
        .mount(server)
        .await;
}

/// The editor view of the post after a save of `saved`.
fn saved_post(saved: &Value, status: &str, row_version: u32) -> Value {
    let mut post = saved.clone();
    let fields = post.as_object_mut().unwrap();
    for (name, value) in [
        ("id", json!(POST)),
        ("slug", json!("version-1-4-0")),
        ("status", json!(status)),
        ("bodySchemaVersion", json!(2)),
        ("publisherId", json!(PUBLISHER)),
        ("rowVersion", json!(row_version)),
        ("mediaViewGrants", json!({ (asset(1)): "grant-1" })),
    ] {
        fields.insert(name.to_owned(), value);
    }
    post
}

#[tokio::test]
async fn the_first_run_creates_and_publishes_and_a_rerun_changes_nothing() {
    let root = tempfile::tempdir().unwrap();
    let file = write(root.path(), "release.md", post_file().as_bytes());
    write(root.path(), "boss.png", PNG);
    let result = write(root.path(), "publish.json", publish_result().as_bytes());
    let arguments = ["post", "apply", file.as_str(), "--publish-result", result.as_str()];

    let server = gateway().await;
    mount_reads(&server, &[]).await;
    let created = json!({ "id": POST, "slug": "version-1-4-0", "title": "Version 1.4.0",
        "status": "Draft", "access": "Public", "body": "", "publisherId": PUBLISHER,
        "rowVersion": 1, "key": "release-1.4.0", "communityId": COMMUNITY });
    Mock::given(method("POST"))
        .and(path("/creators/v1/posts"))
        .respond_with(ResponseTemplate::new(201).set_body_json(&created))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path(format!("/creators/v1/posts/{POST}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(&created))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/creators/v1/posts/{POST}/publish")))
        .respond_with(ResponseTemplate::new(200).set_body_json(&created))
        .mount(&server)
        .await;
    run(&server, &arguments).await.unwrap();
    assert_eq!(
        calls(&server).await,
        [
            format!("GET /creators/v1/communities/{COMMUNITY}"),
            "GET /creators/v1/posts".to_owned(),
            format!("GET /creators/v1/communities/{COMMUNITY}/tiers"),
            format!("GET /creators/v1/communities/{COMMUNITY}/collections"),
            "POST /content/v1/media".to_owned(),
            "POST /creators/v1/posts".to_owned(),
            format!("PUT /creators/v1/posts/{POST}"),
            format!("POST /creators/v1/posts/{POST}/publish"),
        ]
    );
    let create = request_body(&server, "POST /creators/v1/posts").await;
    assert_eq!(
        create,
        json!({ "title": "Version 1.4.0", "communityId": COMMUNITY, "key": "release-1.4.0" })
    );
    let saved = request_body(&server, &format!("PUT /creators/v1/posts/{POST}")).await;
    assert_eq!(saved["key"], "release-1.4.0");
    assert_eq!(saved["access"], "Members");
    assert_eq!(saved["requiredTierIds"], json!(["101", "102"]));
    assert_eq!(saved["tags"], json!(["release"]));
    assert_eq!(saved["collectionId"], asset(40));
    assert_eq!(saved["sendMail"], false);
    assert_eq!(saved["commentsEnabled"], true);
    assert_eq!(
        (&saved["creationId"], &saved["variantId"], &saved["packageId"]),
        (&json!(CREATION), &json!(VARIANT), &json!(PACKAGE))
    );
    let body: Value = serde_json::from_str(saved["body"].as_str().unwrap()).unwrap();
    assert_eq!(body["content"][1]["attrs"]["mediaAssetId"], asset(1));
    assert_eq!(body["content"][2], json!({ "type": "paywall", "attrs": { "tierIds": ["102"] } }));
    assert_eq!(body["content"][4]["attrs"]["packageId"], PACKAGE);

    // The rerun finds the post by its key, reads the stored image back and saves nothing.
    let writes = rerun(&saved, &arguments).await;
    assert!(writes.is_empty(), "a rerun writes nothing: {writes:?}");
}

/// Runs `arguments` against a gateway that holds the post of `saved`; the calls that write.
async fn rerun(saved: &Value, arguments: &[&str]) -> Vec<String> {
    let again = MockServer::start().await;
    let stored = saved_post(saved, "Published", 3);
    mount_reads(
        &again,
        &[json!({ "id": POST, "slug": "version-1-4-0", "title": "Version 1.4.0",
        "status": "Published", "access": "Members", "key": "release-1.4.0" })],
    )
    .await;
    Mock::given(method("GET"))
        .and(path(format!("/creators/v1/posts/{POST}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(&stored))
        .mount(&again)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/assets/media/{}.bin", asset(1))))
        .and(query_param("view", "grant-1"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(PNG))
        .mount(&again)
        .await;
    run(&again, arguments).await.unwrap();
    calls(&again).await.into_iter().filter(|call| !call.starts_with("GET ")).collect()
}

#[tokio::test]
async fn a_dry_run_reads_and_writes_nothing() {
    let root = tempfile::tempdir().unwrap();
    let file = write(root.path(), "release.md", post_file().as_bytes());
    write(root.path(), "boss.png", PNG);
    let result = write(root.path(), "publish.json", publish_result().as_bytes());
    let server = gateway().await;
    mount_reads(&server, &[]).await;
    let arguments =
        ["post", "apply", file.as_str(), "--publish-result", result.as_str(), "--dry-run"];
    run(&server, &arguments).await.unwrap();
    let writes: Vec<String> =
        calls(&server).await.into_iter().filter(|call| !call.starts_with("GET ")).collect();
    assert!(writes.is_empty(), "{writes:?}");
}

#[tokio::test]
async fn an_unknown_paywall_tier_stops_before_any_write() {
    let root = tempfile::tempdir().unwrap();
    let text = post_file().replace("tiers=\"Studio\"", "tiers=\"Gold\"");
    let file = write(root.path(), "release.md", text.as_bytes());
    write(root.path(), "boss.png", PNG);
    let result = write(root.path(), "publish.json", publish_result().as_bytes());
    let server = gateway().await;
    mount_reads(&server, &[]).await;
    let arguments = ["post", "apply", file.as_str(), "--publish-result", result.as_str()];
    let error = run(&server, &arguments).await.unwrap_err();
    assert_eq!(error.exit_code(), 2);
    assert!(error.to_string().contains("are: Builder, Studio"), "{error}");
    let writes: Vec<String> =
        calls(&server).await.into_iter().filter(|call| !call.starts_with("GET ")).collect();
    assert!(writes.is_empty(), "{writes:?}");
}
