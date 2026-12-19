//! Markdown to document conversion.
//!
//! pulldown-cmark yields a flat event stream; [`Converter`] rebuilds the tree with a stack of open
//! blocks and a stack of open marks. Only `CommonMark` is enabled (no tables, footnotes or
//! strikethrough), so every construct has a defined place in the schema or falls back to text.
//!
//! Two editor rules shape the tree beyond the event stream: inline content never sits directly in
//! a list item or a blockquote (a tight list has no paragraph events, so one is opened
//! implicitly), and a list item always starts with a paragraph.
//!
//! An image arrives inside a paragraph. The converter keeps its figure among the inline children
//! until the paragraph closes, and only then decides between a figure, a gallery and a split
//! paragraph (see `media.rs`), because only the whole paragraph shows whether the images stand
//! alone.

#![warn(clippy::string_slice, clippy::indexing_slicing)]

mod frame;
mod special;

use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag, TagEnd};
use serde_json::{Map, Value, json};

use cdl_core::Result;

use super::media::{self, LineIndex, MediaIds};
use super::syntax::{heading_level, link_href};
use super::{PostBlocks, mark, node};
use frame::Frame;

/// Which blocks the target field accepts.
#[derive(Debug, Clone, Copy)]
pub(super) enum Blocks<'a> {
    Base,
    Post(PostBlocks<'a>),
}

pub(super) fn convert(source: &str, blocks: Blocks<'_>, media: &MediaIds) -> Result<Value> {
    let mut converter = Converter::new(source, blocks, media);
    for (event, range) in Parser::new(source).into_offset_iter() {
        converter.event(event, range)?;
    }
    converter.finish()
}

/// What a raw text run of the source is collected for.
#[derive(Debug)]
enum Raw {
    Code(String),
    Html(String),
}

/// An image whose alt text is still arriving.
#[derive(Debug)]
struct PendingImage {
    destination: String,
    caption: String,
    alt: String,
    line: usize,
    /// Images inside the alt text, which only add their own alt text.
    nested: usize,
}

#[derive(Debug)]
struct Converter<'a> {
    source: &'a str,
    media: &'a MediaIds,
    lines: LineIndex,
    line: usize,
    blocks: Blocks<'a>,
    stack: Vec<Frame>,
    /// One entry per open span tag; `None` for a span that carries no mark (an unsafe link).
    marks: Vec<Option<Value>>,
    links: usize,
    image: Option<PendingImage>,
    raw: Option<Raw>,
    downloads: usize,
}

impl<'a> Converter<'a> {
    fn new(source: &'a str, blocks: Blocks<'a>, media: &'a MediaIds) -> Self {
        Self {
            source,
            media,
            lines: LineIndex::new(source),
            line: 1,
            blocks,
            stack: vec![Frame::new(node::DOC, None, 1)],
            marks: Vec::new(),
            links: 0,
            image: None,
            raw: None,
            downloads: 0,
        }
    }

    fn event(&mut self, event: Event<'_>, range: Range<usize>) -> Result<()> {
        self.line = self.lines.line(range.start);
        match event {
            Event::Start(tag) => self.start(tag)?,
            Event::End(TagEnd::Paragraph) => self.end_paragraph(range)?,
            Event::End(end) => self.end(end)?,
            Event::Text(text) => match &mut self.raw {
                Some(Raw::Code(buffer) | Raw::Html(buffer)) => buffer.push_str(&text),
                None => self.text(&text, false),
            },
            Event::Code(text) => self.text(&text, true),
            Event::Html(html) => match &mut self.raw {
                Some(Raw::Code(buffer) | Raw::Html(buffer)) => buffer.push_str(&html),
                None => self.inline_html(&html)?,
            },
            Event::InlineHtml(html) => self.inline_html(&html)?,
            Event::SoftBreak => self.text(" ", false),
            Event::HardBreak => match &mut self.image {
                Some(image) => image.alt.push(' '),
                None => self.inline_leaf(json!({ "type": node::HARD_BREAK })),
            },
            Event::Rule => self.block_leaf(json!({ "type": node::HORIZONTAL_RULE }))?,
            // Not enabled by the parser options; kept as their source text if they ever appear.
            Event::InlineMath(text) | Event::DisplayMath(text) => self.text(&text, false),
            Event::FootnoteReference(label) => self.text(&format!("[^{label}]"), false),
            Event::TaskListMarker(checked) => {
                self.text(if checked { "[x] " } else { "[ ] " }, false);
            }
        }
        Ok(())
    }

    fn start(&mut self, tag: Tag<'_>) -> Result<()> {
        match tag {
            Tag::Paragraph => self.open(node::PARAGRAPH, None)?,
            Tag::Heading { level, .. } => {
                let attrs =
                    Map::from_iter([("level".to_owned(), Value::from(heading_level(level)))]);
                self.open(node::HEADING, Some(attrs))?;
            }
            Tag::BlockQuote(_) => self.open(node::BLOCKQUOTE, None)?,
            Tag::CodeBlock(kind) => {
                let language = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().map(str::to_owned)
                    }
                    CodeBlockKind::Indented => None,
                };
                let attrs = language.map(|language| {
                    Map::from_iter([("language".to_owned(), Value::from(language))])
                });
                self.open(node::CODE_BLOCK, attrs)?;
                self.raw = Some(Raw::Code(String::new()));
            }
            Tag::HtmlBlock => self.raw = Some(Raw::Html(String::new())),
            Tag::List(Some(start)) => {
                let attrs = (start != 1)
                    .then(|| Map::from_iter([("start".to_owned(), Value::from(start))]));
                self.open(node::ORDERED_LIST, attrs)?;
            }
            Tag::List(None) => self.open(node::BULLET_LIST, None)?,
            Tag::Item => self.open(node::LIST_ITEM, None)?,
            Tag::Emphasis => self.marks.push(Some(json!({ "type": mark::ITALIC }))),
            Tag::Strong => self.marks.push(Some(json!({ "type": mark::BOLD }))),
            Tag::Link { link_type, dest_url, .. } => {
                let href = link_href(link_type, &dest_url);
                self.links += 1;
                self.marks.push(
                    href.map(|href| json!({ "type": mark::LINK, "attrs": { "href": href } })),
                );
            }
            Tag::Strikethrough | Tag::Superscript | Tag::Subscript => self.marks.push(None),
            Tag::Image { dest_url, title, .. } => self.start_image(&dest_url, &title)?,
            Tag::FootnoteDefinition(_)
            | Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
            | Tag::Table(_)
            | Tag::TableHead
            | Tag::TableRow
            | Tag::TableCell
            | Tag::MetadataBlock(_) => {}
        }
        Ok(())
    }

    fn end(&mut self, end: TagEnd) -> Result<()> {
        match end {
            TagEnd::Paragraph
            | TagEnd::Heading(_)
            | TagEnd::BlockQuote(_)
            | TagEnd::List(_)
            | TagEnd::Item => self.close()?,
            TagEnd::CodeBlock => {
                if let Some(Raw::Code(code)) = self.raw.take() {
                    let code = code.strip_suffix('\n').unwrap_or(&code);
                    if !code.is_empty()
                        && let Some(top) = self.stack.last_mut()
                    {
                        top.content.push(json!({ "type": node::TEXT, "text": code }));
                    }
                }
                self.close()?;
            }
            TagEnd::HtmlBlock => {
                if let Some(Raw::Html(html)) = self.raw.take() {
                    self.html_block(&html)?;
                }
            }
            TagEnd::Link => {
                self.links = self.links.saturating_sub(1);
                self.marks.pop();
            }
            TagEnd::Emphasis
            | TagEnd::Strong
            | TagEnd::Strikethrough
            | TagEnd::Superscript
            | TagEnd::Subscript => {
                self.marks.pop();
            }
            TagEnd::Image => self.end_image()?,
            TagEnd::FootnoteDefinition
            | TagEnd::DefinitionList
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition
            | TagEnd::Table
            | TagEnd::TableHead
            | TagEnd::TableRow
            | TagEnd::TableCell
            | TagEnd::MetadataBlock(_) => {}
        }
        Ok(())
    }

    fn finish(mut self) -> Result<Value> {
        while self.stack.len() > 1 {
            self.close()?;
        }
        if let Blocks::Post(PostBlocks { card: Some(card), .. }) = self.blocks
            && self.downloads == 0
            && let Some(doc) = self.stack.last_mut()
        {
            doc.content.push(card.to_node());
        }
        let doc = self.stack.pop().unwrap_or_else(|| Frame::new(node::DOC, None, 1));
        Ok(doc.into_node())
    }

    fn open(&mut self, kind: &'static str, attrs: Option<Map<String, Value>>) -> Result<()> {
        self.close_implicit()?;
        self.stack.push(Frame::new(kind, attrs, self.line));
        Ok(())
    }

    fn close(&mut self) -> Result<()> {
        self.close_implicit()?;
        self.pop_into_parent()
    }

    fn close_implicit(&mut self) -> Result<()> {
        if self.stack.last().is_some_and(|top| top.implicit) {
            self.pop_into_parent()?;
        }
        Ok(())
    }

    fn pop_into_parent(&mut self) -> Result<()> {
        if self.stack.len() < 2 {
            return Ok(());
        }
        if let Some(frame) = self.stack.pop() {
            let blocks = frame.into_blocks()?;
            if let Some(parent) = self.stack.last_mut() {
                parent.content.extend(blocks);
            }
        }
        Ok(())
    }

    /// A top-level paragraph that is only a web address becomes an embed card.
    fn end_paragraph(&mut self, range: Range<usize>) -> Result<()> {
        let is_top_level = self.stack.len() == 2;
        let url = self.source.get(range).and_then(media::bare_url);
        if is_top_level
            && let Some(url) = url
            && self.stack.last().is_some_and(|top| !media::holds_figure(&top.content))
        {
            self.stack.pop();
            return self.block_leaf(media::embed(url, None));
        }
        self.close()
    }

    /// The open block that takes inline content, opening an implicit paragraph when needed.
    fn inline_target(&mut self) -> &mut Frame {
        if !self.stack.last().is_some_and(Frame::holds_inline) {
            let mut paragraph = Frame::new(node::PARAGRAPH, None, self.line);
            paragraph.implicit = true;
            self.stack.push(paragraph);
        }
        self.stack.last_mut().expect("the stack holds at least the document frame")
    }

    fn text(&mut self, text: &str, code: bool) {
        if let Some(image) = &mut self.image {
            image.alt.push_str(text);
            return;
        }
        if text.is_empty() {
            return;
        }
        // The editor's code mark excludes every other mark.
        let marks = if code { vec![json!({ "type": mark::CODE })] } else { self.active_marks() };
        let target = self.inline_target();
        if let Some(Value::Object(last)) = target.content.last_mut()
            && last.get("type") == Some(&Value::from(node::TEXT))
            && last.get("marks").and_then(Value::as_array).map_or(&[][..], Vec::as_slice)
                == marks.as_slice()
            && let Some(Value::String(existing)) = last.get_mut("text")
        {
            existing.push_str(text);
            return;
        }
        let mut node = Map::new();
        node.insert("type".to_owned(), Value::from(node::TEXT));
        node.insert("text".to_owned(), Value::from(text));
        if !marks.is_empty() {
            node.insert("marks".to_owned(), Value::Array(marks));
        }
        target.content.push(Value::Object(node));
    }

    /// The open marks, each type once (nested `*a *b* c*` is one italic).
    fn active_marks(&self) -> Vec<Value> {
        let mut marks: Vec<Value> = Vec::new();
        for candidate in self.marks.iter().flatten() {
            if !marks.iter().any(|seen| seen.get("type") == candidate.get("type")) {
                marks.push(candidate.clone());
            }
        }
        marks
    }

    fn inline_leaf(&mut self, leaf: Value) {
        self.inline_target().content.push(leaf);
    }

    fn block_leaf(&mut self, leaf: Value) -> Result<()> {
        self.close_implicit()?;
        if let Some(top) = self.stack.last_mut() {
            top.content.push(leaf);
        }
        Ok(())
    }
}
