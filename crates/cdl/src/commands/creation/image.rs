//! `cdl creation image`: the header, cover and thumbnail image of a creation.

use std::path::PathBuf;

use uuid::Uuid;

use cdl_api::content::images::{self, ImageKind};
use cdl_core::{CliError, Result};

use super::confirm_delete;
use crate::context::Context;
use crate::output::{Human, bytes};

#[derive(Debug, clap::Subcommand)]
pub enum ImageCommand {
    /// Upload an image (JPEG, PNG or WebP); it replaces the current one.
    Set {
        /// The creation ID.
        id: Uuid,
        /// Which image.
        #[arg(value_enum)]
        kind: ImageKindArg,
        /// The image file.
        file: PathBuf,
    },
    /// Remove an image.
    Remove {
        /// The creation ID.
        id: Uuid,
        /// Which image.
        #[arg(value_enum)]
        kind: ImageKindArg,
        /// Confirm the delete.
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum ImageKindArg {
    /// A 16:9 banner, at least 1280x720, at most 5 MiB.
    Header,
    /// A 2:3 portrait, at least 400x600, at most 5 MiB.
    Cover,
    /// A small 2:3 portrait, at most 500 KiB.
    Thumbnail,
}

impl From<ImageKindArg> for ImageKind {
    fn from(kind: ImageKindArg) -> Self {
        match kind {
            ImageKindArg::Header => Self::Header,
            ImageKindArg::Cover => Self::Cover,
            ImageKindArg::Thumbnail => Self::Thumbnail,
        }
    }
}

pub async fn run(command: ImageCommand, context: &Context) -> Result<()> {
    let api = context.api();
    match command {
        ImageCommand::Set { id, kind, file } => {
            let kind = ImageKind::from(kind);
            // The size check before the read keeps a wrong, large file out of memory.
            let size = tokio::fs::metadata(&file).await?.len();
            if size > kind.max_bytes() {
                return Err(CliError::Input(format!(
                    "a {kind} image can have at most {}; {} has {}",
                    bytes(kind.max_bytes()),
                    file.display(),
                    bytes(size)
                )));
            }
            let image_bytes = tokio::fs::read(&file).await?;
            let file_name = file
                .file_name()
                .map_or_else(|| "image".to_owned(), |name| name.to_string_lossy().into_owned());
            let uploaded = images::upload(api, id, kind, &file_name, image_bytes).await?;
            context.output.emit(&uploaded, |_| Human::Text(format!("Uploaded the {kind} image.")))
        }
        ImageCommand::Remove { id, kind, yes } => {
            let kind = ImageKind::from(kind);
            confirm_delete(yes, &format!("{kind} image"))?;
            images::remove(api, id, kind).await?;
            let removed = serde_json::json!({ "id": id, "image": kind, "removed": true });
            context.output.emit(&removed, |_| Human::Text(format!("Removed the {kind} image.")))
        }
    }
}
