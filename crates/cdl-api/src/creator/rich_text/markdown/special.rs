//! The constructs that do not map one to one onto a Markdown event: images (which become figures
//! once their alt text is complete), raw HTML with the media comments, and the post markers.

use serde_json::json;

use cdl_core::{CliError, Result};

use super::super::comment_block::{self, CommentBlock};
use super::super::media;
use super::super::syntax::{LATEST_PACKAGE, Marker, is_comment};
use super::super::{DOWNLOAD_MARKER, Tier, node};
use super::{Blocks, Converter, PendingImage};
use crate::content::media::MediaKind;

impl Converter<'_> {
    pub(super) fn start_image(&mut self, destination: &str, caption: &str) -> Result<()> {
        if let Some(image) = &mut self.image {
            image.nested += 1;
            return Ok(());
        }
        let line = self.line;
        if self.links > 0 {
            return Err(CliError::Input(format!(
                "line {line}: an image inside a link is not supported; put the link in the text \
                 next to the image"
            )));
        }
        if self.stack.last().is_some_and(|top| top.kind == node::HEADING) {
            return Err(CliError::Input(format!(
                "line {line}: an image cannot be part of a heading; put it on a line of its own \
                 below the heading"
            )));
        }
        self.image = Some(PendingImage {
            destination: destination.to_owned(),
            caption: caption.to_owned(),
            alt: String::new(),
            line,
            nested: 0,
        });
        Ok(())
    }

    pub(super) fn end_image(&mut self) -> Result<()> {
        if let Some(image) = &mut self.image
            && image.nested > 0
        {
            image.nested -= 1;
            return Ok(());
        }
        let Some(image) = self.image.take() else {
            return Ok(());
        };
        let id = media::asset_id(&image.destination, self.media, image.line, MediaKind::Image)?;
        self.inline_leaf(media::figure(&id, &image.alt, &image.caption));
        Ok(())
    }

    pub(super) fn inline_html(&mut self, html: &str) -> Result<()> {
        if let Some(marker) = Marker::parse(html) {
            let text = marker.map_or(PAYWALL_OR_DOWNLOAD, |marker| marker.text());
            return Err(CliError::Input(format!(
                "line {}: the {text} marker must stand on a line of its own, at the top level",
                self.line
            )));
        }
        if comment_block::parse(html, self.line).is_some() {
            return Err(CliError::Input(format!(
                "line {}: an embed or video comment must stand on a line of its own",
                self.line
            )));
        }
        if !is_comment(html) {
            self.text(html, false);
        }
        Ok(())
    }

    pub(super) fn html_block(&mut self, html: &str) -> Result<()> {
        if let Some(marker) = Marker::parse(html) {
            let marker = marker
                .map_err(|problem| CliError::Input(format!("line {}: {problem}", self.line)))?;
            return self.marker(marker);
        }
        match comment_block::parse(html, self.line) {
            Some(Ok(CommentBlock::Embed { url, title })) => {
                return self.block_leaf(media::embed(&url, Some(&title)));
            }
            Some(Ok(CommentBlock::Video { destination, caption })) => {
                let id = media::asset_id(&destination, self.media, self.line, MediaKind::Video)?;
                return self.block_leaf(media::video(&id, &caption));
            }
            Some(Err(error)) => return Err(error),
            None => {}
        }
        if is_comment(html) {
            return Ok(());
        }
        // Literal text, one line per hard break, so the author sees what was not converted.
        self.open(node::PARAGRAPH, None)?;
        for (index, line) in html.trim_end().lines().enumerate() {
            if index > 0 {
                self.inline_leaf(json!({ "type": node::HARD_BREAK }));
            }
            self.text(line, false);
        }
        self.close()
    }

    pub(super) fn marker(&mut self, marker: Marker) -> Result<()> {
        let line = self.line;
        let Blocks::Post(blocks) = self.blocks else {
            return Err(CliError::Input(format!(
                "line {line}: the {} marker works only in a post body",
                marker.text()
            )));
        };
        self.close_implicit()?;
        if self.stack.len() > 1 {
            return Err(CliError::Input(format!(
                "line {line}: the {} marker must be at the top level, not inside a list or a quote",
                marker.text()
            )));
        }
        let block = match marker {
            Marker::Paywall { tiers } if tiers.is_empty() => json!({ "type": node::PAYWALL }),
            Marker::Paywall { tiers } => {
                let ids = tiers
                    .iter()
                    .map(|name| tier_id(name, blocks.tiers, line))
                    .collect::<Result<Vec<_>>>()?;
                json!({ "type": node::PAYWALL, "attrs": { "tierIds": ids } })
            }
            Marker::Download { latest: false } => {
                let Some(card) = blocks.card else {
                    return Err(CliError::Input(format!(
                        "line {line}: the {DOWNLOAD_MARKER} line needs a linked creation"
                    )));
                };
                self.downloads += 1;
                card.to_node()
            }
            Marker::Download { latest: true } => {
                let Some(card) = blocks.latest else {
                    return Err(CliError::Input(format!(
                        "line {line}: the download line with package=\"{LATEST_PACKAGE}\" needs \
                         the result file of `cdl publish`"
                    )));
                };
                self.downloads += 1;
                card.to_node()
            }
        };
        self.block_leaf(block)
    }
}

/// How a marker that is not on a line of its own is named in the message.
const PAYWALL_OR_DOWNLOAD: &str = "paywall or download";

/// The tier ID that a paywall line names: a tier ID, else a tier title in any case.
fn tier_id(name: &str, tiers: &[Tier], line: usize) -> Result<String> {
    let found = Tier::find(tiers, name);
    if let Some(tier) = found {
        return Ok(tier.id.clone());
    }
    let valid = if tiers.is_empty() {
        "the community offers no tiers".to_owned()
    } else {
        let names: Vec<&str> = tiers.iter().map(|tier| tier.title.as_str()).collect();
        format!("the tiers of the community are: {}", names.join(", "))
    };
    Err(CliError::Input(format!(
        "line {line}: the paywall names the tier \"{name}\", which is unknown; {valid}"
    )))
}
