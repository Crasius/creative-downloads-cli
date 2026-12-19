//! Packages: the published releases of a creation.
//!
//! Every publish makes a new package with the next version number. A variant serves one package at
//! a time (see [`super::variants::activate_package`]); older packages stay until they are deleted,
//! so a variant can return to one. The backend refuses to delete a package that a variant serves,
//! that has downloads, or that a moderation case holds (HTTP 409 each).

use cdl_core::{ApiClient, DepotRole, Result, Service};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

const CREATIONS: &str = "creations";
const PACKAGES: &str = "packages";

/// A package and its version, as a variant or a progress entry names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageVersion {
    pub id: Uuid,
    pub version: u32,
}

/// A build (depot) of a package with its download size.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DepotSize {
    pub id: Uuid,
    pub display_name: String,
    #[serde(default)]
    pub size: u64,
}

/// One package with its builds.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Package {
    pub id: Uuid,
    pub creation_id: Uuid,
    pub version: u32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(default)]
    pub download_count: u64,
    /// The stored size: a file that two builds hold counts once.
    #[serde(default)]
    pub total_size: u64,
    /// The part of `total_size` that two or more builds hold.
    #[serde(default)]
    pub shared_size: u64,
    #[serde(default)]
    pub depots: Vec<PackageDepot>,
    /// The names of the variants that serve this package.
    #[serde(default)]
    pub used_in_variants: Vec<String>,
    #[serde(default)]
    pub used_in_variant_ids: Vec<Uuid>,
    /// The release notes as a rich-text (`ProseMirror`) JSON document.
    #[serde(default)]
    pub notes_document: Option<String>,
}

/// One depot of a package: a download, or a shared layer that the server merges into downloads.
/// Platform and architecture stay strings: the backend adds members.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageDepot {
    pub id: Uuid,
    pub display_name: String,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub architecture: Option<String>,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub shared_size: u64,
    /// A server without shared layers sends no role; every depot is then a download.
    #[serde(default)]
    pub role: DepotRole,
    /// For a layer, the downloads it goes into; for a download, the layers that go into it.
    #[serde(default)]
    pub attached_depot_ids: Vec<Uuid>,
}

/// One stored file of a package. A zero-byte file names no blob and has no hash.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageItem {
    pub path: String,
    #[serde(default)]
    pub content_type: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub blob_metadata_id: Option<Uuid>,
    /// The other builds that hold the same blob.
    #[serde(default)]
    pub shared_with: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageNotes {
    #[serde(default)]
    pub notes_document: Option<String>,
}

pub async fn list(api: &ApiClient, creation: Uuid) -> Result<Vec<Package>> {
    let id = creation.to_string();
    api.get(Service::Content, &[CREATIONS, &id, PACKAGES]).send_json().await
}

pub async fn get(api: &ApiClient, package: Uuid) -> Result<Package> {
    api.get(Service::Content, &[PACKAGES, &package.to_string()]).send_json().await
}

pub async fn items(api: &ApiClient, package: Uuid) -> Result<Vec<PackageItem>> {
    let id = package.to_string();
    api.get(Service::Content, &[PACKAGES, &id, "items"]).send_json().await
}

/// Replaces the release notes; `None` removes them. The backend validates the document.
pub async fn set_notes(
    api: &ApiClient,
    package: Uuid,
    notes_document: Option<String>,
) -> Result<PackageNotes> {
    let id = package.to_string();
    api.put(Service::Content, &[PACKAGES, &id, "notes"])
        .json(&PackageNotes { notes_document })?
        .send_json()
        .await
}

pub async fn delete(api: &ApiClient, package: Uuid) -> Result<()> {
    api.delete(Service::Content, &[PACKAGES, &package.to_string()]).send_empty().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::test_client::client;
    use wiremock::matchers::{body_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn reads_a_package_list_with_seven_digit_fraction_timestamps() {
        let server = MockServer::start().await;
        let creation = Uuid::from_u128(1);
        Mock::given(method("GET"))
            .and(path(format!("/content/v1/creations/{creation}/packages")))
            .respond_with(ResponseTemplate::new(200).set_body_string(format!(
                r#"[{{"id":"{package}","creationId":"{creation}","version":3,
                    "createdAt":"2026-10-01T12:30:00.1234567+00:00","downloadCount":5,
                    "totalSize":100,"sharedSize":0,
                    "depots":[{{"id":"{package}","displayName":"Windows","platform":"Windows",
                    "architecture":null,"size":100,"sharedSize":0}}],
                    "usedInVariants":["Main"],"notesDocument":null,"usedInVariantIds":[]}}]"#,
                package = Uuid::from_u128(2)
            )))
            .mount(&server)
            .await;
        let packages = list(&client(&server.uri()), creation).await.unwrap();
        assert_eq!(packages.len(), 1);
        assert_eq!(packages[0].version, 3);
        assert_eq!(packages[0].depots[0].platform.as_deref(), Some("Windows"));
        assert_eq!(packages[0].depots[0].role, DepotRole::Download);
        assert_eq!(packages[0].created_at.hour(), 12);
    }

    #[test]
    fn reads_a_shared_layer_and_the_downloads_it_goes_into() {
        let download = Uuid::from_u128(3);
        let depot: PackageDepot = serde_json::from_value(serde_json::json!({
            "id": Uuid::from_u128(4), "displayName": "Assets", "platform": null,
            "architecture": null, "size": 10, "sharedSize": 0,
            "role": "sharedLayer", "attachedDepotIds": [download]
        }))
        .unwrap();
        assert_eq!(depot.role, DepotRole::SharedLayer);
        assert_eq!(depot.attached_depot_ids, [download]);
        let json = serde_json::to_value(&depot).unwrap();
        assert_eq!(json["role"], "SharedLayer");
        assert_eq!(json["attachedDepotIds"], serde_json::json!([download]));
    }

    #[tokio::test]
    async fn sends_notes_as_one_document_field() {
        let server = MockServer::start().await;
        let package = Uuid::from_u128(2);
        Mock::given(method("PUT"))
            .and(path(format!("/content/v1/packages/{package}/notes")))
            .and(body_json(serde_json::json!({ "notesDocument": "{\"type\":\"doc\"}" })))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_string(r#"{"notesDocument":"{\"type\":\"doc\"}"}"#),
            )
            .mount(&server)
            .await;
        let notes =
            set_notes(&client(&server.uri()), package, Some(r#"{"type":"doc"}"#.to_owned()))
                .await
                .unwrap();
        assert_eq!(notes.notes_document.as_deref(), Some(r#"{"type":"doc"}"#));
    }
}
