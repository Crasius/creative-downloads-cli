//! The size limits that the server enforces on a rich-text document, checked before upload so a
//! large file fails with a clear message instead of an HTTP 400. Post bodies have one more limit.

use serde_json::Value;

use cdl_core::{CliError, Result};

const MAX_DOCUMENT_BYTES: usize = 2 * 1024 * 1024;
const MAX_NODE_COUNT: usize = 20_000;
/// Block nesting: a top-level block has depth 1, its children depth 2, and so on.
const MAX_NESTING_DEPTH: usize = 64;
const MAX_TOP_LEVEL_BLOCKS: usize = 5_000;
/// The post body cap counts UTF-16 code units, because the server measures the body in them.
const MAX_POST_BODY_UNITS: usize = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Base,
    Post,
}

pub(super) fn check(document: &Value, kind: Kind) -> Result<()> {
    let children = document.get("content").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    if children.len() > MAX_TOP_LEVEL_BLOCKS {
        return Err(too_large(&format!("more than {MAX_TOP_LEVEL_BLOCKS} top-level blocks")));
    }
    let mut count = 0;
    for child in children {
        walk(child, 1, &mut count)?;
    }
    let wire = document.to_string();
    if wire.len() > MAX_DOCUMENT_BYTES {
        return Err(too_large(&format!("more than {MAX_DOCUMENT_BYTES} bytes as JSON")));
    }
    if kind == Kind::Post && wire.encode_utf16().count() > MAX_POST_BODY_UNITS {
        return Err(too_large(&format!("more than {MAX_POST_BODY_UNITS} characters as JSON")));
    }
    Ok(())
}

fn walk(node: &Value, depth: usize, count: &mut usize) -> Result<()> {
    if depth > MAX_NESTING_DEPTH {
        return Err(too_large(&format!("blocks nested deeper than {MAX_NESTING_DEPTH} levels")));
    }
    *count += 1;
    if *count > MAX_NODE_COUNT {
        return Err(too_large(&format!("more than {MAX_NODE_COUNT} nodes")));
    }
    if let Some(children) = node.get("content").and_then(Value::as_array) {
        for child in children {
            walk(child, depth + 1, count)?;
        }
    }
    Ok(())
}

fn too_large(what: &str) -> CliError {
    CliError::Input(format!("the document is too large for the server: {what}"))
}
