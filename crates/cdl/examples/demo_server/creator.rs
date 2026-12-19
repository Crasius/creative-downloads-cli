//! The Creator service calls of the recordings: the community, its posts and personal access
//! tokens.
//!
//! A new post starts as a draft with an empty body. A save replaces every field and needs the
//! current row version in `If-Match`; publishing stamps the publish time. The post list shows the
//! new post above the older ones of [`catalog::POSTS`].

use std::collections::HashMap;

use cdl_api::creator::access_tokens::AccessToken;
use cdl_api::creator::authoring_contract::PostKey;
use cdl_api::creator::community::Community;
use cdl_api::creator::post::{Post, PostAccess, PostListItem, PostStatus};
use serde::Deserialize;
use serde_json::json;
use time::OffsetDateTime;
use uuid::Uuid;
use wiremock::Request;

use crate::catalog::{self, INSIDERS, POSTS, PUBLISHER};
use crate::gateway::{Answer, Problem, problem, read_body, reply};

/// The post and the token that the recordings create.
const NEW_POST: Uuid = Uuid::from_u128(0xe2d4_f6a8_1c3b_4e57_9a0d_b8c6_e4f2_1a39);
const NEW_TOKEN: Uuid = Uuid::from_u128(0x0f8b_3d6e_a29c_4175_be04_c7d1_93a5_e286);

/// A made-up secret: it opens nothing, and the `DEMO` in its display prefix says so.
const TOKEN_SECRET: &str = "cdl_pat_DEMOk7Qm2xVb9RtL4wNp8ZcHs3Fd6YgJa1Ue5";

#[derive(Debug, Default)]
pub struct CreatorState {
    post: Option<Post>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreatePost {
    title: String,
    community_id: Option<Uuid>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavePost {
    title: String,
    excerpt: Option<String>,
    access: PostAccess,
    body: String,
    cover_media_asset_id: Option<Uuid>,
    creation_id: Option<String>,
    variant_id: Option<Uuid>,
    package_id: Option<Uuid>,
    community_id: Option<Uuid>,
    is_promoted: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateToken {
    name: String,
    scopes: Vec<String>,
    #[serde(with = "time::serde::rfc3339")]
    expires_at: OffsetDateTime,
}

impl CreatorState {
    /// `POST posts`: a draft with a title and an empty body.
    pub fn create_post(&mut self, request: &Request) -> Answer {
        let created: CreatePost = read_body(request)?;
        let title = created.title.trim().to_owned();
        let post = Post {
            id: NEW_POST,
            slug: slug(&title),
            title,
            excerpt: None,
            cover_media_asset_id: None,
            status: PostStatus::Draft,
            access: PostAccess::Public,
            body: String::new(),
            body_schema_version: 1,
            creation_id: None,
            variant_id: None,
            package_id: None,
            community_id: created.community_id,
            is_promoted: false,
            required_tier_ids: Vec::new(),
            tags: Vec::new(),
            comments_enabled: true,
            send_mail: true,
            collection_id: None,
            published_at: None,
            scheduled_publish_at: None,
            modified_at: Some(OffsetDateTime::now_utc()),
            publisher_id: PUBLISHER,
            row_version: 1,
            key: PostKey::default(),
            media_view_grants: HashMap::new(),
        };
        let answer = reply(201, &post);
        self.post = Some(post);
        answer
    }

    /// `GET communities/{id}`: "Northwind Insiders", which a post with media reads for the
    /// publisher that holds its uploads.
    pub fn get_community(id: &str, now: OffsetDateTime) -> Answer {
        if id != INSIDERS.to_string() {
            return Err(problem(404, "The community does not exist."));
        }
        let community = Community {
            id: INSIDERS,
            slug: "northwind-insiders".to_owned(),
            title: "Northwind Insiders".to_owned(),
            description: None,
            about: String::new(),
            thumbnail_media_asset_id: None,
            cover_media_asset_id: None,
            galleries: Vec::new(),
            sort_order: 0,
            creation_ids: vec![catalog::LANTERN_KEEP.to_string()],
            created_at: catalog::days_before(now, 120),
            modified_at: None,
            publisher_slug: catalog::publisher(now).slug,
            publisher_id: PUBLISHER,
            row_version: 1,
        };
        reply(200, &community)
    }

    /// `GET posts/{id}`.
    pub fn get_post(&self, id: &str) -> Answer {
        let post = self.post.as_ref().filter(|_| id == NEW_POST.to_string());
        reply(200, post.ok_or_else(|| problem(404, "The post does not exist."))?)
    }

    /// `PUT posts/{id}`: replaces the draft when `If-Match` names its row version.
    pub fn save_post(&mut self, id: &str, request: &Request) -> Answer {
        let post = self.post_named(id)?;
        let version = request.headers.get("if-match").and_then(|value| value.to_str().ok());
        if version != Some(post.row_version.to_string().as_str()) {
            return Err(problem(409, "Someone saved the post in the meantime; load it again."));
        }
        let saved: SavePost = read_body(request)?;
        saved.title.trim().clone_into(&mut post.title);
        post.slug = slug(&post.title);
        post.excerpt = saved.excerpt;
        post.access = saved.access;
        post.body = saved.body;
        post.cover_media_asset_id = saved.cover_media_asset_id;
        post.creation_id = saved.creation_id;
        post.variant_id = saved.variant_id;
        post.package_id = saved.package_id;
        post.community_id = saved.community_id;
        post.is_promoted = saved.is_promoted;
        post.modified_at = Some(OffsetDateTime::now_utc());
        post.row_version += 1;
        reply(200, &*post)
    }

    /// `POST posts/{id}/publish`.
    pub fn publish_post(&mut self, id: &str) -> Answer {
        let post = self.post_named(id)?;
        let now = OffsetDateTime::now_utc();
        post.status = PostStatus::Published;
        post.published_at = Some(now);
        post.modified_at = Some(now);
        post.row_version += 1;
        reply(200, &*post)
    }

    /// `GET posts`: the new post and the older ones, newest first.
    pub fn list_posts(&self, request: &Request, now: OffsetDateTime) -> Answer {
        let community = request
            .url
            .query_pairs()
            .find(|(key, _)| key == "communityId")
            .and_then(|(_, value)| Uuid::parse_str(&value).ok());
        let new = self
            .post
            .iter()
            .filter(|post| community.is_none() || post.community_id == community)
            .map(|post| PostListItem {
                id: post.id,
                slug: post.slug.clone(),
                title: post.title.clone(),
                excerpt: post.excerpt.clone(),
                cover_media_asset_id: post.cover_media_asset_id,
                status: post.status,
                access: post.access,
                published_at: post.published_at,
                scheduled_publish_at: post.scheduled_publish_at,
                modified_at: post.modified_at,
                key: post.key.clone(),
            });
        let older = POSTS
            .iter()
            .filter(|_| community.is_none_or(|community| community == INSIDERS))
            .map(|row| PostListItem {
                id: row.id,
                slug: slug(row.title),
                title: row.title.to_owned(),
                excerpt: None,
                cover_media_asset_id: None,
                status: row.status,
                access: row.access,
                published_at: row.published_days_ago.map(|days| catalog::days_before(now, days)),
                scheduled_publish_at: None,
                modified_at: Some(catalog::days_before(now, row.modified_days_ago)),
                key: PostKey::default(),
            });
        let rows: Vec<PostListItem> = new.chain(older).collect();
        reply(200, &rows)
    }

    /// `POST access-tokens`: the new token and its made-up secret.
    pub fn create_token(request: &Request) -> Answer {
        let asked: CreateToken = read_body(request)?;
        let token = AccessToken {
            id: NEW_TOKEN,
            name: asked.name.trim().to_owned(),
            prefix: TOKEN_SECRET.chars().take(12).collect(),
            scopes: asked.scopes,
            created_at: OffsetDateTime::now_utc(),
            expires_at: asked.expires_at,
            last_used_at: None,
        };
        // `CreatedAccessToken` has no `Serialize` on purpose, so the answer wraps the token here.
        reply(201, &json!({ "token": token, "secret": TOKEN_SECRET }))
    }

    fn post_named(&mut self, id: &str) -> Result<&mut Post, Problem> {
        self.post
            .as_mut()
            .filter(|_| id == NEW_POST.to_string())
            .ok_or_else(|| problem(404, "The post does not exist."))
    }
}

fn slug(title: &str) -> String {
    title
        .to_lowercase()
        .split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}
