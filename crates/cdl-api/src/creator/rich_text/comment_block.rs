//! The media blocks that Markdown has no syntax for, written as a comment on a line of its own:
//!
//! - `<!-- embed <address> "title" -->` is a link card with a title.
//! - `<!-- video <path> "caption" -->` is a video; the path is a file next to the Markdown file or
//!   `/media/<asset ID>`. The caption is optional.

#![warn(clippy::string_slice, clippy::indexing_slicing)]

use cdl_core::{CliError, Result};

use super::media::is_web_address;
use super::syntax::comment_body;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum CommentBlock {
    Embed { url: String, title: String },
    Video { destination: String, caption: String },
}

/// Reads a media comment. `None` when the comment is no media block.
pub(super) fn parse(html: &str, line: usize) -> Option<Result<CommentBlock>> {
    let inner = comment_body(html.trim())?.trim();
    let (keyword, rest) = inner.split_once(char::is_whitespace).unwrap_or((inner, ""));
    match keyword {
        "embed" => Some(embed(rest.trim(), line)),
        "video" => Some(video(rest.trim(), line)),
        _ => None,
    }
}

fn embed(rest: &str, line: usize) -> Result<CommentBlock> {
    let (url, title) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    if !is_web_address(url) {
        return Err(CliError::Input(format!(
            "line {line}: an embed needs an http or https address, as in \
             <!-- embed https://example.com \"Title\" -->"
        )));
    }
    let title = quoted(title, || {
        format!(
            "line {line}: the title of an embed goes in double quotes, as in \
             <!-- embed {url} \"Title\" -->"
        )
    })?;
    Ok(CommentBlock::Embed { url: url.to_owned(), title })
}

fn video(rest: &str, line: usize) -> Result<CommentBlock> {
    let (destination, caption) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    if destination.is_empty() {
        return Err(CliError::Input(format!(
            "line {line}: a video needs a file, as in <!-- video clip.mp4 \"Caption\" -->"
        )));
    }
    let caption = quoted(caption, || {
        format!(
            "line {line}: the caption of a video goes in double quotes, as in \
             <!-- video {destination} \"Caption\" -->; a path with spaces needs a name \
             without spaces"
        )
    })?;
    Ok(CommentBlock::Video { destination: destination.to_owned(), caption })
}

/// The text between double quotes, unescaped; empty when there is no text at all.
fn quoted(text: &str, error: impl FnOnce() -> String) -> Result<String> {
    let text = text.trim();
    match text.strip_prefix('"').and_then(|text| text.strip_suffix('"')) {
        Some(quoted) => Ok(unescape(quoted)),
        None if text.is_empty() => Ok(String::new()),
        None => Err(CliError::Input(error())),
    }
}

fn unescape(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if character == '\\'
            && let Some(next) = characters.next()
        {
            output.push(next);
        } else {
            output.push(character);
        }
    }
    output
}

/// Escapes a title or caption for a media comment: one line, `"` and `\` escaped, and no `-->`,
/// which would end the comment early.
pub(super) fn escape(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace("-->", "- ->")
}
