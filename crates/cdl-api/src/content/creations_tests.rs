use super::*;
use crate::content::test_client::client;
use wiremock::matchers::{body_json, header, method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// A creation as the Content service sends it.
fn creation_json(id: Uuid) -> serde_json::Value {
    serde_json::json!({
        "publicDisplayName": "Forest Pack",
        "kind": "print3D",
        "coverTone": "teal",
        "shortDescription": "Trees for every season",
        "parts": [{
            "id": "00000000-0000-0000-0000-00000000000a", "kind": "links", "region": "side",
            "position": 0, "version": 1, "payload": { "items": [] }, "revision": null
        }],
        "assets": {},
        "hasPageDraft": true,
        "pagePublishedAt": "2026-11-06T21:28:05.5+00:00",
        "form": "page",
        "headerImageBlobId": null,
        "coverImageBlobId": null,
        "coverImageColor": null,
        "thumbnailImageBlobId": null,
        "membershipSources": [{
            "providerKey": "patreon", "externalCommunityId": "77",
            "communityDisplayName": "Studio", "communityUrl": null
        }],
        "id": id,
        "createdAt": "2026-10-01T12:30:00.1234567+02:00",
        "modifiedAt": null,
        "createdByUserId": "user-1",
        "modifiedByUserId": null,
        "shortId": "fP2n6r",
        "hasPackages": true,
        "lastChangedAt": "2026-11-06T21:28:05.5+00:00",
        "defaultVariantAccess": "members",
        "accessVaries": true,
        "variants": null,
        "isViewableByVisitors": true,
        "moderationStatus": "None",
        "moderationReason": null,
        "moderationTakenDownAt": null,
        "imageViewGrant": "not-kept"
    })
}

#[test]
fn builds_replace_operations_with_camel_case_paths() {
    let changes = [
        CreationChange::Name("  Forest Pack ".to_owned()),
        CreationChange::MembershipSources(vec![MembershipSource {
            provider_key: "patreon".to_owned(),
            external_community_id: "77".to_owned(),
            community_display_name: Some("Studio".to_owned()),
            community_url: None,
        }]),
    ];
    let patch = change_patch(&changes).unwrap();
    assert_eq!(
        serde_json::to_value(&patch).unwrap(),
        serde_json::json!([
            { "op": "replace", "path": "/publicDisplayName", "value": "Forest Pack" },
            { "op": "replace", "path": "/membershipSources", "value": [{
                "providerKey": "patreon", "externalCommunityId": "77",
                "communityDisplayName": "Studio", "communityUrl": null
            }] }
        ])
    );
}

#[test]
fn refuses_empty_and_long_names() {
    assert!(validate_name("   ").is_err());
    assert!(validate_name(&"x".repeat(MAX_NAME_LENGTH + 1)).is_err());
    assert_eq!(validate_name(" Forest ").unwrap(), "Forest");
}

#[test]
fn reads_the_camel_case_tokens_of_kind_tone_and_form_and_keeps_unknown_ones() {
    let kinds: Vec<CreationKind> = serde_json::from_value(serde_json::json!([
        "game",
        "print3D",
        "model3D",
        "album",
        "brushSet",
        "wallpapers",
        "samplePack",
        "printAndPlay",
        "other",
        "comic"
    ]))
    .unwrap();
    assert_eq!(
        kinds,
        [
            CreationKind::Game,
            CreationKind::Print3D,
            CreationKind::Model3D,
            CreationKind::Album,
            CreationKind::BrushSet,
            CreationKind::Wallpapers,
            CreationKind::SamplePack,
            CreationKind::PrintAndPlay,
            CreationKind::Other,
            CreationKind::Unknown
        ]
    );
    let tones: Vec<CoverTone> = serde_json::from_value(serde_json::json!([
        "blue", "teal", "moss", "amber", "clay", "plum", "slate", "indigo", "rose"
    ]))
    .unwrap();
    assert_eq!(tones.first(), Some(&CoverTone::Blue));
    assert_eq!(tones.get(7), Some(&CoverTone::Indigo));
    assert_eq!(tones.get(8), Some(&CoverTone::Unknown));
    let forms: Vec<CreationForm> =
        serde_json::from_value(serde_json::json!(["page", "fileLink", "album"])).unwrap();
    assert_eq!(forms, [CreationForm::Page, CreationForm::FileLink, CreationForm::Unknown]);
}

#[tokio::test]
async fn lists_a_page_for_the_owner_that_the_creator_service_names() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/creators/v1/publishers/me"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({ "id": Uuid::nil(), "ownerUserId": "user-1" })),
        )
        .mount(&server)
        .await;
    let summary = serde_json::json!({
        "creation": creation_json(Uuid::from_u128(1)),
        "defaultVariantId": Uuid::from_u128(2),
        "variantCount": 2,
        "defaultVariantDisplayName": "Standard",
        "downloadSize": 10, "downloadCount": 3, "allocatedStorageSize": 10,
        "trafficLast30Days": 30, "liveVersion": 4,
        "liveSince": "2026-10-02T08:00:00+00:00", "downloadsLast30Days": 2,
        "hasActiveUpload": false, "readyVersion": 5, "readyVariantId": Uuid::from_u128(2),
        "readyPlanId": Uuid::from_u128(3), "readyChangesNothing": true,
        "failedDownloadName": null, "fileExtension": null
    });
    Mock::given(method("GET"))
        .and(path("/content/v1/creations/summary"))
        .and(query_param("userId", "user-1"))
        .and(query_param("size", "100"))
        .and(query_param("status", "Live"))
        .and(query_param("form", "Page"))
        .and(query_param("token", "next"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            serde_json::json!({ "items": [summary], "nextToken": null, "hasMore": false }),
        ))
        .mount(&server)
        .await;
    let api = client(&server.uri());
    let owner = owner_user_id(&api).await.unwrap();
    let filter =
        CreationFilter { search: None, status: Some(CreationStatus::Live), form: FormFilter::Page };
    let page = list_page(&api, &owner, &filter, 500, Some("next")).await.unwrap();
    assert_eq!(page.items.len(), 1);
    assert!(page.next_token.is_none());
    let row = &page.items[0];
    assert_eq!(row.live_version, Some(4));
    assert_eq!(row.live_since.map(OffsetDateTime::day), Some(2));
    assert_eq!(row.downloads_last30_days, 2);
    assert_eq!((row.ready_version, row.ready_plan_id), (Some(5), Some(Uuid::from_u128(3))));
    assert!(row.ready_changes_nothing);
    let creation = &row.creation;
    assert_eq!(creation.kind, CreationKind::Print3D);
    assert_eq!(creation.cover_tone, CoverTone::Teal);
    assert_eq!(creation.form, CreationForm::Page);
    assert_eq!(creation.default_variant_access, DownloadAccess::Members);
    assert!(creation.access_varies);
    assert!(creation.is_viewable_by_visitors);
    assert_eq!(creation.last_changed_at.month(), time::Month::November);
    assert_eq!(creation.membership_sources[0].external_community_id, "77");
}

#[tokio::test]
async fn lists_the_shared_files_with_their_file_extension() {
    let server = MockServer::start().await;
    let mut creation = creation_json(Uuid::from_u128(1));
    creation["form"] = serde_json::json!("fileLink");
    let summary = serde_json::json!({
        "creation": creation, "defaultVariantId": Uuid::from_u128(2), "liveVersion": 1,
        "fileExtension": "zip"
    });
    Mock::given(method("GET"))
        .and(path("/content/v1/creations/summary"))
        .and(query_param("form", "FileLink"))
        .and(query_param_is_missing("status"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({ "items": [summary] })),
        )
        .mount(&server)
        .await;
    let filter = CreationFilter { search: None, status: None, form: FormFilter::FileLink };
    let page = list_page(&client(&server.uri()), "user-1", &filter, 10, None).await.unwrap();
    assert_eq!(page.items[0].creation.form, CreationForm::FileLink);
    assert_eq!(page.items[0].file_extension.as_deref(), Some("zip"));
}

#[tokio::test]
async fn explains_a_missing_creator_profile() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/creators/v1/publishers/me"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let error = owner_user_id(&client(&server.uri())).await.unwrap_err();
    assert_eq!(error.exit_code(), 2);
}

#[tokio::test]
async fn creates_a_page_of_a_kind_with_the_level_of_its_default_variant() {
    let server = MockServer::start().await;
    let id = Uuid::from_u128(1);
    let mut creation = creation_json(id);
    creation["defaultVariantAccess"] = serde_json::json!("linkOnly");
    Mock::given(method("POST"))
        .and(path("/content/v1/creations"))
        .and(body_json(serde_json::json!({
            "publicDisplayName": "Forest Pack", "kind": "print3D", "form": "page",
            "defaultVariantAccess": "linkOnly"
        })))
        .respond_with(ResponseTemplate::new(201).set_body_json(serde_json::json!({
            "creation": creation, "defaultVariantId": Uuid::from_u128(2)
        })))
        .mount(&server)
        .await;
    let page = NewCreation::Page(Some(CreationKind::Print3D));
    let created =
        create(&client(&server.uri()), "Forest Pack", page, Some(DownloadAccess::LinkOnly))
            .await
            .unwrap();
    assert_eq!(created.creation.id, id);
    assert_eq!(created.default_variant_id, Uuid::from_u128(2));
    assert_eq!(created.creation.default_variant_access, DownloadAccess::LinkOnly);
}

#[tokio::test]
async fn reads_the_summary_of_one_creation() {
    let server = MockServer::start().await;
    let id = Uuid::from_u128(1);
    Mock::given(method("GET"))
        .and(path(format!("/content/v1/creations/{id}/summary")))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "creation": creation_json(id), "defaultVariantId": Uuid::from_u128(2),
            "liveVersion": 4, "readyVersion": 5, "readyVariantId": Uuid::from_u128(2),
            "readyPlanId": Uuid::from_u128(3), "failedDownloadName": "Windows build"
        })))
        .mount(&server)
        .await;
    let summary = summary(&client(&server.uri()), id).await.unwrap();
    assert_eq!(summary.creation.id, id);
    assert_eq!((summary.live_version, summary.ready_version), (Some(4), Some(5)));
    assert_eq!(summary.failed_download_name.as_deref(), Some("Windows build"));
}

#[tokio::test]
async fn creates_a_shared_file_without_a_kind_and_without_a_level() {
    let server = MockServer::start().await;
    let mut creation = creation_json(Uuid::from_u128(1));
    creation["form"] = serde_json::json!("fileLink");
    Mock::given(method("POST"))
        .and(path("/content/v1/creations"))
        .and(body_json(serde_json::json!({ "publicDisplayName": "stems.zip", "form": "fileLink" })))
        .respond_with(ResponseTemplate::new(201).set_body_json(serde_json::json!({
            "creation": creation, "defaultVariantId": Uuid::from_u128(2)
        })))
        .mount(&server)
        .await;
    let created =
        create(&client(&server.uri()), "stems.zip", NewCreation::FileLink, None).await.unwrap();
    assert_eq!(created.creation.form, CreationForm::FileLink);
}

#[tokio::test]
async fn sends_the_patch_with_the_json_patch_content_type() {
    let server = MockServer::start().await;
    let id = Uuid::from_u128(1);
    Mock::given(method("PATCH"))
        .and(path(format!("/content/v1/creations/{id}")))
        .and(header("content-type", "application/json-patch+json"))
        .and(body_json(serde_json::json!([
            { "op": "replace", "path": "/publicDisplayName", "value": "Lantern Keep" }
        ])))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    change(&client(&server.uri()), id, &[CreationChange::Name("Lantern Keep".to_owned())])
        .await
        .unwrap();
}

#[tokio::test]
async fn deletes_with_the_ids_in_the_body() {
    let server = MockServer::start().await;
    let ids = [Uuid::from_u128(1), Uuid::from_u128(2)];
    Mock::given(method("DELETE"))
        .and(path("/content/v1/creations"))
        .and(body_json(serde_json::json!(ids)))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "deletedIds": [ids[0]],
            "held": [{ "id": ids[1], "reason": "OpenReport", "endsAt": null }]
        })))
        .mount(&server)
        .await;
    let outcome = delete(&client(&server.uri()), &ids).await.unwrap();
    assert_eq!(outcome.deleted_ids, [ids[0]]);
    assert_eq!(outcome.held[0].reason, "OpenReport");
}
