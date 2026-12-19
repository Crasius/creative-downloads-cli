//! The schema check of a post body that the author wrote as JSON (`--body-json`): the structure
//! and post rules that the server checks for [`super::SCHEMA_VERSION`], plus the editor rules
//! that the module documentation lists. A body that fails here would fail at the server too, or
//! the web editor could not open it; the server checks again.
//!
//! The spec sheet block is post-only and top-level only; its rows are left to the server.

#![warn(clippy::string_slice, clippy::indexing_slicing)]

use serde_json::{Map, Value};
use uuid::Uuid;

use cdl_core::{CliError, Result};

use super::limits;
use super::{MAX_HEADING_LEVEL, mark, node};

const BASE_NODES: &[&str] = &[
    node::DOC,
    node::PARAGRAPH,
    node::HEADING,
    node::BULLET_LIST,
    node::ORDERED_LIST,
    node::LIST_ITEM,
    node::BLOCKQUOTE,
    node::HORIZONTAL_RULE,
    node::TEXT,
    node::HARD_BREAK,
    node::FIGURE,
    node::GALLERY,
    node::CODE_BLOCK,
    node::EMBED,
    node::VIDEO,
];
const SPEC_SHEET: &str = "specSheet";
const POST_NODES: &[&str] = &[node::PAYWALL, node::PACKAGE_DOWNLOAD, SPEC_SHEET];
const MARKS: &[&str] = &[mark::BOLD, mark::ITALIC, mark::CODE, mark::LINK];
const GALLERY_LAYOUTS: &[&str] = &["grid", "hero"];
const MAX_PAYWALL_TIERS: usize = 50;

/// Checks a post body document; the error names the first problem and where it is.
pub fn check_post_body(document: &Value) -> Result<()> {
    validate(document, true).map_err(|problem| {
        CliError::Input(format!("the body is not a valid post document: {problem}"))
    })?;
    limits::check(document, limits::Kind::Post)
}

/// The first rule that `document` breaks, as `<path>: <rule>`.
pub(super) fn validate(document: &Value, post: bool) -> std::result::Result<(), String> {
    let root = document.as_object().ok_or("the document is not a JSON object")?;
    if root.get("type").and_then(Value::as_str) != Some(node::DOC) {
        return Err("the root node must have the type \"doc\"".to_owned());
    }
    let children =
        root.get("content").and_then(Value::as_array).ok_or("the root has no content array")?;
    for (index, child) in children.iter().enumerate() {
        check_node(child, &format!("content[{index}]"), 1, post)?;
    }
    Ok(())
}

fn check_node(
    node: &Value,
    path: &str,
    depth: usize,
    post: bool,
) -> std::result::Result<(), String> {
    let fail = |rule: &str| Err(format!("{path}: {rule}"));
    let Some(object) = node.as_object() else {
        return fail("a node must be a JSON object");
    };
    let Some(kind) = object.get("type").and_then(Value::as_str) else {
        return fail("a node needs a string type");
    };
    let known = BASE_NODES.contains(&kind) || (post && POST_NODES.contains(&kind));
    if !known || kind == node::DOC {
        return fail(&format!("the node type \"{kind}\" is not allowed here"));
    }
    let empty = Map::new();
    let attrs = match object.get("attrs") {
        None | Some(Value::Null) => &empty,
        Some(Value::Object(attrs)) => attrs,
        Some(_) => return fail("attrs must be an object"),
    };
    if POST_NODES.contains(&kind) && depth != 1 {
        return fail(&format!("a {kind} block is allowed only at the top level"));
    }
    if let Some(rule) = node_rule(kind, object, attrs) {
        return fail(&rule);
    }
    if let Some(rule) = mark_rule(object) {
        return fail(&rule);
    }
    let Some(content) = object.get("content") else {
        if kind == node::LIST_ITEM || kind == node::BLOCKQUOTE {
            return fail(&format!("a {kind} needs content"));
        }
        return Ok(());
    };
    let Some(content) = content.as_array() else {
        return fail("content must be an array");
    };
    let starts_with_paragraph =
        content.first().and_then(|first| first.get("type")).and_then(Value::as_str)
            == Some(node::PARAGRAPH);
    if kind == node::LIST_ITEM && !starts_with_paragraph {
        return fail("a list item starts with a paragraph");
    }
    for (index, child) in content.iter().enumerate() {
        check_node(child, &format!("{path}.content[{index}]"), depth + 1, post)?;
    }
    Ok(())
}

/// The rule of one node type that `object` breaks.
fn node_rule(
    kind: &str,
    object: &Map<String, Value>,
    attrs: &Map<String, Value>,
) -> Option<String> {
    let text = |key: &str| attrs.get(key).and_then(Value::as_str);
    let is_guid = |value: Option<&str>| value.is_some_and(|value| Uuid::parse_str(value).is_ok());
    match kind {
        node::HEADING => {
            let level = attrs.get("level").and_then(Value::as_u64).unwrap_or(0);
            let valid = (1..=u64::from(MAX_HEADING_LEVEL)).contains(&level);
            (!valid).then(|| format!("a heading level is 1 to {MAX_HEADING_LEVEL}"))
        }
        node::TEXT => {
            let empty = object.get("text").and_then(Value::as_str).is_none_or(str::is_empty);
            empty.then(|| "a text node needs text".to_owned())
        }
        node::FIGURE | node::VIDEO if !is_guid(text("mediaAssetId")) => {
            Some(format!("a {kind} needs a mediaAssetId that is a GUID"))
        }
        node::GALLERY => gallery_rule(attrs),
        node::EMBED => {
            let url = text("url").unwrap_or_default();
            let web = url.starts_with("http://") || url.starts_with("https://");
            (!web).then(|| "an embed needs an http or https url".to_owned())
        }
        node::PACKAGE_DOWNLOAD => {
            let project = text("projectId").unwrap_or_default();
            project.trim().is_empty().then(|| "a packageDownload needs a projectId".to_owned())
        }
        node::PAYWALL => paywall_rule(attrs),
        _ => None,
    }
}

fn gallery_rule(attrs: &Map<String, Value>) -> Option<String> {
    let ids = attrs.get("mediaAssetIds").and_then(Value::as_array);
    let all_guids = ids.is_some_and(|ids| {
        ids.iter().all(|id| id.as_str().is_some_and(|id| Uuid::parse_str(id).is_ok()))
    });
    if !all_guids {
        return Some("a gallery needs mediaAssetIds that are GUIDs".to_owned());
    }
    let alts = attrs.get("alts").and_then(Value::as_array).map(Vec::len);
    if alts.is_some_and(|alts| Some(alts) != ids.map(Vec::len)) {
        return Some("the alts of a gallery are index-parallel to mediaAssetIds".to_owned());
    }
    let layout = attrs.get("layout").filter(|layout| !layout.is_null());
    let known = layout
        .is_none_or(|layout| layout.as_str().is_some_and(|name| GALLERY_LAYOUTS.contains(&name)));
    (!known).then(|| "a gallery layout is \"grid\" or \"hero\"".to_owned())
}

fn paywall_rule(attrs: &Map<String, Value>) -> Option<String> {
    let tiers = attrs.get("tierIds").filter(|tiers| !tiers.is_null())?;
    let Some(tiers) = tiers.as_array() else {
        return Some("tierIds is a list of tier IDs".to_owned());
    };
    if tiers.len() > MAX_PAYWALL_TIERS {
        return Some(format!("a paywall names at most {MAX_PAYWALL_TIERS} tiers"));
    }
    let all_ids =
        tiers.iter().all(|tier| tier.as_str().is_some_and(|tier| !tier.trim().is_empty()));
    (!all_ids).then(|| "tierIds is a list of tier IDs".to_owned())
}

fn mark_rule(object: &Map<String, Value>) -> Option<String> {
    let marks = object.get("marks")?;
    let Some(marks) = marks.as_array() else {
        return Some("marks must be an array".to_owned());
    };
    let names: Vec<Option<&str>> =
        marks.iter().map(|mark| mark.get("type").and_then(Value::as_str)).collect();
    if let Some(unknown) = names.iter().find(|name| !name.is_some_and(|name| MARKS.contains(&name)))
    {
        return Some(format!("the mark \"{}\" is not allowed", unknown.unwrap_or("?")));
    }
    let has_code = names.contains(&Some(mark::CODE));
    (has_code && names.len() > 1).then(|| "the code mark excludes every other mark".to_owned())
}
