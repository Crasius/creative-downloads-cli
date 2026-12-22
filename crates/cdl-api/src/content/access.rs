//! Who may download a variant.
//!
//! Each variant has its own [`DownloadAccess`] level, so two variants of one creation can open for
//! different people. At `Members` the creation names its membership sources (one community on one
//! provider each), and the variant names the tiers of those sources that open it. The backend
//! refuses a tier whose source the creation does not name, and it drops the tiers of a source that
//! the creation stops naming. It also refuses the `Members` level while the variant has no tier of
//! a named source, and an empty tier list while the variant is at `Members`.
//!
//! [`SourceRef`] and [`TierRef`] are the `provider:community[:tier]` references that commands take
//! on the command line. Their `Display` writes the form that their `parse` reads. Commands print a
//! reference only through it.

#![warn(clippy::string_slice, clippy::indexing_slicing)]

use std::fmt;

use cdl_core::{ApiFailure, CliError, Result};
use serde::{Deserialize, Serialize};

/// The reason token of the `Members` refusals.
pub const MEMBERS_NEED_TIER: &str = "members-need-tier";

/// The access level of a variant, as the camelCase token that the Content service writes
/// (`"linkOnly"`). The service reads any case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DownloadAccess {
    /// Only the owner.
    Private,
    /// Anyone with the link, without signing in. The product lists the download nowhere.
    LinkOnly,
    /// Everyone, without signing in.
    Public,
    /// Members who hold a required tier of the variant.
    Members,
    /// A level that this version of the tool does not know.
    #[serde(other)]
    Unknown,
}

/// Whether the backend refused a `Members` level or an empty tier list because the variant has no
/// tier of a named source: a 400 with the reason [`MEMBERS_NEED_TIER`].
pub fn is_members_refusal(failure: &ApiFailure) -> bool {
    failure.status == 400 && failure.reason.as_deref() == Some(MEMBERS_NEED_TIER)
}

impl fmt::Display for DownloadAccess {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Private => "private",
            Self::LinkOnly => "link-only",
            Self::Public => "public",
            Self::Members => "members",
            Self::Unknown => "unknown",
        })
    }
}

/// One community on one provider that gates a creation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MembershipSource {
    pub provider_key: String,
    pub external_community_id: String,
    #[serde(default)]
    pub community_display_name: Option<String>,
    #[serde(default)]
    pub community_url: Option<String>,
}

/// A tier that a variant requires, as the server stores it, with a display snapshot taken when it
/// was chosen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VariantAccessTier {
    pub provider_key: String,
    pub external_community_id: String,
    pub external_tier_id: String,
    #[serde(default)]
    pub display_title: Option<String>,
    #[serde(default)]
    pub amount_cents: Option<i32>,
    #[serde(default)]
    pub currency_code: Option<String>,
    /// The name of the tier that the creator and the visitor read. The server sets it, also for a
    /// tier without a title.
    pub label: String,
}

/// One tier of the body of [`super::variants::set_access_tiers`]. The body has no label, because
/// the server sets the label of a stored tier.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VariantAccessTierRequest {
    pub provider_key: String,
    pub external_community_id: String,
    pub external_tier_id: String,
    pub display_title: String,
    pub amount_cents: Option<i32>,
    pub currency_code: Option<String>,
}

/// A `provider:community` reference to a membership source.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SourceRef {
    pub provider: String,
    pub source_id: String,
}

/// A `provider:community:tier` reference to one tier of a membership source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TierRef {
    pub source: SourceRef,
    pub tier_id: String,
}

impl SourceRef {
    pub fn parse(text: &str) -> Result<Self> {
        let mut parts = text.split(':');
        match (parts.next(), parts.next(), parts.next()) {
            (Some(provider), Some(source_id), None) => Self::from_parts(provider, source_id),
            _ => Err(CliError::Input(format!(
                "'{text}' is not a source; write it as <provider>:<sourceId>, for example patreon:12345"
            ))),
        }
    }

    /// The reference of a source that the server or a provider listing names. It does not do the
    /// checks of [`Self::parse`], because these IDs do not come from the command line.
    pub fn new(provider: &str, source_id: &str) -> Self {
        Self { provider: provider.to_owned(), source_id: source_id.to_owned() }
    }

    fn from_parts(provider: &str, source_id: &str) -> Result<Self> {
        let provider = provider.trim();
        let source_id = source_id.trim();
        if provider.is_empty() || source_id.is_empty() {
            return Err(CliError::Input(
                "a source needs a provider and a source ID, for example patreon:12345".to_owned(),
            ));
        }
        Ok(Self::new(provider, source_id))
    }

    /// Whether `source` is the community that this reference names. Provider keys compare without
    /// case, as the Studio compares them.
    pub fn names(&self, provider_key: &str, community_id: &str) -> bool {
        self.provider.eq_ignore_ascii_case(provider_key) && self.source_id == community_id
    }
}

impl TierRef {
    pub fn parse(text: &str) -> Result<Self> {
        let mut parts = text.split(':');
        match (parts.next(), parts.next(), parts.next(), parts.next()) {
            (Some(provider), Some(source_id), Some(tier_id), None)
                if !tier_id.trim().is_empty() =>
            {
                Ok(Self {
                    source: SourceRef::from_parts(provider, source_id)?,
                    tier_id: tier_id.trim().to_owned(),
                })
            }
            _ => Err(CliError::Input(format!(
                "'{text}' is not a tier; write it as <provider>:<sourceId>:<tierId>, \
                 see 'cdl access tiers list'"
            ))),
        }
    }

    /// The reference of a tier that the server or a provider listing names. It does not do the
    /// checks of [`Self::parse`], because these IDs do not come from the command line.
    pub fn new(provider: &str, source_id: &str, tier_id: &str) -> Self {
        Self { source: SourceRef::new(provider, source_id), tier_id: tier_id.to_owned() }
    }
}

impl fmt::Display for SourceRef {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}:{}", self.provider, self.source_id)
    }
}

impl fmt::Display for TierRef {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}:{}", self.source, self.tier_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes_the_camel_case_level_tokens_and_keeps_unknown_ones() {
        let levels: Vec<DownloadAccess> =
            serde_json::from_str(r#"["private","linkOnly","public","members","invited"]"#).unwrap();
        assert_eq!(
            levels,
            [
                DownloadAccess::Private,
                DownloadAccess::LinkOnly,
                DownloadAccess::Public,
                DownloadAccess::Members,
                DownloadAccess::Unknown
            ]
        );
        let written = serde_json::to_string(&levels[..4]).unwrap();
        assert_eq!(written, r#"["private","linkOnly","public","members"]"#);
    }

    #[test]
    fn knows_the_members_refusal_only_by_its_reason() {
        let failure = |reason: Option<&str>, status: u16| ApiFailure {
            status,
            method: "PUT".to_owned(),
            path: "/content/v1/variants/1/access".to_owned(),
            detail: String::new(),
            reason: reason.map(str::to_owned),
            extensions: serde_json::Map::new(),
        };
        assert!(is_members_refusal(&failure(Some(MEMBERS_NEED_TIER), 400)));
        assert!(!is_members_refusal(&failure(None, 400)));
        assert!(!is_members_refusal(&failure(Some("unknown-level"), 400)));
        assert!(!is_members_refusal(&failure(Some(MEMBERS_NEED_TIER), 404)));
    }

    #[test]
    fn parses_source_and_tier_references() {
        let tier = TierRef::parse("patreon: 123 :456").unwrap();
        assert_eq!(tier.source.provider, "patreon");
        assert_eq!(tier.source.source_id, "123");
        assert_eq!(tier.tier_id, "456");
        assert_eq!(tier.to_string(), "patreon:123:456");
        assert_eq!(SourceRef::parse("patreon:123").unwrap().to_string(), "patreon:123");
    }

    #[test]
    fn refuses_incomplete_references() {
        for text in ["patreon", "patreon:", ":123", "patreon:123:456"] {
            assert!(SourceRef::parse(text).is_err(), "{text}");
        }
        for text in ["patreon:123", "patreon:123:", "patreon::456", "a:b:c:d"] {
            assert!(TierRef::parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn matches_provider_keys_without_case() {
        let source = SourceRef::parse("Patreon:123").unwrap();
        assert!(source.names("patreon", "123"));
        assert!(!source.names("patreon", "1234"));
    }
}
