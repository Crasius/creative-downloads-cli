//! `cdl community gallery`: the image galleries of a community page.
//!
//! The backend stores the galleries as one field of the community. Every command therefore loads
//! the community, changes its gallery list here and patches the whole list with the loaded row
//! version (`If-Match`). When someone saved the community in between, for example in the Studio,
//! the patch fails with exit code 6 and nothing changes. The edits themselves live in
//! `gallery_edits.rs`.
//!
//! Files given to `create` and `add` are checked and uploaded after the community and the
//! gallery are found, and before the patch.

use std::path::PathBuf;

use uuid::Uuid;

use cdl_api::content::media::MediaKind;
use cdl_api::creator::check_length;
use cdl_api::creator::community::{
    self, CommunityChanges, CommunityGallery, GALLERY_TITLE_MAX_LENGTH,
};
use cdl_core::{CliError, Result};

use super::explain_conflict;
use super::gallery_edits::{
    add, create, find, remove, renumber, reorder_galleries, reorder_images, set_main,
};
use crate::commands::media::{self, MediaPlan};
use crate::context::Context;
use crate::output::Human;

const GALLERY_HELP: &str = "\
A gallery is named by its ID or by its title (case does not matter). An image is a file, which
cdl uploads first, or the asset ID of uploaded media (as `cdl media upload` prints it, also in the
form /media/<asset ID>).

Every command loads the community, changes the galleries and saves them with the loaded version.
When someone saved the community in between (for example in the Studio), the command fails with
exit code 6 and changes nothing; run it again.

Examples:
  cdl community gallery create 2b1c... \"Screenshots\" --main shots/*.png
  cdl community gallery add 2b1c... Screenshots new-boss.gif --position 0
  cdl community gallery list 2b1c... --gallery Screenshots
  cdl community gallery reorder 2b1c... --gallery Screenshots 7f3e... 1a2b... 9c8d...
  cdl community gallery remove 2b1c... Screenshots 7f3e...
  cdl community gallery set-main 2b1c... \"Concept art\"
  cdl community gallery delete 2b1c... \"Concept art\" --yes";

#[derive(Debug, clap::Subcommand)]
#[command(after_long_help = GALLERY_HELP)]
pub enum GalleryCommand {
    /// List the galleries of a community, or the images of one gallery.
    #[command(after_long_help = GALLERY_HELP)]
    List {
        /// The community ID (see `cdl community list`).
        community: Uuid,
        /// List the images of this gallery (ID or title), for example --gallery Screenshots.
        #[arg(long)]
        gallery: Option<String>,
    },
    /// Create a gallery, optionally with images.
    #[command(after_long_help = GALLERY_HELP)]
    Create {
        /// The community ID (see `cdl community list`).
        community: Uuid,
        /// The title (at most 128 characters).
        title: String,
        /// Make it the main gallery of the community page.
        #[arg(long)]
        main: bool,
        /// Image files or asset IDs, in display order.
        #[arg(value_name = "IMAGE")]
        images: Vec<String>,
    },
    /// Add images to a gallery: files (uploaded first) or asset IDs.
    #[command(after_long_help = GALLERY_HELP)]
    Add {
        /// The community ID (see `cdl community list`).
        community: Uuid,
        /// The gallery ID or title.
        gallery: String,
        /// Image files or asset IDs, in display order.
        #[arg(required = true, num_args = 1.., value_name = "IMAGE")]
        images: Vec<String>,
        /// Insert at this place, 0 for the first; the end by default. Example: --position 0.
        #[arg(long)]
        position: Option<usize>,
    },
    /// Remove images from a gallery.
    #[command(after_long_help = GALLERY_HELP)]
    Remove {
        /// The community ID (see `cdl community list`).
        community: Uuid,
        /// The gallery ID or title.
        gallery: String,
        /// The asset IDs to remove (see `cdl community gallery list --gallery`).
        #[arg(required = true, num_args = 1.., value_name = "ASSET_ID", value_parser = parse_asset)]
        assets: Vec<Uuid>,
    },
    /// Put the galleries, or with --gallery the images of one gallery, in this order.
    #[command(after_long_help = GALLERY_HELP)]
    Reorder {
        /// The community ID (see `cdl community list`).
        community: Uuid,
        /// Reorder the images of this gallery, for example --gallery Screenshots.
        #[arg(long)]
        gallery: Option<String>,
        /// Every gallery ID (or every asset ID of the gallery), first to last.
        #[arg(required = true, num_args = 1.., value_name = "ID", value_parser = parse_asset)]
        ids: Vec<Uuid>,
    },
    /// Make a gallery the main gallery of the community page.
    #[command(after_long_help = GALLERY_HELP)]
    SetMain {
        /// The community ID (see `cdl community list`).
        community: Uuid,
        /// The gallery ID or title.
        gallery: String,
    },
    /// Delete a gallery. Its images stay uploaded and can be used again for 24 hours.
    #[command(after_long_help = GALLERY_HELP)]
    Delete {
        /// The community ID (see `cdl community list`).
        community: Uuid,
        /// The gallery ID or title.
        gallery: String,
        /// Confirm the delete; without it the command refuses.
        #[arg(long)]
        yes: bool,
    },
}

/// An image argument: uploaded media, or a file to upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ImageArg {
    Asset(Uuid),
    File(PathBuf),
}

impl ImageArg {
    pub(super) fn parse(text: &str) -> Self {
        parse_asset(text).map_or_else(|_| Self::File(PathBuf::from(text)), Self::Asset)
    }
}

/// An asset ID, also in the form `/media/<ID>` that a post body uses.
fn parse_asset(text: &str) -> std::result::Result<Uuid, String> {
    let id = text.strip_prefix("/media/").unwrap_or(text);
    Uuid::parse_str(id).map_err(|error| format!("not an asset ID: {error}"))
}

pub async fn run(command: GalleryCommand, context: &Context) -> Result<()> {
    let api = context.api();
    match command {
        GalleryCommand::List { community, gallery } => {
            let loaded = community::get(api, community).await?;
            let Some(key) = gallery else {
                return context.output.emit(&loaded.galleries, |galleries| table(galleries));
            };
            let index = find(&loaded.galleries, &key)?;
            let images =
                loaded.galleries.get(index).map(|gallery| gallery.image_media_asset_ids.clone());
            context.output.emit(&images.unwrap_or_default(), |images| image_table(images))
        }
        GalleryCommand::Create { community, title, main, images } => {
            check_length("gallery title", &title, GALLERY_TITLE_MAX_LENGTH)?;
            if title.trim().is_empty() {
                return Err(CliError::Input("a gallery needs a title".to_owned()));
            }
            let assets = resolve_images(context, community, &images).await?;
            edit(context, community, assets.plan(), |galleries| {
                create(galleries, &title, main, assets.ids());
                Ok(())
            })
            .await
        }
        GalleryCommand::Add { community, gallery, images, position } => {
            let loaded = community::get(api, community).await?;
            find(&loaded.galleries, &gallery)?;
            let assets = resolve_images(context, community, &images).await?;
            edit(context, community, assets.plan(), |galleries| {
                let index = find(galleries, &gallery)?;
                add(galleries, index, assets.ids(), position)
            })
            .await
        }
        GalleryCommand::Remove { community, gallery, assets } => {
            edit(context, community, &MediaPlan::default(), |galleries| {
                let index = find(galleries, &gallery)?;
                remove(galleries, index, &assets)
            })
            .await
        }
        GalleryCommand::Reorder { community, gallery, ids } => {
            edit(context, community, &MediaPlan::default(), |galleries| match &gallery {
                Some(key) => {
                    let index = find(galleries, key)?;
                    reorder_images(galleries, index, &ids)
                }
                None => reorder_galleries(galleries, &ids),
            })
            .await
        }
        GalleryCommand::SetMain { community, gallery } => {
            edit(context, community, &MediaPlan::default(), |galleries| {
                let index = find(galleries, &gallery)?;
                set_main(galleries, index);
                Ok(())
            })
            .await
        }
        GalleryCommand::Delete { community, gallery, yes } => {
            edit(context, community, &MediaPlan::default(), |galleries| {
                let index = find(galleries, &gallery)?;
                if !yes {
                    let title = galleries.get(index).map(|gallery| gallery.title.as_str());
                    return Err(CliError::Input(format!(
                        "deleting the gallery \"{}\" removes it from the community page; pass \
                         --yes to delete it",
                        title.unwrap_or_default()
                    )));
                }
                galleries.remove(index);
                Ok(())
            })
            .await
        }
    }
}

/// The asset IDs of the image arguments, with the files uploaded.
struct ResolvedImages {
    plan: MediaPlan,
    ids: Vec<Uuid>,
}

impl ResolvedImages {
    fn plan(&self) -> &MediaPlan {
        &self.plan
    }

    fn ids(&self) -> &[Uuid] {
        &self.ids
    }
}

/// Checks every file argument, then uploads the files.
async fn resolve_images(
    context: &Context,
    community: Uuid,
    images: &[String],
) -> Result<ResolvedImages> {
    let mut plan = MediaPlan::default();
    let mut arguments = Vec::new();
    for image in images {
        let argument = match ImageArg::parse(image) {
            ImageArg::Asset(id) => Ok(id),
            ImageArg::File(path) => {
                Err(plan.add_file(&path, image.clone(), Some(MediaKind::Image)).await)
            }
        };
        arguments.push(argument);
    }
    plan.check()?;
    let uploaded = super::upload_for(context, community, &plan).await?;
    let ids = arguments
        .into_iter()
        .filter_map(|argument| match argument {
            Ok(id) => Some(id),
            Err(file) => file.map(|file| uploaded.id(file)),
        })
        .collect();
    Ok(ResolvedImages { plan, ids })
}

/// Loads the community, applies `change` to its galleries and patches them with `If-Match`.
async fn edit(
    context: &Context,
    id: Uuid,
    plan: &MediaPlan,
    change: impl FnOnce(&mut Vec<CommunityGallery>) -> Result<()>,
) -> Result<()> {
    let api = context.api();
    let loaded = community::get(api, id).await?;
    let mut galleries = loaded.galleries;
    change(&mut galleries).inspect_err(|_| media::warn_unused(context, plan))?;
    renumber(&mut galleries);
    let changes = CommunityChanges { galleries: Some(galleries), ..CommunityChanges::default() };
    let updated = community::update(api, id, &changes, loaded.row_version)
        .await
        .map_err(|error| explain_conflict(error, "community"))
        .inspect_err(|_| media::warn_unused(context, plan))?;
    context.output.emit(&updated.galleries, |galleries| table(galleries))
}

fn table(galleries: &[CommunityGallery]) -> Human {
    Human::Table {
        headers: vec!["Position", "ID", "Title", "Main", "Images"],
        rows: (0_usize..)
            .zip(galleries)
            .map(|(position, gallery)| {
                vec![
                    position.to_string(),
                    gallery.id.to_string(),
                    gallery.title.clone(),
                    if gallery.is_main { "yes" } else { "no" }.to_owned(),
                    gallery.image_media_asset_ids.len().to_string(),
                ]
            })
            .collect(),
    }
}

fn image_table(images: &[Uuid]) -> Human {
    Human::Table {
        headers: vec!["Position", "Asset ID"],
        rows: (0_usize..)
            .zip(images)
            .map(|(position, id)| vec![position.to_string(), id.to_string()])
            .collect(),
    }
}
