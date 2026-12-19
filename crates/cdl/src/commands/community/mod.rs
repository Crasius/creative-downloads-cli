//! `cdl community`: the communities of your publisher and the creations each one shows.
//!
//! `update` loads the community first and sends only the changed fields as a JSON Patch with the
//! loaded row version, so a concurrent edit in the web editor is refused instead of overwritten.
//! Its media (the images of the about page, the thumbnail and the cover) are checked before the
//! first upload and uploaded before the patch, like a post body.

mod gallery;
mod gallery_edits;
#[cfg(test)]
mod gallery_tests;

use std::path::PathBuf;

use serde::Serialize;
use uuid::Uuid;

use cdl_api::content::media::MediaKind;
use cdl_api::creator::community::{
    self, Community, CommunityChanges, CommunityCreations, CommunityListItem,
    DESCRIPTION_MAX_LENGTH, ImageChange, TITLE_MAX_LENGTH,
};
use cdl_api::creator::{check_length, post as posts, rich_text};
use cdl_core::{CliError, Result};

pub use self::gallery::GalleryCommand;
use crate::commands::creation::timestamp;
use crate::commands::markdown::{self, MarkdownSource};
use crate::commands::media::{self, FileRef, MarkdownImages, MediaPlan, Uploaded};
use crate::commands::post::post_table;
use crate::context::Context;
use crate::output::{Human, or_dash};

const UPDATE_HELP: &str = "\
The about page is Markdown with the same images, galleries and embeds as a post body (see
`cdl post create --help` and docs/posts.md). cdl checks every file before the first upload and
uploads before it saves, so a bad path changes nothing.

Examples:
  cdl community update 2b1c... --about-file about.md --cover-file cover.png
  cdl community update 2b1c... --thumbnail-file logo.webp --dry-run
  cdl community update 2b1c... --no-cover";

/// The options of `cdl community update`.
#[derive(Debug, clap::Args)]
pub struct UpdateArgs {
    /// The community ID (see `cdl community list`).
    id: Uuid,
    /// The new name (at most 256 characters).
    #[arg(long)]
    title: Option<String>,
    /// The new description (at most 2048 characters; empty clears it).
    #[arg(long)]
    description: Option<String>,
    /// Replace the about page with this Markdown file, for example --about-file about.md.
    #[arg(long, value_name = "FILE")]
    about_file: Option<PathBuf>,
    /// Upload this image as the thumbnail, for example --thumbnail-file logo.png.
    #[arg(long, value_name = "FILE", conflicts_with = "no_thumbnail")]
    thumbnail_file: Option<PathBuf>,
    /// Remove the thumbnail.
    #[arg(long)]
    no_thumbnail: bool,
    /// Upload this image as the cover (the banner of the page), for example --cover-file cover.png.
    #[arg(long, value_name = "FILE", conflicts_with = "no_cover")]
    cover_file: Option<PathBuf>,
    /// Remove the cover.
    #[arg(long)]
    no_cover: bool,
    /// Check every file and print the planned uploads and the about page; change nothing.
    #[arg(long)]
    dry_run: bool,
}

#[derive(Debug, clap::Subcommand)]
pub enum Command {
    /// List your communities in their display order.
    List,
    /// Show a community.
    Show {
        /// The community ID (see `cdl community list`).
        id: Uuid,
        /// Print the about page as Markdown instead of the fields.
        #[arg(long)]
        about: bool,
    },
    /// Create a community.
    Create {
        /// The name (at most 256 characters).
        title: String,
        /// The short description (at most 2048 characters).
        #[arg(long)]
        description: Option<String>,
    },
    /// Change a community; options that are not given keep their value.
    #[command(after_long_help = UPDATE_HELP)]
    Update(UpdateArgs),
    /// Delete a community together with all its posts.
    Delete {
        /// The community ID (see `cdl community list`).
        id: Uuid,
        /// Confirm the delete; without it the command refuses.
        #[arg(long)]
        yes: bool,
    },
    /// Put your communities in this order.
    Reorder {
        /// Community IDs, first to last.
        #[arg(required = true, num_args = 1..)]
        ids: Vec<Uuid>,
    },
    /// Manage the creations that a community shows.
    #[command(subcommand)]
    Creation(CreationCommand),
    /// Manage the image galleries of a community page.
    #[command(subcommand)]
    Gallery(GalleryCommand),
    /// List the posts of a community.
    Posts {
        /// The community ID (see `cdl community list`).
        community: Uuid,
    },
}

#[derive(Debug, clap::Subcommand)]
pub enum CreationCommand {
    /// Show one of your creations in the community.
    Add {
        /// The community ID (see `cdl community list`).
        community: Uuid,
        /// The creation ID.
        creation: Uuid,
        /// The place in the list, 0 for the first; the end by default.
        #[arg(long)]
        position: Option<u32>,
    },
    /// Stop showing a creation in the community.
    Remove {
        /// The community ID (see `cdl community list`).
        community: Uuid,
        /// The creation ID.
        creation: Uuid,
    },
    /// Put the creations of the community in this order.
    Reorder {
        /// The community ID (see `cdl community list`).
        community: Uuid,
        /// Creation IDs, first to last.
        #[arg(required = true, num_args = 1..)]
        creations: Vec<Uuid>,
    },
}

#[derive(Debug, Serialize)]
struct Deleted {
    id: Uuid,
}

pub async fn run(command: Command, context: &Context) -> Result<()> {
    let api = context.api();
    match command {
        Command::List => {
            let items = community::list(api).await?;
            context.output.emit(&items, |items| list_table(items))
        }
        Command::Show { id, about } => {
            let loaded = community::get(api, id).await?;
            if about {
                let markdown =
                    rich_text::document_to_markdown(&rich_text::from_wire(&loaded.about)?);
                return context
                    .output
                    .emit(&loaded, |_| Human::Text(markdown.trim_end().to_owned()));
            }
            context.output.emit(&loaded, community_fields)
        }
        Command::Create { title, description } => {
            check_length("name", &title, TITLE_MAX_LENGTH)?;
            if let Some(description) = &description {
                check_length("description", description, DESCRIPTION_MAX_LENGTH)?;
            }
            let created = community::create(api, &title, description.as_deref()).await?;
            context.output.emit(&created, community_fields)
        }
        Command::Update(args) => update(args, context).await,
        Command::Delete { id, yes } => {
            if !yes {
                let count = community::post_count(api, id).await?.post_count;
                return Err(CliError::Input(format!(
                    "deleting the community {id} also deletes its {count} posts and cannot be \
                     undone; pass --yes to delete it"
                )));
            }
            community::delete(api, id).await?;
            context.output.emit(&Deleted { id }, |deleted| {
                Human::Text(format!("Deleted the community {}.", deleted.id))
            })
        }
        Command::Reorder { ids } => {
            let items = community::reorder(api, &ids).await?;
            context.output.emit(&items, |items| list_table(items))
        }
        Command::Creation(command) => run_creation(command, context).await,
        Command::Gallery(command) => gallery::run(command, context).await,
        Command::Posts { community } => {
            let items = posts::list(api, Some(community)).await?;
            context.output.emit(&items, |items| post_table(items))
        }
    }
}

async fn run_creation(command: CreationCommand, context: &Context) -> Result<()> {
    let api = context.api();
    let creations = match command {
        CreationCommand::Add { community, creation, position } => {
            community::attach_creation(api, community, creation, position).await?
        }
        CreationCommand::Remove { community, creation } => {
            community::detach_creation(api, community, creation).await?
        }
        CreationCommand::Reorder { community, creations } => {
            community::reorder_creations(api, community, &creations).await?
        }
    };
    context.output.emit(&creations, creation_table)
}

/// The inputs of an update, read and checked before any upload.
struct Prepared {
    args: UpdateArgs,
    about: Option<MarkdownSource>,
    images: MarkdownImages,
    thumbnail: Option<FileRef>,
    cover: Option<FileRef>,
    plan: MediaPlan,
}

impl Prepared {
    async fn read(args: UpdateArgs) -> Result<Self> {
        if let Some(title) = &args.title {
            check_length("name", title, TITLE_MAX_LENGTH)?;
        }
        if let Some(description) = &args.description {
            check_length("description", description, DESCRIPTION_MAX_LENGTH)?;
        }
        let about = markdown::read(args.about_file.as_deref(), false).await?;
        let mut plan = MediaPlan::default();
        let images = match &about {
            Some(source) => plan.add_markdown(&source.text, &source.base, &source.label).await,
            None => MarkdownImages::default(),
        };
        let thumbnail = match &args.thumbnail_file {
            Some(path) => {
                plan.add_file(path, "--thumbnail-file".to_owned(), Some(MediaKind::Image)).await
            }
            None => None,
        };
        let cover = match &args.cover_file {
            Some(path) => {
                plan.add_file(path, "--cover-file".to_owned(), Some(MediaKind::Image)).await
            }
            None => None,
        };
        plan.check()?;
        Ok(Self { args, about, images, thumbnail, cover, plan })
    }

    /// The patch, with the asset IDs of `uploaded`.
    fn changes(&self, uploaded: &Uploaded) -> Result<CommunityChanges> {
        let about = match &self.about {
            Some(source) => {
                let media = self.images.media_ids(uploaded);
                let document = rich_text::markdown_to_document(&source.text, &media)
                    .map_err(|error| source.locate(error))?;
                Some(rich_text::to_wire(&document))
            }
            None => None,
        };
        let image = |file: Option<FileRef>, remove: bool| match file {
            Some(file) => Some(ImageChange::Set(uploaded.id(file))),
            None => remove.then_some(ImageChange::Remove),
        };
        Ok(CommunityChanges {
            title: self.args.title.clone(),
            description: self.args.description.clone(),
            about,
            thumbnail: image(self.thumbnail, self.args.no_thumbnail),
            cover: image(self.cover, self.args.no_cover),
            galleries: None,
        })
    }
}

async fn update(args: UpdateArgs, context: &Context) -> Result<()> {
    let (id, dry_run) = (args.id, args.dry_run);
    let prepared = Prepared::read(args).await?;
    let planned = prepared.changes(&Uploaded::Planned)?;
    if planned.is_empty() {
        return Err(CliError::Input(
            "nothing to change; pass --title, --description, --about-file, --thumbnail-file, \
             --cover-file, --no-thumbnail or --no-cover"
                .to_owned(),
        ));
    }
    if dry_run {
        let about = planned.about.as_deref().map(rich_text::from_wire).transpose()?;
        return media::dry_run::report(context, &prepared.plan, about.as_ref());
    }
    let api = context.api();
    let loaded = community::get(api, id).await?;
    let uploaded = media::upload(&prepared.plan, Some(loaded.publisher_id), context).await?;
    let changes = prepared.changes(&uploaded)?;
    let updated = community::update(api, id, &changes, loaded.row_version)
        .await
        .map_err(|error| explain_conflict(error, "community"))
        .inspect_err(|_| media::warn_unused(context, &prepared.plan))?;
    context.output.emit(&updated, community_fields)
}

/// Uploads the files of `plan` in the name of the publisher of `community`, which keeps only
/// media that its publisher holds. Loads the community only when there is a file to upload.
pub(crate) async fn upload_for(
    context: &Context,
    community: Uuid,
    plan: &MediaPlan,
) -> Result<Uploaded> {
    if plan.is_empty() {
        return media::upload(plan, None, context).await;
    }
    let loaded = community::get(context.api(), community).await?;
    media::upload(plan, Some(loaded.publisher_id), context).await
}

/// Rewrites the refusal of a stale edit (HTTP 409 or 412) into what to do; the exit code stays 6.
pub(super) fn explain_conflict(error: CliError, subject: &str) -> CliError {
    let CliError::Api(mut failure) = error else {
        return error;
    };
    if matches!(failure.status, 409 | 412) {
        failure.detail = format!(
            "someone saved the {subject} while cdl was changing it (for example in the Studio); \
             nothing was changed. Run the command again: it starts from the new version"
        );
    }
    CliError::Api(failure)
}

fn list_table(items: &[CommunityListItem]) -> Human {
    Human::Table {
        headers: vec!["ID", "Name", "Slug", "Description"],
        rows: items
            .iter()
            .map(|item| {
                vec![
                    item.id.to_string(),
                    item.title.clone(),
                    item.slug.clone(),
                    or_dash(item.description.as_deref()),
                ]
            })
            .collect(),
    }
}

fn community_fields(community: &Community) -> Human {
    Human::Fields(vec![
        ("ID", community.id.to_string()),
        ("Name", community.title.clone()),
        ("Slug", community.slug.clone()),
        ("Publisher", community.publisher_slug.clone()),
        ("Description", or_dash(community.description.as_deref())),
        ("Creations", community.creation_ids.len().to_string()),
        ("Thumbnail", or_dash(community.thumbnail_media_asset_id)),
        ("Cover", or_dash(community.cover_media_asset_id)),
        ("Galleries", community.galleries.len().to_string()),
        ("Created", timestamp(community.created_at)),
        ("Modified", or_dash(community.modified_at.map(timestamp))),
    ])
}

fn creation_table(creations: &CommunityCreations) -> Human {
    Human::Table {
        headers: vec!["Position", "Creation"],
        rows: (0_usize..)
            .zip(&creations.creation_ids)
            .map(|(position, id)| vec![position.to_string(), id.clone()])
            .collect(),
    }
}
