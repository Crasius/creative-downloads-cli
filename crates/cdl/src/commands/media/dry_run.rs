//! The report of `--dry-run`: the planned uploads and the blocks of the converted document. The
//! document holds `upload:<n>` where the asset ID of the n-th planned upload will go.

use serde::Serialize;
use serde_json::Value;

use cdl_core::Result;

use super::plan::{MediaPlan, PlannedFile};
use crate::context::Context;
use crate::output::{self, Human};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Report<'a> {
    dry_run: bool,
    uploads: &'a [PlannedFile],
    /// The converted rich text, when the command converts one.
    document: Option<&'a Value>,
}

/// Prints what the command would upload and save; changes nothing.
pub fn report(context: &Context, plan: &MediaPlan, document: Option<&Value>) -> Result<()> {
    let report = Report { dry_run: true, uploads: plan.files(), document };
    context.output.emit(&report, |report| Human::Text(text(report)))
}

fn text(report: &Report<'_>) -> String {
    let mut lines = Vec::new();
    if report.uploads.is_empty() {
        lines.push("Uploads: none".to_owned());
    } else {
        let total: u64 = report.uploads.iter().map(|file| file.bytes).sum();
        lines.push(format!("Uploads ({}, {}):", report.uploads.len(), output::bytes(total)));
        for (number, file) in (1_usize..).zip(report.uploads) {
            lines.push(format!(
                "  upload:{number}  {}  {}  {}  used by {}",
                file.file.display(),
                file.format,
                output::bytes(file.bytes),
                file.used_by.join(", ")
            ));
        }
    }
    if let Some(document) = report.document {
        let blocks =
            document.get("content").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        lines.push(format!("Blocks ({}):", blocks.len()));
        for (number, block) in (1_usize..).zip(blocks) {
            lines.push(format!("  {number:>3}  {}", outline(block)));
        }
    }
    lines.push("Dry run: nothing was uploaded or saved.".to_owned());
    lines.join("\n")
}

/// One line per top-level block: its type and what it shows.
fn outline(block: &Value) -> String {
    let kind = block.get("type").and_then(Value::as_str).unwrap_or("?");
    let attr = |key: &str| block.get("attrs").and_then(|attrs| attrs.get(key));
    let text_attr = |key: &str| attr(key).and_then(Value::as_str).unwrap_or_default();
    match kind {
        "figure" => {
            let mut parts = vec![format!("figure   {}", text_attr("mediaAssetId"))];
            for key in ["alt", "caption"] {
                if !text_attr(key).is_empty() {
                    parts.push(format!("{key} \"{}\"", text_attr(key)));
                }
            }
            parts.join("  ")
        }
        "video" if !text_attr("caption").is_empty() => {
            format!("video    {}  caption \"{}\"", text_attr("mediaAssetId"), text_attr("caption"))
        }
        "video" => format!("video    {}", text_attr("mediaAssetId")),
        "gallery" => {
            let ids: Vec<&str> = attr("mediaAssetIds")
                .and_then(Value::as_array)
                .map(|ids| ids.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            format!("gallery  {}", ids.join(", "))
        }
        "embed" if !text_attr("title").is_empty() => {
            format!("embed    {}  title \"{}\"", text_attr("url"), text_attr("title"))
        }
        "embed" => format!("embed    {}", text_attr("url")),
        _ => {
            let text = plain_text(block).split_whitespace().collect::<Vec<_>>().join(" ");
            let preview: String = text.chars().take(60).collect();
            let ellipsis = if text.chars().count() > 60 { "..." } else { "" };
            format!("{kind}  {preview}{ellipsis}").trim_end().to_owned()
        }
    }
}

fn plain_text(value: &Value) -> String {
    if let Some(text) = value.get("text").and_then(Value::as_str) {
        return text.to_owned();
    }
    value
        .get("content")
        .and_then(Value::as_array)
        .map(|children| children.iter().map(plain_text).collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
}
