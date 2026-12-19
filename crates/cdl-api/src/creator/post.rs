//! Community posts of the owned publisher: drafts, saves, publishing.
//!
//! A post is created as a draft with a title (`POST posts`) and then saved in full
//! (`PUT posts/{id}`): the save replaces every field, so an edit starts from
//! [`SavePostRequest::keeping`] the loaded post. Publishing copies the saved draft into a
//! published revision; a later save changes the draft only, until the post is published again.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use cdl_core::{ApiClient, Result, Service};

use super::authoring_contract::PostKey;
use crate::content::media::ViewGrant;

/// The title limit of the backend.
pub const TITLE_MAX_LENGTH: usize = 256;
/// The excerpt limit of the backend.
pub const EXCERPT_MAX_LENGTH: usize = 512;

/// Who may read the gated part of a post.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PostAccess {
    /// Free to read, except below a paywall marker.
    Public,
    /// Members only, from the top (or from the paywall marker on).
    Members,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PostStatus {
    /// An untouched shell of the web editor.
    Blank,
    Draft,
    Published,
    #[serde(other)]
    Unknown,
}

/// A row of the post list.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostListItem {
    pub id: Uuid,
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub excerpt: Option<String>,
    #[serde(default)]
    pub cover_media_asset_id: Option<Uuid>,
    pub status: PostStatus,
    pub access: PostAccess,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub published_at: Option<OffsetDateTime>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub scheduled_publish_at: Option<OffsetDateTime>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub modified_at: Option<OffsetDateTime>,
    #[serde(flatten)]
    pub key: PostKey,
}

/// The editor view of one post, with the draft body.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Post {
    pub id: Uuid,
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub excerpt: Option<String>,
    #[serde(default)]
    pub cover_media_asset_id: Option<Uuid>,
    pub status: PostStatus,
    pub access: PostAccess,
    /// The rich-text body as a JSON string.
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub body_schema_version: u32,
    #[serde(default)]
    pub creation_id: Option<String>,
    #[serde(default)]
    pub variant_id: Option<Uuid>,
    #[serde(default)]
    pub package_id: Option<Uuid>,
    #[serde(default)]
    pub community_id: Option<Uuid>,
    #[serde(default)]
    pub is_promoted: bool,
    /// The tiers that a members-only post requires, any one of them; empty means any member.
    #[serde(default)]
    pub required_tier_ids: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default = "enabled")]
    pub comments_enabled: bool,
    /// Whether the first publish mails the post to the community.
    #[serde(default = "enabled")]
    pub send_mail: bool,
    #[serde(default)]
    pub collection_id: Option<Uuid>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub published_at: Option<OffsetDateTime>,
    /// When the backend publishes the unpublished post by itself.
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub scheduled_publish_at: Option<OffsetDateTime>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub modified_at: Option<OffsetDateTime>,
    /// The publisher that holds the media of the post; an upload for it names this ID.
    pub publisher_id: Uuid,
    /// The concurrency token to send as `If-Match` with a save.
    pub row_version: u32,
    #[serde(flatten)]
    pub key: PostKey,
    /// The grant that opens each medium of the post for its author. Never printed.
    #[serde(default, skip_serializing)]
    pub media_view_grants: HashMap<Uuid, ViewGrant>,
}

fn enabled() -> bool {
    true
}

/// The full draft write of `PUT posts/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavePostRequest {
    pub title: String,
    pub excerpt: Option<String>,
    pub access: PostAccess,
    /// The rich-text body as a JSON string; the backend refuses an empty string.
    pub body: String,
    pub cover_media_asset_id: Option<Uuid>,
    /// The linked creation. The backend checks that the creation is the publisher's own, that
    /// the variant belongs to it, and that the package is the variant's current package.
    pub creation_id: Option<String>,
    pub variant_id: Option<Uuid>,
    pub package_id: Option<Uuid>,
    pub community_id: Option<Uuid>,
    pub is_promoted: bool,
    /// Only a members-only post keeps tiers; the backend drops them from a public post.
    pub required_tier_ids: Vec<String>,
    pub tags: Vec<String>,
    pub comments_enabled: bool,
    /// The backend refuses a schedule on a published post and a new time in the past.
    #[serde(with = "time::serde::rfc3339::option")]
    pub scheduled_publish_at: Option<OffsetDateTime>,
    pub send_mail: bool,
    /// A collection of the community of the post; `None` takes the post out of its collection.
    pub collection_id: Option<Uuid>,
    #[serde(flatten)]
    pub key: PostKey,
}

impl SavePostRequest {
    /// A save that keeps every field of `post`. The body is written again in the key order of
    /// [`super::rich_text::to_wire`], because the backend stores the document in its own key
    /// order and a text compare with a planned save would always see a change.
    pub fn keeping(post: &Post) -> Self {
        let body = super::rich_text::from_wire(&post.body)
            .map_or_else(|_| post.body.clone(), |document| super::rich_text::to_wire(&document));
        Self {
            title: post.title.clone(),
            excerpt: post.excerpt.clone(),
            access: post.access,
            body,
            cover_media_asset_id: post.cover_media_asset_id,
            creation_id: post.creation_id.clone(),
            variant_id: post.variant_id,
            package_id: post.package_id,
            community_id: post.community_id,
            is_promoted: post.is_promoted,
            required_tier_ids: post.required_tier_ids.clone(),
            tags: post.tags.clone(),
            comments_enabled: post.comments_enabled,
            scheduled_publish_at: post.scheduled_publish_at,
            send_mail: post.send_mail,
            collection_id: post.collection_id,
            key: post.key.clone(),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CreatePostRequest<'a> {
    title: &'a str,
    community_id: Option<Uuid>,
    #[serde(flatten)]
    key: &'a PostKey,
}

const GROUP: &str = "posts";

/// The owned posts (at most 100, the backend's page size), optionally of one community.
pub async fn list(api: &ApiClient, community_id: Option<Uuid>) -> Result<Vec<PostListItem>> {
    api.get(Service::Creators, &[GROUP])
        .query_opt("communityId", community_id.map(|id| id.to_string()))
        .send_json()
        .await
}

pub async fn get(api: &ApiClient, id: Uuid) -> Result<Post> {
    api.get(Service::Creators, &[GROUP, &id.to_string()]).send_json().await
}

/// Creates a draft with an empty body.
pub async fn create(
    api: &ApiClient,
    title: &str,
    community_id: Option<Uuid>,
    key: &PostKey,
) -> Result<Post> {
    api.post(Service::Creators, &[GROUP])
        .json(&CreatePostRequest { title, community_id, key })?
        .send_json()
        .await
}

/// Saves the draft against the loaded `row_version`.
pub async fn save(
    api: &ApiClient,
    id: Uuid,
    request: &SavePostRequest,
    row_version: u32,
) -> Result<Post> {
    api.put(Service::Creators, &[GROUP, &id.to_string()])
        .json(request)?
        .if_match(row_version.to_string())
        .send_json()
        .await
}

/// Publishes the saved draft, or republishes it when the post is already public.
pub async fn publish(api: &ApiClient, id: Uuid) -> Result<Post> {
    api.post(Service::Creators, &[GROUP, &id.to_string(), "publish"]).send_json().await
}

/// Takes the post off the public pages; it becomes a draft again.
pub async fn unpublish(api: &ApiClient, id: Uuid) -> Result<Post> {
    api.post(Service::Creators, &[GROUP, &id.to_string(), "unpublish"]).send_json().await
}

pub async fn delete(api: &ApiClient, id: Uuid) -> Result<()> {
    api.delete(Service::Creators, &[GROUP, &id.to_string()]).send_empty().await
}
