//! The communities (hubs) of the owned publisher and the creations each one shows.
//!
//! The backend edits a community with an RFC 6902 JSON Patch over its editable fields, so a
//! change names only the fields that it sets; [`CommunityChanges::to_patch`] builds that patch.
//! The thumbnail, the cover and the galleries hold media asset IDs (see
//! `content::media`). The galleries are one field: a gallery change sends the whole list.

use json_patch::jsonptr::PointerBuf;
use json_patch::{Patch, PatchOperation, ReplaceOperation};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;
use uuid::Uuid;

use cdl_core::{ApiClient, Result, Service};

/// The title limit of the backend.
pub const TITLE_MAX_LENGTH: usize = 256;
/// The description limit of the backend.
pub const DESCRIPTION_MAX_LENGTH: usize = 2048;

/// A row of the community list.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommunityListItem {
    pub id: Uuid,
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub thumbnail_media_asset_id: Option<Uuid>,
    #[serde(default)]
    pub cover_media_asset_id: Option<Uuid>,
    #[serde(default)]
    pub sort_order: i32,
    #[serde(default)]
    pub publisher_slug: String,
}

/// The editor view of one community.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Community {
    pub id: Uuid,
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    /// The rich-text about page as a JSON string.
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub thumbnail_media_asset_id: Option<Uuid>,
    #[serde(default)]
    pub cover_media_asset_id: Option<Uuid>,
    #[serde(default)]
    pub galleries: Vec<CommunityGallery>,
    #[serde(default)]
    pub sort_order: i32,
    /// The attached creations, in display order.
    #[serde(default)]
    pub creation_ids: Vec<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub modified_at: Option<OffsetDateTime>,
    #[serde(default)]
    pub publisher_slug: String,
    /// The publisher that holds the media of the community; an upload for it names this ID.
    pub publisher_id: Uuid,
    /// The concurrency token to send as `If-Match` with an edit.
    pub row_version: u32,
}

/// A titled, ordered group of media on the community page. The backend keeps at most one main
/// gallery (the first one that asks), numbers `sort_order` by the position in the list, and gives
/// a new gallery (sent with the nil ID) an ID of its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommunityGallery {
    pub id: Uuid,
    pub title: String,
    #[serde(default)]
    pub is_main: bool,
    /// Media asset IDs, in display order.
    #[serde(default)]
    pub image_media_asset_ids: Vec<Uuid>,
    #[serde(default)]
    pub sort_order: i32,
}

impl CommunityGallery {
    fn to_wire(&self) -> Value {
        serde_json::json!({
            "id": self.id,
            "title": self.title,
            "isMain": self.is_main,
            "imageMediaAssetIds": self.image_media_asset_ids,
            "sortOrder": self.sort_order,
        })
    }
}

/// The gallery title limit of the backend; it cuts longer titles.
pub const GALLERY_TITLE_MAX_LENGTH: usize = 128;

/// The ordered creation IDs of a community, the answer of every creation link call.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommunityCreations {
    #[serde(default)]
    pub creation_ids: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommunityPostCount {
    pub post_count: u32,
}

/// A change of the thumbnail or the cover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageChange {
    /// Show this media asset.
    Set(Uuid),
    Remove,
}

/// The fields that an edit sets; `None` keeps the stored value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommunityChanges {
    pub title: Option<String>,
    /// `Some("")` clears the description.
    pub description: Option<String>,
    /// The rich-text about page as a JSON string.
    pub about: Option<String>,
    pub thumbnail: Option<ImageChange>,
    pub cover: Option<ImageChange>,
    /// The whole gallery list; the backend replaces the stored one.
    pub galleries: Option<Vec<CommunityGallery>>,
}

impl CommunityChanges {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// One `replace` operation per set field.
    pub fn to_patch(&self) -> Patch {
        let text = |value: &Option<String>| value.clone().map(Value::String);
        let asset = |value: &Option<ImageChange>| {
            value.map(|change| match change {
                ImageChange::Set(id) => Value::String(id.to_string()),
                ImageChange::Remove => Value::Null,
            })
        };
        let galleries = self.galleries.as_ref().map(|galleries| {
            Value::Array(galleries.iter().map(CommunityGallery::to_wire).collect())
        });
        let fields = [
            ("title", text(&self.title)),
            ("description", text(&self.description)),
            ("about", text(&self.about)),
            ("thumbnailMediaAssetId", asset(&self.thumbnail)),
            ("coverMediaAssetId", asset(&self.cover)),
            ("galleries", galleries),
        ];
        let operations = fields
            .into_iter()
            .filter_map(|(field, value)| {
                Some(PatchOperation::Replace(ReplaceOperation {
                    path: PointerBuf::from_tokens([field]),
                    value: value?,
                }))
            })
            .collect();
        Patch(operations)
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CreateCommunityRequest<'a> {
    title: &'a str,
    description: Option<&'a str>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReorderCommunitiesRequest<'a> {
    community_ids: &'a [Uuid],
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AttachCreationRequest {
    creation_id: String,
    sort_order: Option<u32>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReorderCreationsRequest {
    creation_ids: Vec<String>,
}

const GROUP: &str = "communities";

pub async fn list(api: &ApiClient) -> Result<Vec<CommunityListItem>> {
    api.get(Service::Creators, &[GROUP]).send_json().await
}

pub async fn get(api: &ApiClient, id: Uuid) -> Result<Community> {
    api.get(Service::Creators, &[GROUP, &id.to_string()]).send_json().await
}

/// The number of posts (drafts and published) that deleting the community deletes with it.
pub async fn post_count(api: &ApiClient, id: Uuid) -> Result<CommunityPostCount> {
    api.get(Service::Creators, &[GROUP, &id.to_string(), "post-count"]).send_json().await
}

pub async fn create(api: &ApiClient, title: &str, description: Option<&str>) -> Result<Community> {
    api.post(Service::Creators, &[GROUP])
        .json(&CreateCommunityRequest { title, description })?
        .send_json()
        .await
}

/// Puts the owned communities in the given order; IDs of other publishers are ignored.
pub async fn reorder(api: &ApiClient, community_ids: &[Uuid]) -> Result<Vec<CommunityListItem>> {
    api.put(Service::Creators, &[GROUP, "order"])
        .json(&ReorderCommunitiesRequest { community_ids })?
        .send_json()
        .await
}

/// Applies `changes` against the loaded `row_version`.
pub async fn update(
    api: &ApiClient,
    id: Uuid,
    changes: &CommunityChanges,
    row_version: u32,
) -> Result<Community> {
    api.patch(Service::Creators, &[GROUP, &id.to_string()])
        .json_patch(&changes.to_patch())?
        .if_match(row_version.to_string())
        .send_json()
        .await
}

/// Deletes the community together with its posts.
pub async fn delete(api: &ApiClient, id: Uuid) -> Result<()> {
    api.delete(Service::Creators, &[GROUP, &id.to_string()]).send_empty().await
}

/// Shows a creation in the community, at `position` (0 is first) or at the end.
pub async fn attach_creation(
    api: &ApiClient,
    id: Uuid,
    creation_id: Uuid,
    position: Option<u32>,
) -> Result<CommunityCreations> {
    let request =
        AttachCreationRequest { creation_id: creation_id.to_string(), sort_order: position };
    api.post(Service::Creators, &[GROUP, &id.to_string(), "creations"])
        .json(&request)?
        .send_json()
        .await
}

pub async fn detach_creation(
    api: &ApiClient,
    id: Uuid,
    creation_id: Uuid,
) -> Result<CommunityCreations> {
    let community = id.to_string();
    let creation = creation_id.to_string();
    api.delete(Service::Creators, &[GROUP, community.as_str(), "creations", creation.as_str()])
        .send_json()
        .await
}

pub async fn reorder_creations(
    api: &ApiClient,
    id: Uuid,
    creation_ids: &[Uuid],
) -> Result<CommunityCreations> {
    let request = ReorderCreationsRequest {
        creation_ids: creation_ids.iter().map(Uuid::to_string).collect(),
    };
    api.put(Service::Creators, &[GROUP, &id.to_string(), "creations", "order"])
        .json(&request)?
        .send_json()
        .await
}
