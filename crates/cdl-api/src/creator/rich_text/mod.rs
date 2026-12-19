//! Rich text: the ProseMirror-style JSON documents of post bodies, the `about` pages of a
//! publisher and a community, and package release notes.
//!
//! The backend stores a document as a JSON string and checks its structure: a `doc` root, known
//! node and mark types (see [`node`] and [`mark`]), and size limits. The web editor adds rules
//! of its own that the CLI must respect too, or the editor cannot open what the CLI wrote: headings
//! have the levels 1 to 3 only, a list item starts with a paragraph, a text node is never empty,
//! and the `code` mark excludes all other marks.
//!
//! Authors write Markdown. [`markdown_to_document`] converts `CommonMark` to the base schema;
//! [`markdown_to_post_body`] adds the two post-only blocks, which the author places with a marker
//! line of its own (an HTML comment, so the Markdown file still previews cleanly elsewhere):
//!
//! - [`PAYWALL_MARKER`]: everything below it, up to the next paywall line, is a zone for members
//!   only. `<!-- paywall tiers="Builder, Studio" -->` opens the zone only for those tiers; the
//!   names are tier titles or tier IDs of [`PostBlocks::tiers`].
//! - [`DOWNLOAD_MARKER`]: the download card of the creation that the post links.
//!   `<!-- download package="last" -->` is the card of [`PostBlocks::latest`], the version that
//!   `cdl publish` made last.
//!
//! [`marker_needs`] tells before the conversion whether the markers need the tiers or the publish
//! result, so a body without such markers asks the server for nothing.
//!
//! Images become `figure` and `gallery` blocks, a `<!-- video ... -->` comment becomes a `video`
//! block, and a paragraph that is only a web address becomes an `embed` card (the rules are in
//! `media.rs`). The files must be uploaded first: [`media_references`] lists the local files, and
//! the conversion takes their asset IDs as [`MediaIds`].
//!
//! Markdown that the schema cannot hold keeps its text: raw HTML stays as literal text,
//! `~~strike~~` keeps its tildes, and a link whose address the reader would not render (anything
//! but a site path, `#anchor`, http, https or mailto) loses the link. Nothing produces a node that
//! the server or the editor would refuse.
//!
//! [`document_to_markdown`] goes the other way, for `cdl post show --body`, so a body can be
//! edited as a file and saved again without losing a block, also one that the web editor made.

mod comment_block;
mod export;
mod limits;
mod markdown;
mod media;
mod schema;
mod syntax;

#[cfg(test)]
mod marker_tests;
#[cfg(test)]
mod media_tests;
#[cfg(test)]
mod rich_text_tests;
#[cfg(test)]
mod schema_check;

use serde_json::{Value, json};
use uuid::Uuid;

use cdl_core::Result;

pub use export::document_to_markdown;
pub use media::{MediaIds, MediaReference, media_references};
pub use schema::check_post_body;
pub use syntax::{MarkerNeeds, marker_needs};

/// The body schema version that the backend stamps on every document it stores.
pub const SCHEMA_VERSION: u32 = 2;

/// The marker line of the paywall in a post body.
pub const PAYWALL_MARKER: &str = "<!-- paywall -->";

/// The marker line of the download card in a post body.
pub const DOWNLOAD_MARKER: &str = "<!-- download -->";

/// Node type names of the schema.
pub mod node {
    pub const DOC: &str = "doc";
    pub const PARAGRAPH: &str = "paragraph";
    pub const HEADING: &str = "heading";
    pub const BULLET_LIST: &str = "bulletList";
    pub const ORDERED_LIST: &str = "orderedList";
    pub const LIST_ITEM: &str = "listItem";
    pub const BLOCKQUOTE: &str = "blockquote";
    pub const HORIZONTAL_RULE: &str = "horizontalRule";
    pub const TEXT: &str = "text";
    pub const HARD_BREAK: &str = "hardBreak";
    pub const CODE_BLOCK: &str = "codeBlock";
    pub const FIGURE: &str = "figure";
    pub const GALLERY: &str = "gallery";
    pub const EMBED: &str = "embed";
    pub const VIDEO: &str = "video";
    /// Post only, top level only.
    pub const PAYWALL: &str = "paywall";
    /// Post only, top level only; needs the `projectId` attribute (the creation ID).
    pub const PACKAGE_DOWNLOAD: &str = "packageDownload";
}

/// Mark type names of the schema.
pub mod mark {
    pub const BOLD: &str = "bold";
    pub const ITALIC: &str = "italic";
    pub const CODE: &str = "code";
    pub const LINK: &str = "link";
}

/// The highest heading level that the editor offers; deeper Markdown headings map to it.
pub const MAX_HEADING_LEVEL: u8 = 3;

/// The creation that a download card links. A variant without a package shows the variant's
/// current package; the backend checks that the IDs belong together when the post is saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadCard {
    pub creation: Uuid,
    pub variant: Option<Uuid>,
    pub package: Option<Uuid>,
}

impl DownloadCard {
    fn to_node(self) -> Value {
        let mut attrs = serde_json::Map::new();
        attrs.insert("projectId".to_owned(), Value::String(self.creation.to_string()));
        if let Some(variant) = self.variant {
            attrs.insert("variantId".to_owned(), Value::String(variant.to_string()));
        }
        if let Some(package) = self.package {
            attrs.insert("packageId".to_owned(), Value::String(package.to_string()));
        }
        json!({ "type": node::PACKAGE_DOWNLOAD, "attrs": attrs })
    }
}

/// A tier that a paywall line can name, by its title or its ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tier {
    pub id: String,
    pub title: String,
}

/// What the post-only blocks of a body draw on.
#[derive(Debug, Clone, Copy, Default)]
pub struct PostBlocks<'a> {
    /// The card of the linked creation: placed by a download line, or at the end of the body.
    pub card: Option<DownloadCard>,
    /// The card of `<!-- download package="last" -->`.
    pub latest: Option<DownloadCard>,
    /// The tiers that paywall lines can name.
    pub tiers: &'a [Tier],
}

impl Tier {
    /// The tier that `name` names: a tier ID, else a tier title in any case.
    pub fn find<'a>(tiers: &'a [Tier], name: &str) -> Option<&'a Tier> {
        let name = name.trim();
        tiers
            .iter()
            .find(|tier| tier.id == name)
            .or_else(|| tiers.iter().find(|tier| tier.title.trim().eq_ignore_ascii_case(name)))
    }
}

/// The tier IDs that the paywall lines of a post body name, in order.
pub fn paywall_tier_ids(document: &Value) -> Vec<&str> {
    let blocks = document.get("content").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    blocks
        .iter()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some(node::PAYWALL))
        .filter_map(|block| block.get("attrs")?.get("tierIds")?.as_array())
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

/// The empty document, `{"type":"doc","content":[]}`.
pub fn empty_document() -> Value {
    json!({ "type": node::DOC, "content": [] })
}

/// Converts Markdown to a document of the base schema (about pages, release notes). The post
/// marker lines are refused here, because only a post body can hold their blocks. `media` holds
/// the asset ID of every local image and video (see [`media_references`]).
pub fn markdown_to_document(source: &str, media: &MediaIds) -> Result<Value> {
    let document = markdown::convert(source, markdown::Blocks::Base, media)?;
    limits::check(&document, limits::Kind::Base)?;
    Ok(document)
}

/// Converts Markdown to a post body. The marker lines place the paywalls and the download cards.
/// With a `card` and no download marker, the card goes to the end of the body; a download marker
/// without its card, or a tier that `blocks` does not hold, is an input error.
pub fn markdown_to_post_body(
    source: &str,
    blocks: PostBlocks<'_>,
    media: &MediaIds,
) -> Result<Value> {
    let document = markdown::convert(source, markdown::Blocks::Post(blocks), media)?;
    limits::check(&document, limits::Kind::Post)?;
    Ok(document)
}

/// Serializes a document to the JSON string that the API fields (`body`, `about`) carry.
pub fn to_wire(document: &Value) -> String {
    document.to_string()
}

/// Reads the JSON string of an API field. An empty string is the empty document.
pub fn from_wire(text: &str) -> Result<Value> {
    if text.trim().is_empty() {
        return Ok(empty_document());
    }
    Ok(serde_json::from_str(text)?)
}
