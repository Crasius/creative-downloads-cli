//! `cdl access tiers` and `cdl access sources`: the parts of access setup that read the linked
//! membership providers.
//!
//! The backend stores a display snapshot (name, price) with every source and tier, so these
//! commands look each reference up in the live provider listing and refuse an unknown one instead
//! of storing a bare ID.

use std::collections::HashMap;

use serde::Serialize;
use uuid::Uuid;

use cdl_api::content::access::{
    DownloadAccess, MembershipSource, SourceRef, TierRef, VariantAccessTierRequest,
    is_members_refusal,
};
use cdl_api::content::creations::{self, CreationChange};
use cdl_api::content::membership::{self, AccessTier, MembershipSourceInfo};
use cdl_api::content::variants;
use cdl_core::{CliError, Result};

use super::with_hint;
use crate::context::Context;
use crate::output::Human;

#[derive(Debug, clap::Subcommand)]
pub enum TiersCommand {
    /// List the sources and tiers of your linked providers, with the reference for `tiers set`.
    List {
        /// Only this provider, for example `patreon`.
        #[arg(long)]
        provider: Option<String>,
    },
    /// Replace the tiers that open a variant.
    Set {
        /// The variant ID.
        variant: Uuid,
        /// A tier as <provider>:<sourceId>:<tierId>; repeat for more.
        #[arg(long = "tier", required = true, value_name = "PROVIDER:SOURCE:TIER", value_parser = TierRef::parse)]
        tiers: Vec<TierRef>,
    },
    /// Remove every required tier of a variant.
    Clear {
        /// The variant ID.
        variant: Uuid,
    },
}

#[derive(Debug, clap::Subcommand)]
pub enum SourcesCommand {
    /// Replace the membership sources of a creation. Tiers of a dropped source are removed.
    Set {
        /// The creation ID.
        creation: Uuid,
        /// A source as <provider>:<sourceId>; repeat for more.
        #[arg(long = "source", required = true, value_name = "PROVIDER:SOURCE", value_parser = SourceRef::parse)]
        sources: Vec<SourceRef>,
    },
    /// Remove every membership source of a creation, and with them every variant tier.
    Clear {
        /// The creation ID.
        creation: Uuid,
    },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProviderTiers {
    provider_key: String,
    account_name: Option<String>,
    sources: Vec<SourceTiers>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SourceTiers {
    #[serde(flatten)]
    source: MembershipSourceInfo,
    tiers: Vec<AccessTier>,
}

pub async fn run_tiers(command: TiersCommand, context: &Context) -> Result<()> {
    match command {
        TiersCommand::List { provider } => list_tiers(provider.as_deref(), context).await,
        TiersCommand::Set { variant, tiers } => set_tiers(variant, &tiers, context).await,
        TiersCommand::Clear { variant } => {
            match variants::set_access_tiers(context.api(), variant, &[]).await {
                Ok(_) => {}
                Err(CliError::Api(failure)) if is_members_refusal(&failure) => {
                    return Err(with_hint(
                        *failure,
                        &format!(
                            "Set another level first with 'cdl access set {variant} <level>'."
                        ),
                    ));
                }
                Err(error) => return Err(error),
            }
            context.output.status("The variant requires no tier now.");
            Ok(())
        }
    }
}

pub async fn run_sources(command: SourcesCommand, context: &Context) -> Result<()> {
    match command {
        SourcesCommand::Set { creation, sources } => set_sources(creation, &sources, context).await,
        SourcesCommand::Clear { creation } => {
            let clear = [CreationChange::MembershipSources(Vec::new())];
            creations::change(context.api(), creation, &clear).await?;
            context.output.status("The creation names no membership source now.");
            Ok(())
        }
    }
}

async fn list_tiers(provider: Option<&str>, context: &Context) -> Result<()> {
    let api = context.api();
    let mut providers = Vec::new();
    for link in membership::links(api).await? {
        if provider.is_some_and(|wanted| !wanted.eq_ignore_ascii_case(&link.provider_key)) {
            continue;
        }
        if !link.has_creator_access {
            context.output.warn(format!(
                "{} is linked without creator access; link it again in the Studio",
                link.provider_key
            ));
            continue;
        }
        let mut sources = Vec::new();
        for source in membership::sources(api, &link.provider_key).await? {
            let tiers = membership::tiers(api, &link.provider_key, &source.id).await?;
            sources.push(SourceTiers { source, tiers });
        }
        providers.push(ProviderTiers {
            provider_key: link.provider_key,
            account_name: link.account_name,
            sources,
        });
    }
    context.output.emit(&providers, |providers| Human::Table {
        headers: vec!["Reference", "Source", "Tier", "Price"],
        rows: providers
            .iter()
            .flat_map(|provider| {
                provider.sources.iter().flat_map(move |source| {
                    source.tiers.iter().map(move |tier| {
                        vec![
                            TierRef::new(&provider.provider_key, &source.source.id, &tier.id)
                                .to_string(),
                            source.source.name.clone(),
                            tier.title.clone(),
                            price(tier.amount_cents, tier.currency_code.as_deref()),
                        ]
                    })
                })
            })
            .collect(),
    })
}

async fn set_tiers(variant: Uuid, refs: &[TierRef], context: &Context) -> Result<()> {
    let api = context.api();
    let current = variants::get(api, variant).await?;
    let creation = creations::get(api, current.creation_id).await?;
    let mut listings: HashMap<SourceRef, Vec<AccessTier>> = HashMap::new();
    let mut tiers = Vec::with_capacity(refs.len());
    for reference in refs {
        let Some(source) = creation.membership_sources.iter().find(|source| {
            reference.source.names(&source.provider_key, &source.external_community_id)
        }) else {
            return Err(CliError::Input(format!(
                "the creation does not name the source {}; add it with 'cdl access sources set'",
                reference.source
            )));
        };
        if !listings.contains_key(&reference.source) {
            let listing =
                membership::tiers(api, &source.provider_key, &source.external_community_id).await?;
            listings.insert(reference.source.clone(), listing);
        }
        let tier = listings
            .get(&reference.source)
            .and_then(|listing| listing.iter().find(|tier| tier.id == reference.tier_id))
            .ok_or_else(|| {
                CliError::Input(format!("{reference} is not a tier; see 'cdl access tiers list'"))
            })?;
        tiers.push(VariantAccessTierRequest {
            provider_key: source.provider_key.clone(),
            external_community_id: source.external_community_id.clone(),
            external_tier_id: tier.id.clone(),
            display_title: tier.title.clone(),
            amount_cents: tier.amount_cents,
            currency_code: tier.currency_code.clone(),
        });
    }
    let stored = variants::set_access_tiers(api, variant, &tiers).await?;
    if current.download_access != DownloadAccess::Members {
        context.output.warn(format!(
            "tiers apply only at the members level; set it with 'cdl access set {variant} members'"
        ));
    }
    context.output.emit(&stored, |stored| {
        Human::Text(format!(
            "The variant '{}' requires {} tier(s) now.",
            current.display_name,
            stored.len()
        ))
    })
}

async fn set_sources(creation: Uuid, refs: &[SourceRef], context: &Context) -> Result<()> {
    let api = context.api();
    let links = membership::links(api).await?;
    let mut listings: HashMap<String, Vec<MembershipSourceInfo>> = HashMap::new();
    let mut sources = Vec::with_capacity(refs.len());
    for reference in refs {
        let link = links
            .iter()
            .find(|link| link.provider_key.eq_ignore_ascii_case(&reference.provider))
            .ok_or_else(|| {
                CliError::Input(format!(
                    "{} is not linked; link it in the Studio first",
                    reference.provider
                ))
            })?;
        if !listings.contains_key(&link.provider_key) {
            let listing = membership::sources(api, &link.provider_key).await?;
            listings.insert(link.provider_key.clone(), listing);
        }
        let info = listings
            .get(&link.provider_key)
            .and_then(|listing| listing.iter().find(|info| info.id == reference.source_id))
            .ok_or_else(|| {
                CliError::Input(format!("{reference} is not a source; see 'cdl access tiers list'"))
            })?;
        sources.push(MembershipSource {
            provider_key: link.provider_key.clone(),
            external_community_id: info.id.clone(),
            community_display_name: Some(info.name.clone()),
            community_url: info.url.clone(),
        });
    }
    creations::change(api, creation, &[CreationChange::MembershipSources(sources.clone())]).await?;
    context.output.emit(&sources, |sources| {
        Human::Text(format!("The creation names {} membership source(s) now.", sources.len()))
    })
}

fn price(amount_cents: Option<i32>, currency: Option<&str>) -> String {
    let Some(cents) = amount_cents else {
        return "-".to_owned();
    };
    let sign = if cents < 0 { "-" } else { "" };
    let cents = cents.unsigned_abs();
    format!("{sign}{}.{:02} {}", cents / 100, cents % 100, currency.unwrap_or(""))
        .trim_end()
        .to_owned()
}

#[cfg(test)]
mod tests {
    #[test]
    fn formats_minor_units_as_a_price() {
        assert_eq!(super::price(Some(500), Some("USD")), "5.00 USD");
        assert_eq!(super::price(Some(1999), None), "19.99");
        assert_eq!(super::price(None, Some("EUR")), "-");
    }
}
