//! Wire checks of the calls whose request shape matters: full saves with `If-Match`, the JSON
//! Patch of a community edit, the error mapping of a missing publisher, and the personal access
//! token calls.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde_json::json;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use cdl_core::{AccessTokenSource, ApiClient, Result, Secret};

use super::access_tokens::{self, NewAccessToken};
use super::community::{self, CommunityChanges, ImageChange};
use super::post::{self, PostAccess, SavePostRequest};
use super::publisher;

struct FixedToken;

// Written out instead of `#[async_trait]`, which this crate does not depend on.
impl AccessTokenSource for FixedToken {
    fn access_token<'life, 'future>(
        &'life self,
    ) -> Pin<Box<dyn Future<Output = Result<Secret>> + Send + 'future>>
    where
        'life: 'future,
        Self: 'future,
    {
        Box::pin(async { Ok(Secret::new("token")) })
    }
}

pub(super) fn client(server: &MockServer) -> ApiClient {
    let http = cdl_core::http::build_http_client().unwrap();
    ApiClient::new(Url::parse(&server.uri()).unwrap(), http, Arc::new(FixedToken))
}

const POST_ID: &str = "00000000-0000-0000-0000-00000000000a";

fn post_json(row_version: u32) -> serde_json::Value {
    json!({
        "id": POST_ID,
        "slug": "hello",
        "title": "Hello",
        "excerpt": null,
        "coverMediaAssetId": null,
        "status": "Draft",
        "access": "Members",
        "body": "{\"type\":\"doc\",\"content\":[]}",
        "bodySchemaVersion": 1,
        "creationId": "00000000-0000-0000-0000-000000000001",
        "variantId": null,
        "packageId": null,
        "communityId": "00000000-0000-0000-0000-00000000000c",
        "isPromoted": true,
        "publishedAt": null,
        "modifiedAt": "2026-10-01T12:00:00+00:00",
        "publisherId": "00000000-0000-0000-0000-0000000000f0",
        "rowVersion": row_version,
        "someFutureField": 1
    })
}

#[tokio::test]
async fn save_keeps_the_loaded_fields_and_sends_the_row_version() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/creators/v1/posts/{POST_ID}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(post_json(41)))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path(format!("/creators/v1/posts/{POST_ID}")))
        .and(header("if-match", "41"))
        .and(body_json(json!({
            "title": "New title",
            "excerpt": null,
            "access": "Members",
            "body": "{\"content\":[],\"type\":\"doc\"}",
            "coverMediaAssetId": null,
            "creationId": "00000000-0000-0000-0000-000000000001",
            "variantId": null,
            "packageId": null,
            "communityId": "00000000-0000-0000-0000-00000000000c",
            "isPromoted": true,
            "requiredTierIds": [],
            "tags": [],
            "commentsEnabled": true,
            "scheduledPublishAt": null,
            "sendMail": true,
            "collectionId": null
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(post_json(42)))
        .expect(1)
        .mount(&server)
        .await;
    let api = client(&server);
    let id = Uuid::parse_str(POST_ID).unwrap();
    let loaded = post::get(&api, id).await.unwrap();
    assert_eq!(loaded.access, PostAccess::Members);
    let mut request = SavePostRequest::keeping(&loaded);
    request.title = "New title".to_owned();
    let saved = post::save(&api, id, &request, loaded.row_version).await.unwrap();
    assert_eq!(saved.row_version, 42);
}

#[tokio::test]
async fn list_filters_by_community() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/creators/v1/posts"))
        .and(query_param("communityId", "00000000-0000-0000-0000-00000000000c"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "id": POST_ID, "slug": "hello", "title": "Hello", "status": "Published",
            "access": "Public", "publishedAt": "2026-10-01T12:00:00Z", "modifiedAt": null
        }])))
        .expect(1)
        .mount(&server)
        .await;
    let items = post::list(&client(&server), Some(Uuid::from_u128(0xc))).await.unwrap();
    assert_eq!(items.len(), 1);
}

#[tokio::test]
async fn community_update_patches_only_the_given_fields() {
    let server = MockServer::start().await;
    let id = Uuid::from_u128(0xc);
    Mock::given(method("PATCH"))
        .and(path(format!("/creators/v1/communities/{id}")))
        .and(header("if-match", "7"))
        .and(header("content-type", "application/json-patch+json"))
        .and(body_json(json!([
            { "op": "replace", "path": "/title", "value": "Mods" },
            { "op": "replace", "path": "/about", "value": "{\"type\":\"doc\",\"content\":[]}" }
        ])))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": id, "slug": "mods", "title": "Mods", "description": null,
            "about": "{\"type\":\"doc\",\"content\":[]}", "thumbnailMediaAssetId": null, "coverMediaAssetId": null,
            "galleries": [], "sortOrder": 0, "creationIds": [], "createdAt": "2026-10-01T12:00:00Z",
            "modifiedAt": null, "publisherSlug": "me",
            "publisherId": "00000000-0000-0000-0000-0000000000f0", "rowVersion": 8
        })))
        .expect(1)
        .mount(&server)
        .await;
    let changes = CommunityChanges {
        title: Some("Mods".to_owned()),
        about: Some("{\"type\":\"doc\",\"content\":[]}".to_owned()),
        ..CommunityChanges::default()
    };
    let updated = community::update(&client(&server), id, &changes, 7).await.unwrap();
    assert_eq!(updated.row_version, 8);
}

fn community_json(row_version: u32) -> serde_json::Value {
    json!({
        "id": Uuid::from_u128(0xc), "slug": "mods", "title": "Mods", "description": null,
        "about": "", "thumbnailMediaAssetId": null, "coverMediaAssetId": "00000000-0000-0000-0000-0000000000c0",
        "galleries": [{
            "id": "00000000-0000-0000-0000-0000000000a1", "title": "Shots", "isMain": true,
            "imageMediaAssetIds": ["00000000-0000-0000-0000-0000000000b1"], "sortOrder": 0
        }],
        "sortOrder": 0, "creationIds": [], "createdAt": "2026-10-01T12:00:00Z",
        "modifiedAt": null, "publisherSlug": "me",
        "publisherId": "00000000-0000-0000-0000-0000000000f0", "rowVersion": row_version
    })
}

#[tokio::test]
async fn community_media_patch_sends_ids_nulls_and_the_whole_gallery_list() {
    let server = MockServer::start().await;
    let id = Uuid::from_u128(0xc);
    Mock::given(method("PATCH"))
        .and(path(format!("/creators/v1/communities/{id}")))
        .and(header("if-match", "3"))
        .and(body_json(json!([
            { "op": "replace", "path": "/thumbnailMediaAssetId", "value": null },
            { "op": "replace", "path": "/coverMediaAssetId", "value": "00000000-0000-0000-0000-0000000000c0" },
            { "op": "replace", "path": "/galleries", "value": [
                { "id": "00000000-0000-0000-0000-0000000000a1", "title": "Shots", "isMain": true,
                  "imageMediaAssetIds": ["00000000-0000-0000-0000-0000000000b1"], "sortOrder": 0 },
                { "id": "00000000-0000-0000-0000-000000000000", "title": "New", "isMain": false,
                  "imageMediaAssetIds": [], "sortOrder": 1 }
            ] }
        ])))
        .respond_with(ResponseTemplate::new(200).set_body_json(community_json(4)))
        .expect(1)
        .mount(&server)
        .await;
    let loaded: community::Community = serde_json::from_value(community_json(3)).unwrap();
    let mut galleries = loaded.galleries.clone();
    galleries.push(community::CommunityGallery {
        id: Uuid::nil(),
        title: "New".to_owned(),
        is_main: false,
        image_media_asset_ids: Vec::new(),
        sort_order: 1,
    });
    let changes = CommunityChanges {
        thumbnail: Some(ImageChange::Remove),
        cover: Some(ImageChange::Set(Uuid::from_u128(0xc0))),
        galleries: Some(galleries),
        ..CommunityChanges::default()
    };
    let updated = community::update(&client(&server), id, &changes, 3).await.unwrap();
    assert_eq!(updated.galleries[0].image_media_asset_ids, [Uuid::from_u128(0xb1)]);
}

#[tokio::test]
async fn a_concurrent_community_edit_is_a_conflict() {
    let server = MockServer::start().await;
    let id = Uuid::from_u128(0xc);
    Mock::given(method("PATCH"))
        .and(path(format!("/creators/v1/communities/{id}")))
        .respond_with(ResponseTemplate::new(409).set_body_json(json!({
            "title": "This community was changed elsewhere", "status": 409,
            "conflictReason": "stale-edit"
        })))
        .mount(&server)
        .await;
    let changes =
        CommunityChanges { cover: Some(ImageChange::Remove), ..CommunityChanges::default() };
    let error = community::update(&client(&server), id, &changes, 3).await.unwrap_err();
    assert_eq!(error.exit_code(), 6);
    assert_eq!(error.status(), Some(409));
}

#[tokio::test]
async fn publisher_update_sends_the_media_ids_of_avatar_and_cover() {
    let server = MockServer::start().await;
    let profile = json!({
        "id": Uuid::from_u128(1), "displayName": "Me", "slug": "me", "bio": null,
        "avatarMediaAssetId": "00000000-0000-0000-0000-0000000000a0", "coverMediaAssetId": null,
        "ownerUserId": "u", "createdAt": "2026-10-01T12:00:00Z", "members": [], "about": ""
    });
    Mock::given(method("PUT"))
        .and(path("/creators/v1/publishers/me"))
        .and(body_json(json!({
            "bio": null, "avatarMediaAssetId": null,
            "coverMediaAssetId": "00000000-0000-0000-0000-0000000000c0", "about": ""
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(profile.clone()))
        .expect(1)
        .mount(&server)
        .await;
    let loaded: publisher::Publisher = serde_json::from_value(profile).unwrap();
    let mut request = publisher::UpdatePublisherRequest::keeping(&loaded);
    request.avatar_media_asset_id = None;
    request.cover_media_asset_id = Some(Uuid::from_u128(0xc0));
    publisher::update(&client(&server), &request).await.unwrap();
}

/// The backend stores the body in its own key order. A planned save of the same document must
/// equal the save that keeps the post, or every rerun of `cdl post apply` saves and publishes.
#[test]
fn a_stored_body_in_another_key_order_is_the_same_save() {
    let mut stored = post_json(1);
    stored["body"] = json!(
        "{\"type\": \"doc\", \"content\": [{\"type\": \"heading\", \"attrs\": {\"level\": 1}}]}"
    );
    let post: post::Post = serde_json::from_value(stored).unwrap();
    let mut planned = SavePostRequest::keeping(&post);
    planned.body = super::rich_text::to_wire(&json!({
        "content": [{ "attrs": { "level": 1 }, "type": "heading" }],
        "type": "doc",
    }));
    assert_eq!(planned, SavePostRequest::keeping(&post));
}

/// The server renamed the media members on 2026-11-21 and refuses the former `*BlobId` names
/// with HTTP 400. These are the names that it reads now.
#[test]
fn media_writes_use_the_media_asset_id_names_that_the_server_reads() {
    let keys = |value: serde_json::Value| -> Vec<String> {
        let mut keys: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        keys
    };
    let post: post::Post = serde_json::from_value(post_json(1)).unwrap();
    let save = serde_json::to_value(SavePostRequest::keeping(&post)).unwrap();
    assert_eq!(
        keys(save),
        [
            "access",
            "body",
            "collectionId",
            "commentsEnabled",
            "communityId",
            "coverMediaAssetId",
            "creationId",
            "excerpt",
            "isPromoted",
            "packageId",
            "requiredTierIds",
            "scheduledPublishAt",
            "sendMail",
            "tags",
            "title",
            "variantId",
        ]
    );

    let profile: publisher::Publisher = serde_json::from_value(json!({
        "id": Uuid::from_u128(1), "displayName": "Me", "slug": "me",
        "createdAt": "2026-10-01T12:00:00Z"
    }))
    .unwrap();
    let update =
        serde_json::to_value(publisher::UpdatePublisherRequest::keeping(&profile)).unwrap();
    assert_eq!(keys(update), ["about", "avatarMediaAssetId", "bio", "coverMediaAssetId"]);

    let loaded: community::Community = serde_json::from_value(community_json(3)).unwrap();
    let changes = CommunityChanges {
        thumbnail: Some(ImageChange::Remove),
        cover: Some(ImageChange::Remove),
        galleries: Some(loaded.galleries),
        ..CommunityChanges::default()
    };
    let patch = serde_json::to_value(changes.to_patch()).unwrap();
    let paths: Vec<&str> =
        patch.as_array().unwrap().iter().map(|op| op["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["/thumbnailMediaAssetId", "/coverMediaAssetId", "/galleries"]);
    let gallery = patch[2]["value"][0].clone();
    assert_eq!(keys(gallery), ["id", "imageMediaAssetIds", "isMain", "sortOrder", "title"]);
}

#[tokio::test]
async fn missing_publisher_is_a_not_found_failure() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/creators/v1/publishers/me"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let error = publisher::mine(&client(&server)).await.unwrap_err();
    assert_eq!(error.status(), Some(404));
    assert_eq!(error.exit_code(), 5);
}

const TOKEN_ID: &str = "00000000-0000-0000-0000-0000000000a7";
const FAKE_SECRET: &str = "cdl_pat_FAKEfakeFAKEfakeFAKEfakeFAKEfakeFAKEfak";

fn token_json() -> serde_json::Value {
    json!({
        "id": TOKEN_ID,
        "name": "GitLab release job",
        "prefix": "cdl_pat_FAKE",
        "scopes": ["creations:read", "packages:publish"],
        "createdAt": "2026-10-25T10:00:00+00:00",
        "expiresAt": "2027-01-23T10:00:00+00:00",
        "lastUsedAt": null
    })
}

#[tokio::test]
async fn access_token_list_reads_the_backend_records() {
    let server = MockServer::start().await;
    let mut used = token_json();
    used["lastUsedAt"] = json!("2026-10-26T08:30:00+00:00");
    used["scopes"] = json!(["creations:read", "some:future-scope"]);
    Mock::given(method("GET"))
        .and(path("/creators/v1/access-tokens"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([token_json(), used])))
        .expect(1)
        .mount(&server)
        .await;
    let tokens = access_tokens::list(&client(&server)).await.unwrap();
    assert_eq!(tokens.len(), 2);
    assert_eq!(tokens[0].id, Uuid::parse_str(TOKEN_ID).unwrap());
    assert_eq!(tokens[0].prefix, "cdl_pat_FAKE");
    assert_eq!(tokens[0].scopes, ["creations:read", "packages:publish"]);
    assert_eq!(tokens[0].last_used_at, None);
    assert_eq!(tokens[1].last_used_at.unwrap().unix_timestamp(), 1_793_003_400);
    assert_eq!(tokens[1].scopes[1], "some:future-scope");
    assert!(!tokens[0].is_expired(tokens[0].created_at));
    assert!(tokens[0].is_expired(tokens[0].expires_at));
}

#[tokio::test]
async fn access_token_create_sends_the_contract_body_and_reads_the_secret() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/creators/v1/access-tokens"))
        .and(body_json(json!({
            "name": "GitLab release job",
            "scopes": ["creations:read", "packages:publish"],
            "expiresAt": "2027-01-23T10:00:00Z"
        })))
        .respond_with(
            ResponseTemplate::new(201)
                .set_body_json(json!({ "token": token_json(), "secret": FAKE_SECRET })),
        )
        .expect(1)
        .mount(&server)
        .await;
    let request = NewAccessToken {
        name: "GitLab release job".to_owned(),
        scopes: vec!["creations:read".to_owned(), "packages:publish".to_owned()],
        expires_at: time::OffsetDateTime::from_unix_timestamp(1_800_698_400).unwrap(),
    };
    let created = access_tokens::create(&client(&server), &request).await.unwrap();
    assert_eq!(created.secret.expose(), FAKE_SECRET);
    assert_eq!(created.token.name, "GitLab release job");
    assert!(!format!("{created:?}").contains(FAKE_SECRET));
}

#[tokio::test]
async fn access_token_create_runs_once_and_maps_the_token_limit_to_a_conflict() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/creators/v1/access-tokens"))
        .respond_with(ResponseTemplate::new(409).set_body_json(json!({
            "title": "Conflict", "status": 409, "detail": "You already have 50 active tokens."
        })))
        .expect(1)
        .mount(&server)
        .await;
    let request = NewAccessToken {
        name: "job".to_owned(),
        scopes: vec!["creations:read".to_owned()],
        expires_at: time::OffsetDateTime::from_unix_timestamp(1_800_698_400).unwrap(),
    };
    let error = access_tokens::create(&client(&server), &request).await.unwrap_err();
    assert_eq!(error.exit_code(), 6);
    assert!(error.to_string().contains("50 active tokens"));
}

#[tokio::test]
async fn access_token_revoke_deletes_by_id_and_maps_a_foreign_token_to_not_found() {
    let server = MockServer::start().await;
    let id = Uuid::parse_str(TOKEN_ID).unwrap();
    let other = Uuid::from_u128(0xb);
    Mock::given(method("DELETE"))
        .and(path(format!("/creators/v1/access-tokens/{id}")))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(format!("/creators/v1/access-tokens/{other}")))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let api = client(&server);
    access_tokens::revoke(&api, id).await.unwrap();
    assert_eq!(access_tokens::revoke(&api, other).await.unwrap_err().exit_code(), 5);
}
