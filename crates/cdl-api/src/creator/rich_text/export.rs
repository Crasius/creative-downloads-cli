//! Document to Markdown, the reverse of the conversion in `markdown.rs`.
//!
//! The output converts back to the same document. Media blocks use the forms that `media.rs`
//! reads: a figure is `![alt](/media/<ID> "caption")`, a gallery is one such image per line, a
//! video is `<!-- video /media/<ID> "caption" -->`, and an embed is its bare address or, with a
//! title, an embed comment. A paragraph that is only a web
//! address gets an escaped colon, so it stays text instead of becoming an embed.
//!
//! Two shapes do not survive: a gallery with a single image comes back as a figure, which shows
//! the same image, and an embed without an http or https address (which the reader does not show)
//! becomes a comment.

#![warn(clippy::string_slice, clippy::indexing_slicing)]

use serde_json::Value;

use super::comment_block;
use super::media::{bare_url, is_web_address};
use super::{DOWNLOAD_MARKER, PAYWALL_MARKER, mark, node};

/// Renders a document as Markdown. Unknown nodes keep their text.
pub fn document_to_markdown(document: &Value) -> String {
    let blocks = blocks(children(document));
    let mut text = blocks.join("\n\n");
    if !text.is_empty() {
        text.push('\n');
    }
    text
}

fn children(value: &Value) -> &[Value] {
    value.get("content").and_then(Value::as_array).map_or(&[][..], Vec::as_slice)
}

fn kind(value: &Value) -> &str {
    value.get("type").and_then(Value::as_str).unwrap_or_default()
}

fn attr<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.get("attrs").and_then(|attrs| attrs.get(key)).filter(|value| !value.is_null())
}

fn blocks(nodes: &[Value]) -> Vec<String> {
    nodes.iter().map(block).collect()
}

fn block(value: &Value) -> String {
    match kind(value) {
        node::HEADING => {
            let level = attr(value, "level").and_then(Value::as_u64).unwrap_or(2).clamp(1, 6);
            let level = usize::try_from(level).unwrap_or(2);
            format!("{} {}", "#".repeat(level), inline(children(value)))
        }
        node::BLOCKQUOTE => prefix_lines(&blocks(children(value)).join("\n\n"), "> ", "> "),
        node::BULLET_LIST => list(value, None),
        node::ORDERED_LIST => {
            let start = attr(value, "start").and_then(Value::as_u64).unwrap_or(1);
            list(value, Some(start))
        }
        node::CODE_BLOCK => {
            let language = attr(value, "language").and_then(Value::as_str).unwrap_or_default();
            let code = plain_text(value);
            let fence = if code.contains("```") { "~~~" } else { "```" };
            format!("{fence}{language}\n{code}\n{fence}")
        }
        node::HORIZONTAL_RULE => "---".to_owned(),
        node::PAYWALL => paywall(value),
        node::PACKAGE_DOWNLOAD => DOWNLOAD_MARKER.to_owned(),
        node::FIGURE => figure(value),
        node::GALLERY => gallery(value),
        node::VIDEO => video(value),
        node::EMBED => embed(value),
        // Paragraphs, and unknown blocks, which keep their text.
        _ => {
            let text = inline(children(value));
            match bare_url(&text) {
                // `\:` is a valid escape that keeps the address from reading as an embed.
                Some(_) => text.replacen(':', "\\:", 1),
                None => text,
            }
        }
    }
}

/// A paywall line; its tiers by ID, which the conversion reads back like a tier title.
fn paywall(value: &Value) -> String {
    let ids: Vec<&str> = attr(value, "tierIds")
        .and_then(Value::as_array)
        .map(|ids| ids.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if ids.is_empty() {
        return PAYWALL_MARKER.to_owned();
    }
    format!("<!-- paywall tiers=\"{}\" -->", ids.join(", "))
}

fn text_attr<'a>(value: &'a Value, key: &str) -> &'a str {
    attr(value, key).and_then(Value::as_str).unwrap_or_default()
}

fn image(media_asset_id: &str, alt: &str, caption: &str) -> String {
    let mut text = format!("![{}](/media/{media_asset_id}", escape(&single_line(alt)));
    if !caption.is_empty() {
        let caption = single_line(caption).replace('\\', "\\\\").replace('"', "\\\"");
        text.push_str(" \"");
        text.push_str(&caption);
        text.push('"');
    }
    text.push(')');
    text
}

fn figure(value: &Value) -> String {
    let media_asset_id = text_attr(value, "mediaAssetId");
    if media_asset_id.is_empty() {
        return "<!-- figure without an image -->".to_owned();
    }
    image(media_asset_id, text_attr(value, "alt"), text_attr(value, "caption"))
}

fn gallery(value: &Value) -> String {
    let ids = attr(value, "mediaAssetIds").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    let alts = attr(value, "alts").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    let lines: Vec<String> = ids
        .iter()
        .enumerate()
        .filter_map(|(index, id)| {
            let alt = alts.get(index).and_then(Value::as_str).unwrap_or_default();
            id.as_str().map(|id| image(id, alt, ""))
        })
        .collect();
    if lines.is_empty() {
        return "<!-- gallery without images -->".to_owned();
    }
    lines.join("\n")
}

fn video(value: &Value) -> String {
    let media_asset_id = text_attr(value, "mediaAssetId");
    if media_asset_id.is_empty() {
        return "<!-- video without a file -->".to_owned();
    }
    let caption = comment_block::escape(text_attr(value, "caption"));
    if caption.is_empty() {
        return format!("<!-- video /media/{media_asset_id} -->");
    }
    format!("<!-- video /media/{media_asset_id} \"{caption}\" -->")
}

fn embed(value: &Value) -> String {
    let url = text_attr(value, "url");
    let title = text_attr(value, "title");
    if title.is_empty() && bare_url(url).is_some() {
        return url.to_owned();
    }
    if !is_web_address(url) {
        // The editor makes embeds only from web addresses, and the reader shows nothing else.
        let url = url.replace("-->", "- ->");
        return format!("<!-- an embed without a web address ({url}) is left out -->");
    }
    format!("<!-- embed {url} \"{}\" -->", comment_block::escape(title))
}

fn single_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn list(value: &Value, start: Option<u64>) -> String {
    let mut lines = Vec::new();
    for (offset, item) in (0_u64..).zip(children(value)) {
        let bullet = start.map_or_else(|| "- ".to_owned(), |start| format!("{}. ", start + offset));
        let indent = " ".repeat(bullet.len());
        lines.push(prefix_lines(&blocks(children(item)).join("\n\n"), &bullet, &indent));
    }
    lines.join("\n")
}

/// Prefixes the first line with `first` and every other non-empty line with `rest`.
fn prefix_lines(text: &str, first: &str, rest: &str) -> String {
    let mut output = String::new();
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            output.push('\n');
        }
        let prefix = if index == 0 { first } else { rest };
        if line.is_empty() && index > 0 {
            output.push_str(prefix.trim_end());
        } else {
            output.push_str(prefix);
            output.push_str(line);
        }
    }
    output
}

fn plain_text(value: &Value) -> String {
    children(value)
        .iter()
        .map(|child| child.get("text").and_then(Value::as_str).unwrap_or_default())
        .collect()
}

fn inline(nodes: &[Value]) -> String {
    let mut output = String::new();
    for value in nodes {
        match kind(value) {
            node::TEXT => text_run(value, &mut output),
            node::HARD_BREAK => output.push_str("\\\n"),
            _ => output.push_str(&inline(children(value))),
        }
    }
    output
}

fn text_run(value: &Value, output: &mut String) {
    let text = value.get("text").and_then(Value::as_str).unwrap_or_default();
    let marks = value.get("marks").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    let has = |name: &str| marks.iter().any(|candidate| kind(candidate) == name);
    if has(mark::CODE) {
        let fence = if text.contains('`') { "`` " } else { "`" };
        let closing: String = fence.chars().rev().collect();
        output.push_str(fence);
        output.push_str(text);
        output.push_str(&closing);
        return;
    }
    let mut run = escape(text);
    if has(mark::ITALIC) {
        run = format!("*{run}*");
    }
    if has(mark::BOLD) {
        run = format!("**{run}**");
    }
    let href = marks
        .iter()
        .find(|candidate| kind(candidate) == mark::LINK)
        .and_then(|link| attr(link, "href"))
        .and_then(Value::as_str);
    match href {
        Some(href) => {
            output.push('[');
            output.push_str(&run);
            output.push_str("](<");
            output.push_str(href);
            output.push_str(">)");
        }
        None => output.push_str(&run),
    }
}

/// Escapes the characters that would start Markdown syntax inside a text run.
fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        if matches!(character, '\\' | '*' | '_' | '`' | '[' | ']' | '<' | '>' | '#' | '~') {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}
