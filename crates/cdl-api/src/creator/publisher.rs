//! The publisher profile of the signed-in account and the creator registration.
//!
//! `PUT publishers/me` replaces every field (a missing bio clears it), so an update starts from
//! [`UpdatePublisherRequest::keeping`] the loaded profile and changes only what the user gave.

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use cdl_core::{ApiClient, Result, Service};

/// The display name limit of the backend.
pub const DISPLAY_NAME_MAX_LENGTH: usize = 256;
/// The bio limit of the backend.
pub const BIO_MAX_LENGTH: usize = 2000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Publisher {
    pub id: Uuid,
    pub display_name: String,
    pub slug: String,
    #[serde(default)]
    pub bio: Option<String>,
    #[serde(default)]
    pub avatar_media_asset_id: Option<Uuid>,
    #[serde(default)]
    pub cover_media_asset_id: Option<Uuid>,
    #[serde(default)]
    pub owner_user_id: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(default)]
    pub members: Vec<PublisherMember>,
    /// The rich-text about page as a JSON string.
    #[serde(default)]
    pub about: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublisherMember {
    pub user_id: String,
    /// `Owner`, `Admin` or `Member`.
    pub role: String,
}

/// The full profile write of `PUT publishers/me`. The request has no name: only the browser renames.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePublisherRequest {
    pub bio: Option<String>,
    pub avatar_media_asset_id: Option<Uuid>,
    pub cover_media_asset_id: Option<Uuid>,
    /// The rich-text about page as a JSON string.
    pub about: String,
}

impl UpdatePublisherRequest {
    /// A write that keeps every field of `publisher`.
    pub fn keeping(publisher: &Publisher) -> Self {
        Self {
            bio: publisher.bio.clone(),
            avatar_media_asset_id: publisher.avatar_media_asset_id,
            cover_media_asset_id: publisher.cover_media_asset_id,
            about: publisher.about.clone(),
        }
    }
}

/// The answer of the creator registration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatorRegistration {
    pub user_id: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CreatePublisherRequest<'a> {
    display_name: &'a str,
}

/// Makes the signed-in account a creator account. Calling it again is harmless.
pub async fn register_creator(api: &ApiClient) -> Result<CreatorRegistration> {
    api.post(Service::Creators, &["register"]).send_json().await
}

/// Creates the publisher of the signed-in account, or returns the one it already owns.
pub async fn create(api: &ApiClient, display_name: &str) -> Result<Publisher> {
    api.post(Service::Creators, &["publishers"])
        .json(&CreatePublisherRequest { display_name })?
        .send_json()
        .await
}

/// The publisher that the signed-in account owns; fails with HTTP 404 when there is none.
pub async fn mine(api: &ApiClient) -> Result<Publisher> {
    api.get(Service::Creators, &["publishers", "me"]).send_json().await
}

/// Every publisher that the signed-in account is a member of.
pub async fn memberships(api: &ApiClient) -> Result<Vec<Publisher>> {
    api.get(Service::Creators, &["publishers", "mine"]).send_json().await
}

/// One publisher that the signed-in account is a member of.
pub async fn by_id(api: &ApiClient, id: Uuid) -> Result<Publisher> {
    api.get(Service::Creators, &["publishers", &id.to_string()]).send_json().await
}

/// Replaces the profile of the owned publisher.
pub async fn update(api: &ApiClient, request: &UpdatePublisherRequest) -> Result<Publisher> {
    api.put(Service::Creators, &["publishers", "me"]).json(request)?.send_json().await
}
