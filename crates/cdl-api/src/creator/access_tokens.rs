//! Personal access tokens of the signed-in user (`/creators/v1/access-tokens`).
//!
//! A token acts as the user who created it, limited to its scopes. The server stores only a hash
//! and returns the secret once, in the answer to [`create`]. The server refuses these calls when
//! the bearer is itself a personal access token, so they need the OAuth sign-in.

use serde::{Deserialize, Deserializer, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use cdl_core::{ApiClient, Result, Secret, Service};

/// The name limit of the backend.
pub const NAME_MAX_LENGTH: usize = 100;

/// A scope that a token can carry, with what it grants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scope {
    pub name: &'static str,
    pub grants: &'static str,
}

/// The scopes that the server knows. A write scope includes the read scope of its area,
/// `packages:publish` includes `creations:read`, and `creations:read` includes `publisher:read`.
pub const SCOPES: [Scope; 7] = [
    Scope {
        name: "creations:read",
        grants: "read creations, variants, access, versions, stats and your publisher profile",
    },
    Scope { name: "creations:write", grants: "change and delete creations, variants and access" },
    Scope { name: "packages:publish", grants: "upload builds and publish them as versions" },
    Scope { name: "communities:read", grants: "read communities and posts" },
    Scope { name: "communities:write", grants: "change communities and write posts" },
    Scope { name: "publisher:read", grants: "read your publisher profile" },
    Scope { name: "publisher:write", grants: "change your publisher profile" },
];

/// A token as the list shows it; the secret is never part of it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccessToken {
    pub id: Uuid,
    pub name: String,
    /// The first 12 characters of the secret, for example `cdl_pat_AbCd`.
    pub prefix: String,
    /// Scope names as the server sent them; a scope that this version does not know is kept.
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub last_used_at: Option<OffsetDateTime>,
}

impl AccessToken {
    /// Whether the token expired at `now`. The list keeps expired tokens until they are revoked.
    pub fn is_expired(&self, now: OffsetDateTime) -> bool {
        self.expires_at <= now
    }
}

/// The answer to [`create`]: the new token and its secret. It derives no `Serialize`, so the
/// secret reaches output only where a command exposes it on purpose.
#[derive(Debug, Deserialize)]
pub struct CreatedAccessToken {
    pub token: AccessToken,
    #[serde(deserialize_with = "secret")]
    pub secret: Secret,
}

fn secret<'de, D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Secret, D::Error> {
    String::deserialize(deserializer).map(Secret::new)
}

/// What [`create`] sends.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewAccessToken {
    pub name: String,
    pub scopes: Vec<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
}

const GROUP: &str = "access-tokens";

/// The tokens of the user, newest first; revoked tokens are left out.
pub async fn list(api: &ApiClient) -> Result<Vec<AccessToken>> {
    api.get(Service::Creators, &[GROUP]).send_json().await
}

/// Creates a token. The call runs once: a retry could create a second token.
pub async fn create(api: &ApiClient, token: &NewAccessToken) -> Result<CreatedAccessToken> {
    api.post(Service::Creators, &[GROUP]).json(token)?.send_json().await
}

/// Revokes a token. The Creator service refuses it at once; other services can accept it for up
/// to 60 seconds more, from their cache.
pub async fn revoke(api: &ApiClient, id: Uuid) -> Result<()> {
    api.delete(Service::Creators, &[GROUP, &id.to_string()]).send_empty().await
}
