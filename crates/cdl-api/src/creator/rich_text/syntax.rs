//! How single Markdown tokens map to the schema: heading levels, link addresses and the marker
//! comments of the post-only blocks.

#![warn(clippy::string_slice, clippy::indexing_slicing)]

use pulldown_cmark::{Event, HeadingLevel, LinkType, Parser, Tag, TagEnd};

use super::{DOWNLOAD_MARKER, MAX_HEADING_LEVEL, PAYWALL_MARKER};

/// A marker line of a post-only block, with its attributes:
///
/// - `<!-- paywall -->` and `<!-- paywall tiers="Builder, Studio" -->`: a paywall, optionally only
///   for members of the named tiers (tier titles or tier IDs).
/// - `<!-- download -->` and `<!-- download package="last" -->`: the download card of the linked
///   creation, or of the version that `cdl publish` made last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Marker {
    Paywall { tiers: Vec<String> },
    Download { latest: bool },
}

/// The value of `package` that names the version of the publish result.
pub(super) const LATEST_PACKAGE: &str = "last";

impl Marker {
    /// `None` when the comment is no marker; an error names what is wrong with a marker.
    pub(super) fn parse(html: &str) -> Option<Result<Self, String>> {
        let inner = comment_body(html.trim())?.trim();
        let (keyword, rest) = inner.split_once(char::is_whitespace).unwrap_or((inner, ""));
        let marker = match keyword.to_ascii_lowercase().as_str() {
            "paywall" => attributes(rest).and_then(|pairs| paywall(&pairs)),
            "download" => attributes(rest).and_then(|pairs| download(&pairs)),
            _ => return None,
        };
        Some(marker)
    }

    pub(super) fn text(&self) -> &'static str {
        match self {
            Self::Paywall { .. } => PAYWALL_MARKER,
            Self::Download { .. } => DOWNLOAD_MARKER,
        }
    }
}

fn paywall(pairs: &[(String, String)]) -> Result<Marker, String> {
    let mut tiers = Vec::new();
    for (name, value) in pairs {
        if name != "tiers" {
            return Err(format!(
                "the paywall marker takes only tiers=\"...\", as in <!-- paywall                  tiers=\"Builder, Studio\" -->, not {name}"
            ));
        }
        tiers.extend(
            value.split(',').map(str::trim).filter(|tier| !tier.is_empty()).map(str::to_owned),
        );
        if tiers.is_empty() {
            return Err("tiers=\"\" names no tier; leave the attribute out to gate the zone for                         every member"
                .to_owned());
        }
    }
    Ok(Marker::Paywall { tiers })
}

fn download(pairs: &[(String, String)]) -> Result<Marker, String> {
    let mut latest = false;
    for (name, value) in pairs {
        if name != "package" || value.trim() != LATEST_PACKAGE {
            return Err(format!(
                "the download marker takes only package=\"{LATEST_PACKAGE}\", the version that                  `cdl publish` made, not {name}=\"{value}\""
            ));
        }
        latest = true;
    }
    Ok(Marker::Download { latest })
}

/// The `name="value"` pairs of a marker, in order.
fn attributes(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut pairs = Vec::new();
    let mut rest = text.trim();
    while !rest.is_empty() {
        let Some((name, after)) = rest.split_once('=') else {
            return Err(format!("\"{rest}\" is no attribute; write name=\"value\""));
        };
        let name = name.trim();
        let Some(quoted) = after.trim_start().strip_prefix('"') else {
            return Err(format!("the value of {name} goes in double quotes, as in {name}=\"...\""));
        };
        let Some((value, after)) = quoted.split_once('"') else {
            return Err(format!("the value of {name} has no closing double quote"));
        };
        pairs.push((name.to_ascii_lowercase(), value.to_owned()));
        rest = after.trim_start();
    }
    Ok(pairs)
}

/// What the markers of a post body need from the server before the conversion.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MarkerNeeds {
    /// A paywall line names tiers, so the tiers of the community must be read.
    pub tiers: bool,
    /// A download line names `package="last"`, so the publish result must be read.
    pub latest_package: bool,
}

/// Scans the marker lines of a post body; a malformed marker is left to the conversion.
pub fn marker_needs(source: &str) -> MarkerNeeds {
    let mut needs = MarkerNeeds::default();
    let mut html_block: Option<String> = None;
    for event in Parser::new(source) {
        match event {
            Event::Start(Tag::HtmlBlock) => html_block = Some(String::new()),
            Event::Html(html) => {
                if let Some(buffer) = &mut html_block {
                    buffer.push_str(&html);
                }
            }
            Event::End(TagEnd::HtmlBlock) => {
                match html_block.take().as_deref().and_then(Marker::parse) {
                    Some(Ok(Marker::Paywall { tiers })) => needs.tiers |= !tiers.is_empty(),
                    Some(Ok(Marker::Download { latest })) => needs.latest_package |= latest,
                    Some(Err(_)) | None => {}
                }
            }
            _ => {}
        }
    }
    needs
}

pub(super) fn comment_body(html: &str) -> Option<&str> {
    html.strip_prefix("<!--")?.strip_suffix("-->")
}

pub(super) fn is_comment(html: &str) -> bool {
    comment_body(html.trim()).is_some()
}

pub(super) fn heading_level(level: HeadingLevel) -> u8 {
    let level = match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    };
    level.min(MAX_HEADING_LEVEL)
}

/// The address that the reader renders as a link, or `None` when it would show plain text. The
/// rule mirrors the reader's allow-list: site paths, `#anchors`, http, https and mailto.
pub(super) fn link_href(link_type: LinkType, destination: &str) -> Option<String> {
    if link_type == LinkType::Email {
        return Some(format!("mailto:{destination}"));
    }
    let normalized = destination.replace('\\', "/");
    if normalized.starts_with("//") {
        return None;
    }
    if normalized.starts_with('/') || normalized.starts_with('#') {
        return Some(destination.to_owned());
    }
    let url = url::Url::parse(destination).ok()?;
    matches!(url.scheme(), "http" | "https" | "mailto").then(|| destination.to_owned())
}
