use super::*;
use crate::content::test_client::client;
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn variant_json(id: Uuid) -> String {
    format!(
        r#"{{"id":"{id}","creationId":"{id}","displayName":"Beta","description":"Early builds",
            "isDefault":false,"isPasswordProtected":true,"downloadAccess":"signedIn",
            "activatedAt":"2026-10-02T08:00:00+00:00","requiredAccessTiers":[],
            "snapshotStatus":null,"createdAt":"2026-10-01T12:30:00Z","modifiedAt":null,
            "createdByUserId":"u"}}"#
    )
}

#[test]
fn an_update_keeps_name_and_description_and_sends_the_password_change() {
    let current: Variant = serde_json::from_str(&variant_json(Uuid::nil())).unwrap();
    let mut update = VariantUpdate::keeping(&current);
    update.password = PasswordChange::Set(Secret::new("hunter2"));
    assert_eq!(
        serde_json::to_value(update.body()).unwrap(),
        serde_json::json!({
            "displayName": "Beta",
            "description": "Early builds",
            "password": "hunter2",
            "removePassword": false
        })
    );
    update.password = PasswordChange::Remove;
    update.description = None;
    assert_eq!(
        serde_json::to_value(update.body()).unwrap(),
        serde_json::json!({ "displayName": "Beta", "removePassword": true })
    );
}

#[tokio::test]
async fn reads_the_level_of_each_variant_from_the_details_of_a_creation() {
    let server = MockServer::start().await;
    let creation = Uuid::from_u128(1);
    let details = serde_json::json!([
        {
            "variantId": Uuid::from_u128(2), "variantName": "Standard",
            "isPasswordProtected": false, "isDefault": true, "downloadAccess": "public",
            "package": { "id": Uuid::from_u128(4), "version": 3 }, "downloadCount": 12,
            "depots": [{ "id": Uuid::from_u128(5), "displayName": "Game", "size": 2048 }],
            "snapshotStatus": {
                "status": "Ready", "preparingPackageId": null, "errorMessage": null,
                "lastUpdated": "2026-11-07T09:00:00+00:00"
            }
        },
        {
            "variantId": Uuid::from_u128(3), "variantName": "Beta",
            "isPasswordProtected": true, "isDefault": false, "downloadAccess": "signedIn",
            "package": null, "downloadCount": 0, "depots": [], "snapshotStatus": null
        }
    ]);
    Mock::given(method("GET"))
        .and(path(format!("/content/v1/creations/{creation}/variants/details")))
        .respond_with(ResponseTemplate::new(200).set_body_json(details))
        .mount(&server)
        .await;
    let details = details_of_creation(&client(&server.uri()), creation).await.unwrap();
    let levels: Vec<DownloadAccess> = details.iter().map(|row| row.download_access).collect();
    assert_eq!(levels, [DownloadAccess::Public, DownloadAccess::SignedIn]);
    assert_eq!(details[0].package.map(|package| package.version), Some(3));
}

#[tokio::test]
async fn activates_a_package_with_a_raw_guid_body() {
    let server = MockServer::start().await;
    let variant = Uuid::from_u128(1);
    let package = Uuid::from_u128(2);
    Mock::given(method("PUT"))
        .and(path(format!("/content/v1/variants/{variant}/package")))
        .and(body_json(serde_json::json!(package)))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "variantId": variant,
            "visibility": { "isViewableByVisitors": true, "imageViewGrant": null }
        })))
        .mount(&server)
        .await;
    let activated = activate_package(&client(&server.uri()), variant, package).await.unwrap();
    assert_eq!(activated.variant_id, variant);
    assert!(activated.visibility.is_viewable_by_visitors);
}

#[tokio::test]
async fn creates_a_variant_without_an_absent_password() {
    let server = MockServer::start().await;
    let creation = Uuid::from_u128(1);
    Mock::given(method("POST"))
        .and(path(format!("/content/v1/creations/{creation}/variants")))
        .and(body_json(serde_json::json!({ "displayName": "Beta" })))
        .respond_with(ResponseTemplate::new(201).set_body_string(variant_json(creation)))
        .mount(&server)
        .await;
    let new = NewVariant { display_name: "Beta".to_owned(), description: None, password: None };
    let created = create(&client(&server.uri()), creation, &new).await.unwrap();
    assert_eq!(created.display_name, "Beta");
    assert!(created.is_password_protected);
    assert_eq!(created.download_access, DownloadAccess::SignedIn);
    assert!(created.activated_at.is_some());
}

#[tokio::test]
async fn sets_the_access_level_as_a_camel_case_token_and_reads_the_visitor_answer() {
    let server = MockServer::start().await;
    let variant = Uuid::from_u128(1);
    Mock::given(method("PUT"))
        .and(path(format!("/content/v1/variants/{variant}/access")))
        .and(body_json(serde_json::json!({ "downloadAccess": "signedIn" })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "isViewableByVisitors": false, "imageViewGrant": "grant"
        })))
        .mount(&server)
        .await;
    let visibility =
        set_access(&client(&server.uri()), variant, DownloadAccess::SignedIn).await.unwrap();
    assert!(!visibility.is_viewable_by_visitors);
}

#[tokio::test]
async fn sets_tiers_without_a_label_and_reads_the_label_of_the_server() {
    let server = MockServer::start().await;
    let variant = Uuid::from_u128(1);
    Mock::given(method("PUT"))
        .and(path(format!("/content/v1/variants/{variant}/access-tiers")))
        .and(body_json(serde_json::json!([{
            "providerKey": "patreon", "externalCommunityId": "12345", "externalTierId": "678",
            "displayTitle": " ", "amountCents": 500, "currencyCode": "EUR"
        }])))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "tiers": [{
                "providerKey": "patreon", "externalCommunityId": "12345", "externalTierId": "678",
                "displayTitle": null, "amountCents": 500, "currencyCode": "EUR",
                "label": "Supporter tier"
            }]
        })))
        .mount(&server)
        .await;
    let chosen = VariantAccessTierRequest {
        provider_key: "patreon".to_owned(),
        external_community_id: "12345".to_owned(),
        external_tier_id: "678".to_owned(),
        display_title: " ".to_owned(),
        amount_cents: Some(500),
        currency_code: Some("EUR".to_owned()),
    };
    let stored = set_access_tiers(&client(&server.uri()), variant, &[chosen]).await.unwrap();
    let labels: Vec<&str> = stored.iter().map(|tier| tier.label.as_str()).collect();
    assert_eq!(labels, ["Supporter tier"]);
    assert_eq!(stored[0].display_title, None);
}

#[tokio::test]
async fn reports_the_members_refusal_of_the_backend() {
    let server = MockServer::start().await;
    let variant = Uuid::from_u128(1);
    Mock::given(method("PUT"))
        .and(path(format!("/content/v1/variants/{variant}/access")))
        .respond_with(
            ResponseTemplate::new(400).set_body_raw(
                serde_json::json!({
                    "title": "A members-only variant needs a tier",
                    "status": 400,
                    "detail": "Choose a tier of a connected membership source before the variant \
                               becomes members-only.",
                    "variantAccessFailureReason": "members-need-tier"
                })
                .to_string(),
                "application/problem+json",
            ),
        )
        .mount(&server)
        .await;
    let error =
        set_access(&client(&server.uri()), variant, DownloadAccess::Members).await.unwrap_err();
    let cdl_core::CliError::Api(failure) = error else { panic!("expected an API refusal") };
    assert!(crate::content::access::is_members_refusal(&failure));
    assert!(failure.detail.starts_with("Choose a tier"), "{}", failure.detail);
}
