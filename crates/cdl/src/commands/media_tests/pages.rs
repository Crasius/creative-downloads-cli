//! `cdl media upload`, community covers and galleries, and the publisher avatar.

use serde_json::json;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use cdl_core::CliError;

use super::{
    COMMUNITY, GIF, PNG, PUBLISHER, asset, calls, community_json, gateway, mount_community_read,
    request_body, run, upload_publishers, write,
};

async fn mount_community(server: &MockServer, patch_status: u16) {
    mount_community_read(server).await;
    Mock::given(method("PATCH"))
        .and(path(format!("/creators/v1/communities/{COMMUNITY}")))
        .and(header("if-match", "5"))
        .and(header("content-type", "application/json-patch+json"))
        .respond_with(ResponseTemplate::new(patch_status).set_body_json(community_json(6)))
        .mount(server)
        .await;
}

#[tokio::test]
async fn community_update_uploads_the_cover_and_patches_the_media_fields() {
    let server = gateway().await;
    mount_community(&server, 200).await;
    let root = tempfile::tempdir().unwrap();
    let cover = write(root.path(), "cover.png", PNG);
    run(&server, &["community", "update", COMMUNITY, "--cover-file", &cover, "--no-thumbnail"])
        .await
        .unwrap();
    let patch_call = format!("PATCH /creators/v1/communities/{COMMUNITY}");
    assert_eq!(
        calls(&server).await,
        [
            format!("GET /creators/v1/communities/{COMMUNITY}"),
            "POST /content/v1/media".to_owned(),
            patch_call.clone()
        ]
    );
    assert_eq!(
        request_body(&server, &patch_call).await,
        json!([
            { "op": "replace", "path": "/thumbnailMediaAssetId", "value": null },
            { "op": "replace", "path": "/coverMediaAssetId", "value": asset(1) },
        ])
    );
    assert_eq!(upload_publishers(&server).await, [Some(PUBLISHER.to_owned())]);
}

#[tokio::test]
async fn gallery_add_takes_files_and_asset_ids_and_patches_the_whole_list() {
    let server = gateway().await;
    mount_community(&server, 200).await;
    let root = tempfile::tempdir().unwrap();
    let file = write(root.path(), "new.gif", GIF);
    let existing = format!("/media/{}", asset(80));
    run(
        &server,
        &[
            "community",
            "gallery",
            "add",
            COMMUNITY,
            "screenshots",
            &file,
            &existing,
            "--position",
            "1",
        ],
    )
    .await
    .unwrap();
    let patch = request_body(&server, &format!("PATCH /creators/v1/communities/{COMMUNITY}")).await;
    assert_eq!(
        patch,
        json!([{ "op": "replace", "path": "/galleries", "value": [{
            "id": asset(70), "title": "Screenshots", "isMain": true, "sortOrder": 0,
            "imageMediaAssetIds": [asset(71), asset(1), asset(80), asset(72)]
        }] }])
    );
    assert_eq!(upload_publishers(&server).await, [Some(PUBLISHER.to_owned())]);
}

#[tokio::test]
async fn a_concurrent_gallery_change_fails_with_exit_code_6_and_a_hint() {
    let server = gateway().await;
    mount_community(&server, 412).await;
    let error = run(&server, &["community", "gallery", "create", COMMUNITY, "Concept art"])
        .await
        .unwrap_err();
    assert_eq!(error.exit_code(), 6);
    assert!(matches!(error, CliError::Api(_)));
    assert!(error.to_string().contains("Run the command again"), "{error}");
    let unknown = run(&server, &["community", "gallery", "add", COMMUNITY, "Videos", &asset(1)])
        .await
        .unwrap_err();
    assert!(unknown.to_string().contains("no gallery Videos"), "{unknown}");
}

#[tokio::test]
async fn publisher_update_uploads_the_avatar_and_keeps_the_other_fields() {
    let server = gateway().await;
    let profile = json!({
        "id": asset(50), "displayName": "Me", "slug": "me", "bio": "Hi",
        "avatarMediaAssetId": null, "coverMediaAssetId": asset(60), "ownerUserId": "u",
        "createdAt": "2026-10-01T12:00:00Z", "members": [], "about": "{\"type\":\"doc\",\"content\":[]}"
    });
    Mock::given(method("GET"))
        .and(path("/creators/v1/publishers/me"))
        .respond_with(ResponseTemplate::new(200).set_body_json(profile.clone()))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/creators/v1/publishers/me"))
        .respond_with(ResponseTemplate::new(200).set_body_json(profile))
        .mount(&server)
        .await;
    let root = tempfile::tempdir().unwrap();
    let avatar = write(root.path(), "me.gif", GIF);
    run(&server, &["publisher", "update", "--avatar-file", &avatar]).await.unwrap();
    assert_eq!(
        request_body(&server, "PUT /creators/v1/publishers/me").await,
        json!({
            "bio": "Hi", "avatarMediaAssetId": asset(1), "coverMediaAssetId": asset(60),
            "about": "{\"type\":\"doc\",\"content\":[]}"
        })
    );
    assert_eq!(upload_publishers(&server).await, [Some(asset(50))]);
}
