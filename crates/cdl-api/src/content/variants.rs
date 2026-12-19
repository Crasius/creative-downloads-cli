//! Variants: the parallel lines of a creation (the Studio also calls them branches).
//!
//! Every creation has one default variant, which cannot be deleted. A variant serves one package;
//! [`activate_package`] points it at another one, which is also how a rollback works and how an
//! uploaded version that waits for Publish goes live. Each variant has its own access level
//! ([`set_access`]); it can carry a password and, at the `Members` level, required tiers.
//! [`activate_package`], [`set_access`] and [`delete`] can open or close the public link of the
//! creation. The server answers each of them with a [`CreationVisibility`].
//!
//! The update endpoint replaces the display name and the description as a whole: a missing name is
//! refused and a missing description is cleared. [`VariantUpdate::keeping`] therefore starts from the
//! current values, so a command changes only what the user named.

use cdl_core::{ApiClient, Result, Secret, Service};
use serde::{Deserialize, Serialize, Serializer};
use time::OffsetDateTime;
use uuid::Uuid;

use super::access::{DownloadAccess, VariantAccessTier, VariantAccessTierRequest};
use super::packages::{DepotSize, PackageVersion};

const CREATIONS: &str = "creations";
const VARIANTS: &str = "variants";

/// A variant as its owner sees it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Variant {
    pub id: Uuid,
    pub creation_id: Uuid,
    pub display_name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub is_password_protected: bool,
    pub download_access: DownloadAccess,
    #[serde(default)]
    pub required_access_tiers: Vec<VariantAccessTier>,
    /// When the served package went live in this variant. `None` when the backend has no record.
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub activated_at: Option<OffsetDateTime>,
    #[serde(default)]
    pub snapshot_status: Option<SnapshotStatus>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub modified_at: Option<OffsetDateTime>,
}

/// The state of the download archive (snapshot) that the variant prepares for its package.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotStatus {
    pub status: String,
    #[serde(default)]
    pub preparing_package_id: Option<Uuid>,
    #[serde(default)]
    pub error_message: Option<String>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub last_updated: Option<OffsetDateTime>,
}

/// A variant with its access level, active package, builds and download count.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VariantDetail {
    pub variant_id: Uuid,
    pub variant_name: String,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub is_password_protected: bool,
    pub download_access: DownloadAccess,
    #[serde(default)]
    pub package: Option<PackageVersion>,
    #[serde(default)]
    pub download_count: u64,
    #[serde(default)]
    pub depots: Vec<DepotSize>,
    #[serde(default)]
    pub snapshot_status: Option<SnapshotStatus>,
}

/// A variant as a visitor of the download page sees it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::struct_excessive_bools, reason = "mirrors the backend record")]
pub struct PublicVariant {
    pub id: Uuid,
    pub display_name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub is_password_protected: bool,
    #[serde(default)]
    pub is_gated: bool,
    /// The variant opens without a sign-in (the `public` level).
    #[serde(default)]
    pub allows_anonymous_download: bool,
    #[serde(default)]
    pub required_tier_labels: Vec<String>,
    /// The largest build of the active package, because a visitor downloads one build.
    #[serde(default)]
    pub size_in_bytes: u64,
    #[serde(default)]
    pub is_snapshot_ready: bool,
    #[serde(default)]
    pub preparation_state: String,
    #[serde(default)]
    pub current_version: Option<u32>,
    #[serde(default)]
    pub builds: Vec<PublicBuild>,
}

/// One build of the active package on the download page.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicBuild {
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub architecture: Option<String>,
    #[serde(default)]
    pub size_in_bytes: u64,
    #[serde(default)]
    pub download_kind: String,
    #[serde(default)]
    pub file_name: String,
    #[serde(default)]
    pub state: String,
    /// The older version that the build still serves while the active one prepares.
    #[serde(default)]
    pub served_version: Option<u32>,
    #[serde(default)]
    pub display_name: Option<String>,
}

/// A new variant.
#[derive(Debug)]
pub struct NewVariant {
    pub display_name: String,
    pub description: Option<String>,
    pub password: Option<Secret>,
}

/// What happens to the password of a variant on an update.
#[derive(Debug, Default)]
pub enum PasswordChange {
    #[default]
    Keep,
    Set(Secret),
    Remove,
}

/// The complete set of editable variant fields; see the module doc.
#[derive(Debug)]
pub struct VariantUpdate {
    pub display_name: String,
    pub description: Option<String>,
    pub password: PasswordChange,
}

impl VariantUpdate {
    /// An update that keeps every current value.
    pub fn keeping(current: &Variant) -> Self {
        Self {
            display_name: current.display_name.clone(),
            description: current.description.clone(),
            password: PasswordChange::Keep,
        }
    }

    fn body(&self) -> VariantBody<'_> {
        let (password, remove_password) = match &self.password {
            PasswordChange::Keep => (None, false),
            PasswordChange::Set(secret) => (Some(SentSecret(secret)), false),
            PasswordChange::Remove => (None, true),
        };
        VariantBody {
            display_name: &self.display_name,
            description: self.description.as_deref(),
            password,
            remove_password: Some(remove_password),
        }
    }
}

/// The request body of create and update. It holds the password only as a [`Secret`], and it has
/// no `Debug`, so no log line can print it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct VariantBody<'a> {
    display_name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    password: Option<SentSecret<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    remove_password: Option<bool>,
}

/// The one place that writes a variant password into a request body.
struct SentSecret<'a>(&'a Secret);

impl Serialize for SentSecret<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0.expose())
    }
}

/// The answer of a variant write that can open or close the public link (see the module doc).
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreationVisibility {
    /// See [`super::creations::Creation::is_viewable_by_visitors`].
    pub is_viewable_by_visitors: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivatedVariant {
    pub variant_id: Uuid,
    pub visibility: CreationVisibility,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct VariantAccessBody {
    download_access: DownloadAccess,
}

#[derive(Deserialize)]
struct StoredAccessTiers {
    tiers: Vec<VariantAccessTier>,
}

pub async fn list(api: &ApiClient, creation: Uuid) -> Result<Vec<Variant>> {
    let id = creation.to_string();
    api.get(Service::Content, &[CREATIONS, &id, VARIANTS]).send_json().await
}

pub async fn get(api: &ApiClient, variant: Uuid) -> Result<Variant> {
    api.get(Service::Content, &[VARIANTS, &variant.to_string()]).send_json().await
}

pub async fn details(api: &ApiClient, variant: Uuid) -> Result<VariantDetail> {
    let id = variant.to_string();
    api.get(Service::Content, &[VARIANTS, &id, "details"]).send_json().await
}

pub async fn details_of_creation(api: &ApiClient, creation: Uuid) -> Result<Vec<VariantDetail>> {
    let id = creation.to_string();
    api.get(Service::Content, &[CREATIONS, &id, VARIANTS, "details"]).send_json().await
}

/// What visitors of the download page see; the endpoint also answers without a sign-in.
pub async fn public(api: &ApiClient, creation: Uuid) -> Result<Vec<PublicVariant>> {
    let id = creation.to_string();
    api.get(Service::Content, &[CREATIONS, &id, VARIANTS, "public"]).send_json().await
}

pub async fn create(api: &ApiClient, creation: Uuid, variant: &NewVariant) -> Result<Variant> {
    let id = creation.to_string();
    let body = VariantBody {
        display_name: &variant.display_name,
        description: variant.description.as_deref(),
        password: variant.password.as_ref().map(SentSecret),
        remove_password: None,
    };
    api.post(Service::Content, &[CREATIONS, &id, VARIANTS]).json(&body)?.send_json().await
}

pub async fn update(api: &ApiClient, variant: Uuid, update: &VariantUpdate) -> Result<Variant> {
    api.put(Service::Content, &[VARIANTS, &variant.to_string()])
        .json(&update.body())?
        .send_json()
        .await
}

/// Deletes a variant. The backend refuses the default variant (400) and a held one (409).
pub async fn delete(api: &ApiClient, variant: Uuid) -> Result<CreationVisibility> {
    api.delete(Service::Content, &[VARIANTS, &variant.to_string()]).send_json().await
}

/// Sets who can download the variant. The backend refuses `Members` while the variant has no tier
/// of a membership source of its creation (see [`super::access::is_members_refusal`]).
pub async fn set_access(
    api: &ApiClient,
    variant: Uuid,
    access: DownloadAccess,
) -> Result<CreationVisibility> {
    let id = variant.to_string();
    api.put(Service::Content, &[VARIANTS, &id, "access"])
        .json(&VariantAccessBody { download_access: access })?
        .send_json()
        .await
}

/// Replaces the required tiers; an empty list removes them all. The backend refuses an empty list
/// while the variant is at the `Members` level. Returns the tiers that the variant stores after the
/// write, in the stored sequence.
pub async fn set_access_tiers(
    api: &ApiClient,
    variant: Uuid,
    tiers: &[VariantAccessTierRequest],
) -> Result<Vec<VariantAccessTier>> {
    let id = variant.to_string();
    let stored: StoredAccessTiers = api
        .put(Service::Content, &[VARIANTS, &id, "access-tiers"])
        .json(tiers)?
        .send_json()
        .await?;
    Ok(stored.tiers)
}

/// Makes `package` the one the variant serves and starts preparing its download archive.
pub async fn activate_package(
    api: &ApiClient,
    variant: Uuid,
    package: Uuid,
) -> Result<ActivatedVariant> {
    let id = variant.to_string();
    api.put(Service::Content, &[VARIANTS, &id, "package"]).json(&package)?.send_json().await
}

#[cfg(test)]
#[path = "variants_tests.rs"]
mod tests;
