//! Release notes from a file, for `cdl publish` and `cdl package notes`. The backend stores a
//! rich-text document (the Studio editor format) as JSON text; people write Markdown.

use std::path::Path;

use cdl_api::creator::rich_text;
use cdl_core::{CliError, Result};

/// Converts a Markdown file to the wire form of a rich-text document. Release notes take media
/// that is uploaded already (`/media/<ID>`); local files are refused with a hint, because a
/// publish does not upload media.
pub async fn from_markdown(path: &Path) -> Result<String> {
    let text = read(path).await?;
    let located = |message: String| CliError::Input(format!("{}: {message}", path.display()));
    let local = rich_text::media_references(&text).map_err(|error| located(error.to_string()))?;
    if let Some(first) = local.first() {
        return Err(located(format!(
            "line {}: release notes cannot upload the file {}; upload it with `cdl media \
             upload` and write /media/<asset ID>",
            first.line, first.destination
        )));
    }
    let document = rich_text::markdown_to_document(&text, &rich_text::MediaIds::new())
        .map_err(|error| located(error.to_string()))?;
    Ok(rich_text::to_wire(&document))
}

/// Reads a rich-text JSON document. Only the shape is checked here; the backend checks the schema.
pub async fn from_json(path: &Path) -> Result<String> {
    let text = read(path).await?;
    let document: serde_json::Value = serde_json::from_str(&text).map_err(|error| {
        CliError::Input(format!("the notes '{}' are not JSON: {error}", path.display()))
    })?;
    if !document.is_object() {
        return Err(CliError::Input(format!(
            "the notes '{}' must hold one rich-text document (a JSON object)",
            path.display()
        )));
    }
    Ok(document.to_string())
}

async fn read(path: &Path) -> Result<String> {
    tokio::fs::read_to_string(path).await.map_err(|error| {
        CliError::Input(format!("cannot read the notes '{}': {error}", path.display()))
    })
}
