//! The lookups of a save that need the server or a file before the merge: tier names to tier IDs,
//! a collection title to its ID, and the version of the `cdl publish` result file.
//!
//! The publish result is the JSON document that `cdl -o json publish` prints. A pipeline keeps it
//! in a file (`> publish.json`) and names that file with `--publish-result` (or
//! `CDL_PUBLISH_RESULT`); `package="last"` and `package: last` then mean its version. A file is the
//! handover because the two commands run as separate processes, often in separate jobs that pass
//! the file on as an artifact.

use std::path::Path;

use serde::Deserialize;
use uuid::Uuid;

use cdl_api::creator::authoring_contract;
use cdl_api::creator::rich_text::{DownloadCard, MarkerNeeds, Tier};
use cdl_core::{CliError, Result};

use super::PostFields;
use crate::context::Context;

/// What the options named and the server or the result file resolved.
#[derive(Debug, Default)]
pub(super) struct Lookups {
    /// The tiers of the community; empty when nothing named a tier.
    pub(super) tiers: Vec<Tier>,
    /// The IDs of `--tier`.
    pub(super) tier_ids: Option<Vec<String>>,
    /// The ID of `--collection`.
    pub(super) collection: Option<Uuid>,
    /// The version of the publish result.
    pub(super) latest: Option<DownloadCard>,
}

/// The fields of the publish result that a post reads.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PublishResult {
    state: String,
    #[serde(default)]
    creation_id: Option<Uuid>,
    variant_id: Uuid,
    #[serde(default)]
    package_id: Option<Uuid>,
}

/// Reads the version of a publish result file.
pub(super) async fn read_publish_result(path: &Path) -> Result<DownloadCard> {
    let text = tokio::fs::read_to_string(path).await.map_err(|error| {
        CliError::Input(format!("cannot read the publish result {}: {error}", path.display()))
    })?;
    latest_version(&text).map_err(|problem| {
        CliError::Input(format!("the publish result {}: {problem}", path.display()))
    })
}

/// The version of a publish result, or why it names none.
fn latest_version(text: &str) -> std::result::Result<DownloadCard, String> {
    let result: PublishResult = serde_json::from_str(text)
        .map_err(|error| format!("is not the JSON of `cdl -o json publish` ({error})"))?;
    let Some(creation) = result.creation_id else {
        return Err("has no creationId; write it with this version of cdl".to_owned());
    };
    let Some(package) = result.package_id else {
        return Err(format!(
            "names no live version (state {}): the version waits for Publish in the Studio, or \
             the publish ran with --no-wait",
            result.state
        ));
    };
    Ok(DownloadCard { creation, variant: Some(result.variant_id), package: Some(package) })
}

/// Resolves what `fields` and the markers of the body name. `community` is the community that
/// the post belongs to after the save.
pub(super) async fn lookups(
    context: &Context,
    community: Option<Uuid>,
    fields: &PostFields,
    needs: MarkerNeeds,
) -> Result<Lookups> {
    let mut lookups = Lookups::default();
    let needs_community = needs.tiers || !fields.tiers.is_empty() || fields.collection.is_some();
    let community = match community {
        Some(community) => community,
        None if needs_community => {
            return Err(CliError::Input(
                "tiers and collections belong to a community; the post has none (--community)"
                    .to_owned(),
            ));
        }
        None => Uuid::nil(),
    };
    if needs.tiers || !fields.tiers.is_empty() {
        lookups.tiers = authoring_contract::community_tiers(context.api(), community)
            .await?
            .into_iter()
            .map(|tier| Tier { id: tier.id, title: tier.title })
            .collect();
    }
    if !fields.tiers.is_empty() {
        lookups.tier_ids = Some(tier_ids(&fields.tiers, &lookups.tiers)?);
    }
    if let Some(name) = &fields.collection {
        let collections =
            authoring_contract::community_collections(context.api(), community).await?;
        lookups.collection = Some(collection_id(name, &collections)?);
    }
    if needs.latest_package {
        let Some(path) = &fields.publish_result else {
            return Err(CliError::Input(
                "package=\"last\" needs the result file of `cdl -o json publish` \
                 (--publish-result or CDL_PUBLISH_RESULT)"
                    .to_owned(),
            ));
        };
        lookups.latest = Some(read_publish_result(path).await?);
    }
    Ok(lookups)
}

/// The tier IDs of tier titles or IDs; an unknown name lists the tiers of the community.
pub(super) fn tier_ids(names: &[String], tiers: &[Tier]) -> Result<Vec<String>> {
    let mut ids = Vec::with_capacity(names.len());
    for name in names {
        let Some(tier) = Tier::find(tiers, name) else {
            let valid = if tiers.is_empty() {
                "the community offers no tiers".to_owned()
            } else {
                let titles: Vec<&str> = tiers.iter().map(|tier| tier.title.as_str()).collect();
                format!("the tiers of the community are: {}", titles.join(", "))
            };
            return Err(CliError::Input(format!("the tier \"{name}\" is unknown; {valid}")));
        };
        if !ids.contains(&tier.id) {
            ids.push(tier.id.clone());
        }
    }
    Ok(ids)
}

/// The collection that `name` names: a collection ID, else a title in any case.
fn collection_id(
    name: &str,
    collections: &[authoring_contract::CommunityCollection],
) -> Result<Uuid> {
    let name = name.trim();
    let by_id = Uuid::parse_str(name)
        .ok()
        .and_then(|id| collections.iter().find(|collection| collection.id == id));
    let found = by_id.or_else(|| {
        collections.iter().find(|collection| collection.title.trim().eq_ignore_ascii_case(name))
    });
    if let Some(collection) = found {
        return Ok(collection.id);
    }
    let valid = if collections.is_empty() {
        "the community has no collections; create one in the Studio".to_owned()
    } else {
        let titles: Vec<&str> =
            collections.iter().map(|collection| collection.title.as_str()).collect();
        format!("the collections of the community are: {}", titles.join(", "))
    };
    Err(CliError::Input(format!("the collection \"{name}\" is unknown; {valid}")))
}

#[cfg(test)]
mod tests {
    use cdl_api::creator::authoring_contract::CommunityCollection;
    use cdl_api::creator::rich_text::Tier;
    use uuid::Uuid;

    use super::{collection_id, latest_version, tier_ids};

    fn tiers() -> Vec<Tier> {
        vec![
            Tier { id: "101".to_owned(), title: "Builder".to_owned() },
            Tier { id: "102".to_owned(), title: "Studio".to_owned() },
        ]
    }

    #[test]
    fn tiers_resolve_by_title_in_any_case_or_by_id_without_repeats() {
        let names = ["builder", "102", "Builder"].map(str::to_owned);
        assert_eq!(tier_ids(&names, &tiers()).unwrap(), ["101", "102"]);
    }

    #[test]
    fn an_unknown_tier_lists_the_tiers_of_the_community() {
        let error = tier_ids(&["Gold".to_owned()], &tiers()).unwrap_err().to_string();
        assert_eq!(
            error,
            "the tier \"Gold\" is unknown; the tiers of the community are: Builder, Studio"
        );
    }

    #[test]
    fn a_collection_resolves_by_id_or_by_title() {
        let collections =
            vec![CommunityCollection { id: Uuid::from_u128(7), title: "Release notes".to_owned() }];
        assert_eq!(collection_id(" release NOTES ", &collections).unwrap(), Uuid::from_u128(7));
        let id = Uuid::from_u128(7).to_string();
        assert_eq!(collection_id(&id, &collections).unwrap(), Uuid::from_u128(7));
        let error = collection_id("Devlogs", &collections).unwrap_err().to_string();
        assert!(error.contains("are: Release notes"), "{error}");
    }

    #[test]
    fn the_publish_result_names_its_live_version() {
        let text = r#"{"state":"handedOff","planId":"00000000-0000-0000-0000-000000000009",
            "creationId":"00000000-0000-0000-0000-000000000001",
            "variantId":"00000000-0000-0000-0000-000000000002",
            "packageId":"00000000-0000-0000-0000-000000000003","version":4}"#;
        let card = latest_version(text).unwrap();
        assert_eq!(card.creation, Uuid::from_u128(1));
        assert_eq!(card.variant, Some(Uuid::from_u128(2)));
        assert_eq!(card.package, Some(Uuid::from_u128(3)));
    }

    #[test]
    fn a_publish_that_waits_for_the_studio_names_no_version() {
        let text = r#"{"state":"uploaded","creationId":"00000000-0000-0000-0000-000000000001",
            "variantId":"00000000-0000-0000-0000-000000000002","packageId":null,"version":5}"#;
        let error = latest_version(text).unwrap_err();
        assert!(error.starts_with("names no live version (state uploaded)"), "{error}");
    }
}
