//! Creations: the top-level items a creator publishes.
//!
//! A creation has one of two forms ([`CreationForm`]): a page, with a kind, a cover tone and a
//! public page of its own, or a shared file, which serves one file behind a short link. Who can
//! download is a setting of each variant (see [`super::variants`]); a creation reports the level of
//! its default variant and whether its variants differ.
//!
//! The server answers whether visitors can open the public link
//! ([`Creation::is_viewable_by_visitors`]). The tool never computes this answer.
//!
//! The list endpoint is owner-scoped by a `userId` query parameter that must equal the subject of
//! the access token; the backend refuses the call without it. The tool does not read token claims,
//! so [`owner_user_id`] asks the Creator service once (`GET /creators/v1/publishers/me`, field
//! `ownerUserId`), which the backend fills from the same claim.
//!
//! Changes go out as RFC 6902 JSON Patch `replace` operations over the backend update record; see
//! [`change_patch`] for the paths.

mod facets;

use cdl_core::{ApiClient, CliError, Result, Service};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

pub use self::facets::{CoverTone, CreationForm, CreationKind, CreationStatus, FormFilter};
use super::access::{DownloadAccess, MembershipSource};
use super::variants::Variant;

const CREATIONS: &str = "creations";

/// The largest page the backend serves.
pub const MAX_PAGE_SIZE: u32 = 100;

/// The longest creation name the backend accepts.
pub const MAX_NAME_LENGTH: usize = 512;

/// A creation as its owner sees it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Creation {
    pub id: Uuid,
    #[serde(default)]
    pub public_display_name: Option<String>,
    /// A short identifier for public addresses.
    #[serde(default)]
    pub short_id: Option<String>,
    pub form: CreationForm,
    pub kind: CreationKind,
    /// The color of the generated cover, which shows while the page has no cover image.
    pub cover_tone: CoverTone,
    /// The level of the default variant. The backend sends `private` when it knows no default.
    pub default_variant_access: DownloadAccess,
    /// The variants do not all share one level.
    #[serde(default)]
    pub access_varies: bool,
    #[serde(default)]
    pub membership_sources: Vec<MembershipSource>,
    #[serde(default)]
    pub has_packages: bool,
    #[serde(default)]
    pub header_image_blob_id: Option<Uuid>,
    #[serde(default)]
    pub cover_image_blob_id: Option<Uuid>,
    #[serde(default)]
    pub thumbnail_image_blob_id: Option<Uuid>,
    /// `None` or `TakenDown`.
    #[serde(default)]
    pub moderation_status: String,
    #[serde(default)]
    pub moderation_reason: Option<String>,
    #[serde(default)]
    pub variants: Option<Vec<Variant>>,
    /// Visitors can open the public link (see the module doc).
    pub is_viewable_by_visitors: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub modified_at: Option<OffsetDateTime>,
    /// The sort key of the list. Only a change by the creator or a new live version moves it.
    #[serde(with = "time::serde::rfc3339")]
    pub last_changed_at: OffsetDateTime,
}

/// A list row: the creation with its counters.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreationSummary {
    pub creation: Creation,
    pub default_variant_id: Uuid,
    #[serde(default)]
    pub default_variant_display_name: String,
    #[serde(default)]
    pub variant_count: u32,
    #[serde(default)]
    pub download_size: u64,
    #[serde(default)]
    pub download_count: u64,
    #[serde(default)]
    pub allocated_storage_size: u64,
    #[serde(default)]
    pub traffic_last30_days: u64,
    /// The version that the default variant serves.
    #[serde(default)]
    pub live_version: Option<u32>,
    /// When that version went live in the default variant. `None` when the backend has no record.
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub live_since: Option<OffsetDateTime>,
    /// The download sessions that completed in the last 30 days.
    #[serde(default)]
    pub downloads_last30_days: u64,
    #[serde(default)]
    pub has_active_upload: bool,
    /// An uploaded version that waits for Publish, with its variant and the plan that Publish makes
    /// live.
    #[serde(default)]
    pub ready_version: Option<u32>,
    #[serde(default)]
    pub ready_variant_id: Option<Uuid>,
    #[serde(default)]
    pub ready_plan_id: Option<Uuid>,
    /// The ready version holds the same files as the live version, so Publish changes nothing.
    #[serde(default)]
    pub ready_changes_nothing: bool,
    /// The download whose upload failed.
    #[serde(default)]
    pub failed_download_name: Option<String>,
    /// The extension of the one file of a shared file, in lower case and without the dot.
    #[serde(default)]
    pub file_extension: Option<String>,
}

/// One page of the creation list.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreationPage {
    #[serde(default)]
    pub items: Vec<CreationSummary>,
    /// Pass it back to read the next page; `None` on the last page.
    #[serde(default)]
    pub next_token: Option<String>,
}

/// The filters of the creation list. The list holds one form at a time, as the Studio lists its
/// pages and its shared files apart.
#[derive(Debug, Clone)]
pub struct CreationFilter {
    pub search: Option<String>,
    /// `None` lists every status.
    pub status: Option<CreationStatus>,
    pub form: FormFilter,
}

/// A new creation and its default variant.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedCreation {
    pub creation: Creation,
    pub default_variant_id: Uuid,
}

/// What [`create`] makes: a page, or a shared file, which has no kind. A page without a kind gets
/// the backend default, [`CreationKind::Other`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewCreation {
    Page(Option<CreationKind>),
    FileLink,
}

/// The result of a delete: what was removed and what a moderation case keeps.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteOutcome {
    #[serde(default)]
    pub deleted_ids: Vec<Uuid>,
    #[serde(default)]
    pub held: Vec<ModerationHold>,
}

/// A creation, variant or package that a moderation case keeps.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModerationHold {
    pub id: Uuid,
    pub reason: String,
    /// `None` while a report waits for a decision.
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub ends_at: Option<OffsetDateTime>,
}

/// One field change of a creation.
#[derive(Debug, Clone)]
pub enum CreationChange {
    Name(String),
    MembershipSources(Vec<MembershipSource>),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PublisherOwner {
    owner_user_id: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CreateCreationBody<'a> {
    public_display_name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<CreationKind>,
    form: CreationForm,
    #[serde(skip_serializing_if = "Option::is_none")]
    default_variant_access: Option<DownloadAccess>,
}

/// The user ID that owns the creations of the signed-in account; see the module doc.
pub async fn owner_user_id(api: &ApiClient) -> Result<String> {
    let owner =
        api.get(Service::Creators, &["publishers", "me"]).send_json::<PublisherOwner>().await;
    match owner {
        Ok(owner) => Ok(owner.owner_user_id),
        Err(error) if error.status() == Some(404) => Err(CliError::Input(
            "this account has no creator profile yet; set it up in the Studio first".to_owned(),
        )),
        Err(error) => Err(error),
    }
}

/// One page of the creations that `owner` owns, last changed first.
pub async fn list_page(
    api: &ApiClient,
    owner: &str,
    filter: &CreationFilter,
    size: u32,
    token: Option<&str>,
) -> Result<CreationPage> {
    api.get(Service::Content, &[CREATIONS, "summary"])
        .query("userId", owner)
        .query("size", size.clamp(1, MAX_PAGE_SIZE).to_string())
        .query_opt("token", token)
        .query_opt("search", filter.search.as_deref())
        .query_opt("status", filter.status.map(CreationStatus::query_value))
        .query("form", filter.form.query_value())
        .send_json()
        .await
}

pub async fn get(api: &ApiClient, creation: Uuid) -> Result<Creation> {
    api.get(Service::Content, &[CREATIONS, &creation.to_string()]).send_json().await
}

pub async fn summary(api: &ApiClient, creation: Uuid) -> Result<CreationSummary> {
    let id = creation.to_string();
    api.get(Service::Content, &[CREATIONS, &id, "summary"]).send_json().await
}

/// Creates a creation with one default variant at the level `access`. Without a level, only the
/// owner can download the variant. The backend refuses `Members` (see
/// [`super::access::is_members_refusal`]), because a new variant has no tier.
pub async fn create(
    api: &ApiClient,
    name: &str,
    new: NewCreation,
    access: Option<DownloadAccess>,
) -> Result<CreatedCreation> {
    let (kind, form) = match new {
        NewCreation::Page(kind) => (kind, CreationForm::Page),
        NewCreation::FileLink => (None, CreationForm::FileLink),
    };
    let body = CreateCreationBody {
        public_display_name: name,
        kind,
        form,
        default_variant_access: access,
    };
    api.post(Service::Content, &[CREATIONS]).json(&body)?.send_json().await
}

/// Applies the changes to the live creation in one request. The server refuses a name change of a
/// page here; the name of a page changes in its draft ([`super::page_draft::rename`]).
pub async fn change(api: &ApiClient, creation: Uuid, changes: &[CreationChange]) -> Result<()> {
    let patch = change_patch(changes)?;
    api.patch(Service::Content, &[CREATIONS, &creation.to_string()])
        .json_patch(&patch)?
        .send_empty()
        .await
}

/// Deletes creations. Every ID that the outcome names neither as deleted nor as held was not found
/// or belongs to another account.
pub async fn delete(api: &ApiClient, creations: &[Uuid]) -> Result<DeleteOutcome> {
    api.delete(Service::Content, &[CREATIONS]).json(creations)?.send_json().await
}

/// The JSON Patch for `changes`. Paths are the camelCase properties of the backend update record,
/// which binds them with the web defaults (camelCase, case-insensitive).
pub fn change_patch(changes: &[CreationChange]) -> Result<json_patch::Patch> {
    let operations: Vec<serde_json::Value> = changes
        .iter()
        .map(|change| {
            let (path, value) = match change {
                CreationChange::Name(name) => {
                    ("/publicDisplayName", serde_json::json!(name.trim()))
                }
                CreationChange::MembershipSources(sources) => {
                    ("/membershipSources", serde_json::json!(sources))
                }
            };
            serde_json::json!({ "op": "replace", "path": path, "value": value })
        })
        .collect();
    serde_json::from_value(serde_json::Value::Array(operations)).map_err(CliError::from)
}

/// Checks a creation name before a request: the backend refuses empty and long names.
pub fn validate_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() {
        return Err(CliError::Input("a creation name cannot be empty".to_owned()));
    }
    if name.chars().count() > MAX_NAME_LENGTH {
        return Err(CliError::Input(format!(
            "a creation name can have at most {MAX_NAME_LENGTH} characters"
        )));
    }
    Ok(name)
}

#[cfg(test)]
#[path = "creations_tests.rs"]
mod tests;
