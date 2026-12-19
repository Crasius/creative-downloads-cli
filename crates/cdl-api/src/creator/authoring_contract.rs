//! The server parts that `cdl post apply` builds on and that the platform added for it: the post
//! key, the lookup of a post by its key, the tiers of a community and the collections of a
//! community with a personal access token (`communities:read`, writes `communities:write`).
//!
//! Every wire name of these parts lives in this module, so a renamed member or route is a fix in
//! one place:
//!
//! - A post has an optional `key`, chosen by the creator: 1 to [`KEY_MAX_LENGTH`] characters of
//!   `a-z`, `0-9`, `-`, `_` and `.`, unique among the posts of a community that are not deleted.
//!   `POST posts` and `PUT posts/{id}` set it, and the editor view returns it. The save is a full
//!   replace, so a save without the key clears it. A key that another post of the community holds
//!   fails with 409 and the reason [`KEY_TAKEN`].
//! - `GET posts?communityId={id}&key={key}` lists the post with that key: none or one.
//! - `GET communities/{id}/tiers` lists the tiers that the members of the community can hold, and
//!   says whether every membership provider answered (`isComplete`). An incomplete list fails,
//!   because a name could then match the wrong tier or none.
//! - `GET communities/{id}/collections` lists the collections of the community.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use cdl_core::{ApiClient, ApiFailure, CliError, Result, Service};

use super::post::PostListItem;

/// The key limit of the backend.
pub const KEY_MAX_LENGTH: usize = 100;

/// The conflict reason of a key that another post of the community holds.
pub const KEY_TAKEN: &str = "key-taken";

/// The `key` member of the post DTOs, flattened into them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostKey {
    /// Not sent when it is `None`, so a post without a key saves as before.
    #[serde(rename = "key", default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

impl PostKey {
    pub fn new(value: Option<String>) -> Self {
        Self { value }
    }
}

/// Checks a key against the rules of the backend before a call.
pub fn check_key(key: &str) -> Result<()> {
    let allowed = |character: char| {
        character.is_ascii_lowercase()
            || character.is_ascii_digit()
            || matches!(character, '-' | '_' | '.')
    };
    let fits = !key.is_empty() && key.len() <= KEY_MAX_LENGTH && key.chars().all(allowed);
    if fits {
        return Ok(());
    }
    Err(CliError::Input(format!(
        "the post key \"{key}\" is not valid: use 1 to {KEY_MAX_LENGTH} characters of a-z, 0-9, \
         '-', '_' and '.', for example release-1.4.0"
    )))
}

/// Says what to do when the server refused a post key that another post holds; the exit code
/// stays 6.
pub fn explain_key_conflict(error: CliError, key: Option<&str>) -> CliError {
    let CliError::Api(mut failure) = error else {
        return error;
    };
    if failure.reason.as_deref() == Some(KEY_TAKEN) {
        failure.detail = format!(
            "another post of the community holds the key \"{}\"; choose another key, or let \
             `cdl post apply` change that post",
            key.unwrap_or_default()
        );
    }
    CliError::Api(failure)
}

/// The post of `community` that holds `key`, if any.
pub async fn find_by_key(
    api: &ApiClient,
    community: Uuid,
    key: &str,
) -> Result<Option<PostListItem>> {
    let items: Vec<PostListItem> = api
        .get(Service::Creators, &["posts"])
        .query("communityId", community.to_string())
        .query("key", key)
        .send_json()
        .await?;
    Ok(items.into_iter().find(|item| item.key.value.as_deref() == Some(key)))
}

/// A tier that members of a community can hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommunityTier {
    /// The tier ID of the membership provider; posts and paywall lines name tiers by it.
    pub id: String,
    pub title: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommunityTiers {
    tiers: Vec<CommunityTier>,
    is_complete: bool,
}

/// The tiers of a community; fails when a membership provider did not answer.
pub async fn community_tiers(api: &ApiClient, community: Uuid) -> Result<Vec<CommunityTier>> {
    let read: CommunityTiers = api
        .get(Service::Creators, &["communities", &community.to_string(), "tiers"])
        .send_json()
        .await?;
    if !read.is_complete {
        // The same refusal as the 503 of a save whose tiers the provider cannot check: exit 7.
        return Err(CliError::Api(Box::new(ApiFailure {
            status: 503,
            method: "GET".to_owned(),
            path: format!("communities/{community}/tiers"),
            detail: "a membership provider of the community did not answer, so the tier list \
                     is not complete and cdl cannot resolve tier names. Run the command again \
                     later"
                .to_owned(),
            reason: None,
            extensions: serde_json::Map::new(),
        })));
    }
    Ok(read.tiers)
}

/// A collection of a community, as the Studio list shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommunityCollection {
    pub id: Uuid,
    pub title: String,
}

pub async fn community_collections(
    api: &ApiClient,
    community: Uuid,
) -> Result<Vec<CommunityCollection>> {
    api.get(Service::Creators, &["communities", &community.to_string(), "collections"])
        .send_json()
        .await
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use cdl_core::CliError;
    use uuid::Uuid;

    use super::{check_key, community_tiers, explain_key_conflict, find_by_key};
    use crate::creator::creator_tests::client;

    #[test]
    fn a_key_takes_lowercase_letters_digits_dashes_underscores_and_dots() {
        for key in ["release-1.4.0", "a", "devlog_12", &"k".repeat(100)] {
            assert!(check_key(key).is_ok(), "{key}");
        }
        for key in ["", "Release", "two words", "ümlaut", "a/b", &"k".repeat(101)] {
            assert!(check_key(key).is_err(), "{key}");
        }
    }

    #[tokio::test]
    async fn the_lookup_by_key_finds_one_post_or_none() {
        let server = MockServer::start().await;
        let community = Uuid::from_u128(12);
        Mock::given(method("GET"))
            .and(path("/creators/v1/posts"))
            .and(query_param("communityId", community.to_string()))
            .and(query_param("key", "release-1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
                "id": Uuid::from_u128(1), "slug": "release-1", "key": "release-1",
                "title": "Release 1", "status": "Draft", "access": "Public", "hasDownload": false,
                "mediaViewGrants": {}
            }])))
            .mount(&server)
            .await;
        let api = client(&server);
        let found = find_by_key(&api, community, "release-1").await.unwrap().unwrap();
        assert_eq!((found.id, found.key.value.as_deref()), (Uuid::from_u128(1), Some("release-1")));
        assert!(find_by_key(&api, community, "release-2").await.is_err(), "no mock: 404");
    }

    #[tokio::test]
    async fn an_incomplete_tier_list_fails_with_exit_code_7() {
        let server = MockServer::start().await;
        let community = Uuid::from_u128(12);
        Mock::given(method("GET"))
            .and(path(format!("/creators/v1/communities/{community}/tiers")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "tiers": [{ "id": "101", "title": "Builder", "providerKey": "patreon" }],
                "isComplete": false
            })))
            .mount(&server)
            .await;
        let error = community_tiers(&client(&server), community).await.unwrap_err();
        assert_eq!(error.exit_code(), 7);
        assert!(error.to_string().contains("tier list is not complete"), "{error}");
    }

    #[test]
    fn a_taken_key_says_what_to_do_and_keeps_exit_code_6() {
        let body = br#"{"title":"Conflict","status":409,"conflictReason":"key-taken"}"#;
        let failure = cdl_core::http::failure_from(
            &reqwest::Method::PUT,
            &url::Url::parse("https://api.test/creators/v1/posts/x").unwrap(),
            reqwest::StatusCode::CONFLICT,
            body,
        );
        let error = explain_key_conflict(CliError::Api(Box::new(failure)), Some("release-1"));
        assert_eq!(error.exit_code(), 6);
        assert!(error.to_string().contains("holds the key \"release-1\""), "{error}");
    }
}
