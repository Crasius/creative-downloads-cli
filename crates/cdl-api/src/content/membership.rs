//! The membership providers (for example Patreon) that the creator linked, their sources
//! (communities) and the tiers of each source.
//!
//! These calls go to the Creator service, but they live here because they feed the access commands
//! of the Content service: a creation names sources, a variant names tiers (see [`super::access`]).
//! Sources and tiers are read from the provider live; a provider linked without creator access
//! answers 409, an unlinked one 404.

use cdl_core::{ApiClient, CliError, Result, Service};
use serde::{Deserialize, Serialize};

const MEMBERSHIPS: &str = "memberships";

/// A linked provider account.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MembershipLink {
    pub provider_key: String,
    #[serde(default)]
    pub account_name: Option<String>,
    /// Whether the link may read the creator's own communities and tiers.
    #[serde(default)]
    pub has_creator_access: bool,
}

/// A community of the creator on one provider.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MembershipSourceInfo {
    /// The ID that a creation stores as `externalCommunityId`.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub image_url: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
}

/// A paid tier of a source.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccessTier {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub amount_cents: Option<i32>,
    #[serde(default)]
    pub currency_code: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Availability {
    enabled: bool,
}

/// The linked providers. A server without a configured provider has no link routes and answers
/// 404; the error then says so instead of naming a missing route.
pub async fn links(api: &ApiClient) -> Result<Vec<MembershipLink>> {
    match api.get(Service::Creators, &[MEMBERSHIPS, "links"]).send_json().await {
        Err(CliError::Api(mut failure)) if failure.status == 404 && !is_available(api).await? => {
            failure.detail =
                String::from("this server has no membership provider (for example Patreon) set up");
            Err(CliError::Api(failure))
        }
        other => other,
    }
}

async fn is_available(api: &ApiClient) -> Result<bool> {
    let availability: Availability =
        api.get(Service::Creators, &[MEMBERSHIPS, "availability"]).send_json().await?;
    Ok(availability.enabled)
}

pub async fn sources(api: &ApiClient, provider: &str) -> Result<Vec<MembershipSourceInfo>> {
    api.get(Service::Creators, &[MEMBERSHIPS, provider, "sources"]).send_json().await
}

pub async fn tiers(api: &ApiClient, provider: &str, source: &str) -> Result<Vec<AccessTier>> {
    api.get(Service::Creators, &[MEMBERSHIPS, provider, "sources", source, "tiers"])
        .send_json()
        .await
}
