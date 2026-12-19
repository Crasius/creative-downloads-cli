//! Images, galleries, videos and embeds in Markdown, the four media blocks of the schema.
//!
//! The schema has no inline image: `figure`, `gallery` and `video` are blocks that point at
//! uploaded media by asset ID. The conversion therefore needs the asset ID of every local file
//! before it runs. The caller lists the files with [`media_references`], checks and uploads them,
//! and hands the IDs over as [`MediaIds`]. The conversion itself stays synchronous and offline.
//!
//! The Markdown forms, each one read back by the conversion and written by the export:
//!
//! - `![alt](path "caption")` is a `figure`. Inside a paragraph it is lifted out: the text before
//!   it and the text after it become paragraphs of their own, in the order of the source.
//! - Two or more images that fill a paragraph alone (one per line, no blank line between them)
//!   are one `gallery`. A gallery has no captions.
//! - `/media/<asset ID>` as the address refers to media that is uploaded already.
//! - `<!-- video <path> "caption" -->` on a line of its own is a `video` (see `comment_block.rs`).
//! - A paragraph that is only an `http` or `https` address is an `embed` (a link card).
//!   `<!-- embed <address> "title" -->` gives the card a title.
//!
//! Images inside a heading or a link have no block to go to and are refused. Media on other
//! servers is refused too: the backend stores only its own media.

#![warn(clippy::string_slice, clippy::indexing_slicing)]

use std::collections::HashMap;

use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use cdl_core::{CliError, Result};

use super::comment_block::{self, CommentBlock};
use super::node;
use crate::content::media::MediaKind;

/// The asset ID (as text) of every local media address, keyed by the address as the Markdown
/// writes it. `/media/<ID>` addresses need no entry.
pub type MediaIds = HashMap<String, String>;

/// A local image or video of a Markdown source, to be checked and uploaded before the conversion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaReference {
    /// The address as written; a path relative to the Markdown file, or an absolute path.
    pub destination: String,
    /// The line of the image or the video comment, 1-based.
    pub line: usize,
    /// What the block shows, so the check can refuse a video in an image and the other way.
    pub kind: MediaKind,
}

/// What an image address points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Target {
    /// `/media/<ID>`: uploaded already.
    Asset(Uuid),
    /// A file on this computer.
    Local,
    /// An `http` or `https` address on another server.
    Remote,
    /// Another scheme, for example `data:`.
    Unsupported,
}

pub(super) fn classify(destination: &str) -> Target {
    if let Some(id) = destination.strip_prefix("/media/").and_then(|id| Uuid::parse_str(id).ok()) {
        return Target::Asset(id);
    }
    match scheme(destination) {
        Some(scheme)
            if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") =>
        {
            Target::Remote
        }
        Some(_) => Target::Unsupported,
        None => Target::Local,
    }
}

/// A URL scheme. One letter is a Windows drive (`C:\`), not a scheme.
fn scheme(destination: &str) -> Option<&str> {
    let (scheme, _) = destination.split_once(':')?;
    let mut characters = scheme.chars();
    let starts_with_letter = characters.next().is_some_and(|first| first.is_ascii_alphabetic());
    let valid = starts_with_letter
        && scheme.len() > 1
        && characters
            .all(|character| character.is_ascii_alphanumeric() || "+-.".contains(character));
    valid.then_some(scheme)
}

/// Every local image and video of `source`, in the order of the source. Fails on media that
/// cannot be uploaded (another server, another scheme, no address), naming the line of each one.
pub fn media_references(source: &str) -> Result<Vec<MediaReference>> {
    let mut problems = Vec::new();
    let mut references = Vec::new();
    for reference in mentions(source, &mut problems) {
        let MediaReference { destination, line, kind } = &reference;
        match classify(destination) {
            Target::Asset(_) => {}
            Target::Local if destination.trim().is_empty() => {
                problems.push(format!("line {line}: the {} has no address", noun(*kind)));
            }
            Target::Local => references.push(reference),
            Target::Remote | Target::Unsupported => {
                problems.push(not_uploadable(*line, destination, *kind));
            }
        }
    }
    if problems.is_empty() { Ok(references) } else { Err(CliError::Input(problems.join("\n"))) }
}

/// Every image address and video comment of `source`; a malformed media comment adds a problem.
fn mentions(source: &str, problems: &mut Vec<String>) -> Vec<MediaReference> {
    let lines = LineIndex::new(source);
    let mut mentions = Vec::new();
    // An HTML block arrives in pieces; a video comment is only complete at its end.
    let mut html_block: Option<(String, usize)> = None;
    for (event, range) in Parser::new(source).into_offset_iter() {
        match event {
            Event::Start(Tag::Image { dest_url, .. }) => mentions.push(MediaReference {
                destination: dest_url.into_string(),
                line: lines.line(range.start),
                kind: MediaKind::Image,
            }),
            Event::Start(Tag::HtmlBlock) => {
                html_block = Some((String::new(), lines.line(range.start)));
            }
            Event::Html(html) => {
                if let Some((buffer, _)) = &mut html_block {
                    buffer.push_str(&html);
                }
            }
            Event::End(TagEnd::HtmlBlock) => {
                let Some((html, line)) = html_block.take() else { continue };
                match comment_block::parse(&html, line) {
                    Some(Ok(CommentBlock::Video { destination, .. })) => {
                        mentions.push(MediaReference { destination, line, kind: MediaKind::Video });
                    }
                    Some(Err(error)) => problems.push(error.to_string()),
                    Some(Ok(CommentBlock::Embed { .. })) | None => {}
                }
            }
            _ => {}
        }
    }
    mentions
}

fn noun(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Image => "image",
        MediaKind::Video => "video",
    }
}

pub(super) fn not_uploadable(line: usize, destination: &str, kind: MediaKind) -> String {
    format!(
        "line {line}: the {} {destination} is not a file on this computer; save it next to \
         the Markdown file and write its path, or upload it with `cdl media upload` and write \
         /media/<asset ID>",
        noun(kind)
    )
}

/// The asset ID of a media address, from the address itself or from `media`.
pub(super) fn asset_id(
    destination: &str,
    media: &MediaIds,
    line: usize,
    kind: MediaKind,
) -> Result<String> {
    match classify(destination) {
        Target::Asset(id) => Ok(id.to_string()),
        Target::Local => media.get(destination).cloned().ok_or_else(|| {
            CliError::Input(format!(
                "line {line}: the {} {destination} has no uploaded file",
                noun(kind)
            ))
        }),
        Target::Remote | Target::Unsupported => {
            Err(CliError::Input(not_uploadable(line, destination, kind)))
        }
    }
}

pub(super) fn figure(media_asset_id: &str, alt: &str, caption: &str) -> Value {
    json!({ "type": node::FIGURE, "attrs": {
        "mediaAssetId": media_asset_id, "alt": alt.trim(), "caption": caption.trim()
    } })
}

pub(super) fn video(media_asset_id: &str, caption: &str) -> Value {
    json!({ "type": node::VIDEO, "attrs": { "mediaAssetId": media_asset_id, "caption": caption.trim() } })
}

pub(super) fn embed(url: &str, title: Option<&str>) -> Value {
    let mut attrs = Map::new();
    attrs.insert("url".to_owned(), Value::from(url));
    if let Some(title) = title.filter(|title| !title.is_empty()) {
        attrs.insert("title".to_owned(), Value::from(title));
    }
    json!({ "type": node::EMBED, "attrs": attrs })
}

fn is_figure(value: &Value) -> bool {
    value.get("type").and_then(Value::as_str) == Some(node::FIGURE)
}

/// Whether a paragraph's children hold a lifted image.
pub(super) fn holds_figure(content: &[Value]) -> bool {
    content.iter().any(is_figure)
}

/// The blocks of a paragraph with images: a figure or a gallery when the images are alone,
/// otherwise the text runs as paragraphs with the figures between them.
pub(super) fn split_paragraph(content: Vec<Value>, line: usize) -> Result<Vec<Value>> {
    // The text runs between the figures: one more run than figures.
    let mut runs: Vec<Vec<Value>> = vec![Vec::new()];
    let mut figures = Vec::new();
    for child in content {
        if is_figure(&child) {
            figures.push(child);
            runs.push(Vec::new());
        } else if let Some(run) = runs.last_mut() {
            run.push(child);
        }
    }
    let runs: Vec<Option<Value>> = runs.into_iter().map(trimmed_paragraph).collect();
    if runs.iter().all(Option::is_none) {
        return if figures.len() > 1 { Ok(vec![gallery(&figures, line)?]) } else { Ok(figures) };
    }
    let mut output = Vec::new();
    let mut figures = figures.into_iter();
    for run in runs {
        output.extend(run);
        output.extend(figures.next());
    }
    Ok(output)
}

fn gallery(figures: &[Value], line: usize) -> Result<Value> {
    let attr = |figure: &Value, key: &str| {
        figure.get("attrs").and_then(|attrs| attrs.get(key)).cloned().unwrap_or_default()
    };
    let has_caption = figures
        .iter()
        .any(|figure| attr(figure, "caption").as_str().is_some_and(|caption| !caption.is_empty()));
    if has_caption {
        return Err(CliError::Input(format!(
            "line {line}: images on lines next to each other form a gallery, and a gallery image \
             has no caption; remove the caption, or put a blank line between the images to keep \
             them as single images with captions"
        )));
    }
    let media_asset_ids: Vec<Value> =
        figures.iter().map(|figure| attr(figure, "mediaAssetId")).collect();
    let alts: Vec<Value> = figures.iter().map(|figure| attr(figure, "alt")).collect();
    Ok(
        json!({ "type": node::GALLERY, "attrs": { "mediaAssetIds": media_asset_ids, "alts": alts } }),
    )
}

/// A text run as a paragraph, without the white space and line breaks at its edges; `None` when
/// nothing is left.
fn trimmed_paragraph(mut run: Vec<Value>) -> Option<Value> {
    let is_break =
        |value: &Value| value.get("type").and_then(Value::as_str) == Some(node::HARD_BREAK);
    while run.first().is_some_and(is_break) {
        run.remove(0);
    }
    while run.last().is_some_and(is_break) {
        run.pop();
    }
    if let Some(first) = run.first_mut() {
        edit_text(first, str::trim_start);
    }
    if let Some(last) = run.last_mut() {
        edit_text(last, str::trim_end);
    }
    run.retain(|value| value.get("text").and_then(Value::as_str) != Some(""));
    (!run.is_empty()).then(|| json!({ "type": node::PARAGRAPH, "content": run }))
}

fn edit_text(value: &mut Value, trim: fn(&str) -> &str) {
    if let Some(Value::String(text)) = value.get_mut("text") {
        *text = trim(text).to_owned();
    }
}

/// The address of a paragraph that is only an `http` or `https` URL.
pub(super) fn bare_url(paragraph_source: &str) -> Option<&str> {
    let text = paragraph_source.trim();
    let is_single_word = !text.is_empty() && !text.contains(char::is_whitespace);
    (is_single_word && is_web_address(text)).then_some(text)
}

pub(super) fn is_web_address(text: &str) -> bool {
    url::Url::parse(text).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
}

/// Line numbers of byte offsets.
#[derive(Debug)]
pub(super) struct LineIndex {
    starts: Vec<usize>,
}

impl LineIndex {
    pub(super) fn new(source: &str) -> Self {
        let breaks = source.match_indices('\n').map(|(offset, _)| offset + 1);
        Self { starts: std::iter::once(0).chain(breaks).collect() }
    }

    /// The 1-based line of a byte offset.
    pub(super) fn line(&self, offset: usize) -> usize {
        self.starts.partition_point(|start| *start <= offset)
    }
}
