//! The open block of the converter stack.

use serde_json::{Map, Value, json};

use cdl_core::Result;

use super::super::{media, node};

/// An open block: its type, attributes and the children collected so far.
#[derive(Debug)]
pub(super) struct Frame {
    pub(super) kind: &'static str,
    pub(super) attrs: Option<Map<String, Value>>,
    pub(super) content: Vec<Value>,
    /// Opened by the converter for inline content that arrived outside a paragraph.
    pub(super) implicit: bool,
    pub(super) line: usize,
}

impl Frame {
    pub(super) fn new(kind: &'static str, attrs: Option<Map<String, Value>>, line: usize) -> Self {
        Self { kind, attrs, content: Vec::new(), implicit: false, line }
    }

    pub(super) fn holds_inline(&self) -> bool {
        self.kind == node::PARAGRAPH || self.kind == node::HEADING
    }

    /// The finished block, or the blocks of a paragraph that held images.
    pub(super) fn into_blocks(self) -> Result<Vec<Value>> {
        if self.kind == node::PARAGRAPH && media::holds_figure(&self.content) {
            return media::split_paragraph(self.content, self.line);
        }
        Ok(vec![self.into_node()])
    }

    pub(super) fn into_node(mut self) -> Value {
        let needs_leading_paragraph = self.kind == node::LIST_ITEM
            && self.content.first().and_then(|first| first.get("type"))
                != Some(&Value::from(node::PARAGRAPH));
        let needs_any_block = self.kind == node::BLOCKQUOTE && self.content.is_empty();
        if needs_leading_paragraph || needs_any_block {
            self.content.insert(0, json!({ "type": node::PARAGRAPH }));
        }
        let mut object = Map::new();
        object.insert("type".to_owned(), Value::from(self.kind));
        if let Some(attrs) = self.attrs {
            object.insert("attrs".to_owned(), Value::Object(attrs));
        }
        if !self.content.is_empty() || self.kind == node::DOC {
            object.insert("content".to_owned(), Value::Array(self.content));
        }
        Value::Object(object)
    }
}
