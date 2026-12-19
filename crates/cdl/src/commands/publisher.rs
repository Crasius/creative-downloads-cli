//! `cdl publisher`: the publisher profile of your account and the creator registration.
//!
//! The backend replaces the whole profile on update, so `update` loads it first and changes only
//! the fields that were given. The media of an update (the images of the about page, the avatar
//! and the cover) are checked before the first upload and uploaded before the save.

use std::path::PathBuf;

use cdl_api::content::media::MediaKind;
use cdl_api::creator::publisher::{
    self, BIO_MAX_LENGTH, CreatorRegistration, DISPLAY_NAME_MAX_LENGTH, Publisher,
    UpdatePublisherRequest,
};
use cdl_api::creator::{check_length, rich_text};
use cdl_core::{CliError, Result};

use crate::commands::creation::timestamp;
use crate::commands::markdown::{self, MarkdownSource};
use crate::commands::media::{self, FileRef, MarkdownImages, MediaPlan, Uploaded};
use crate::context::Context;
use crate::output::{Human, or_dash};

const UPDATE_HELP: &str = "\
The about page is Markdown with the same images, galleries and embeds as a post body (see
`cdl post create --help` and docs/posts.md). cdl checks every file before the first upload and
uploads before it saves, so a bad path changes nothing.

Examples:
  cdl publisher update --avatar-file me.png --cover-file banner.jpg
  cdl publisher update --about-file about.md --dry-run
  cdl publisher update --no-avatar";

/// The options of `cdl publisher update`.
#[derive(Debug, clap::Args)]
pub struct UpdateArgs {
    /// The short plain-text tagline (at most 2000 characters; empty clears it).
    #[arg(long)]
    bio: Option<String>,
    /// Replace the about page with this Markdown file, for example --about-file about.md.
    #[arg(long, value_name = "FILE")]
    about_file: Option<PathBuf>,
    /// Upload this image as the avatar, for example --avatar-file me.png.
    #[arg(long, value_name = "FILE", conflicts_with = "no_avatar")]
    avatar_file: Option<PathBuf>,
    /// Remove the avatar.
    #[arg(long)]
    no_avatar: bool,
    /// Upload this image as the cover (the banner of the profile), for example --cover-file a.jpg.
    #[arg(long, value_name = "FILE", conflicts_with = "no_cover")]
    cover_file: Option<PathBuf>,
    /// Remove the cover.
    #[arg(long)]
    no_cover: bool,
    /// Check every file and print the planned uploads and the about page; change nothing.
    #[arg(long)]
    dry_run: bool,
}

impl UpdateArgs {
    fn is_empty(&self) -> bool {
        self.bio.is_none()
            && self.about_file.is_none()
            && self.avatar_file.is_none()
            && self.cover_file.is_none()
            && !self.no_avatar
            && !self.no_cover
    }
}

#[derive(Debug, clap::Subcommand)]
pub enum Command {
    /// Show your publisher profile.
    Show {
        /// Print the about page as Markdown instead of the fields.
        #[arg(long)]
        about: bool,
    },
    /// Create your publisher profile; prints the existing one when you have one.
    Create {
        /// The display name (at most 256 characters).
        name: String,
    },
    /// Change your publisher profile; options that are not given keep their value.
    #[command(after_long_help = UPDATE_HELP)]
    Update(UpdateArgs),
    /// Make your account a creator account. Running it again is harmless.
    Register,
}

pub async fn run(command: Command, context: &Context) -> Result<()> {
    let api = context.api();
    match command {
        Command::Show { about } => {
            let profile = mine(context).await?;
            if about {
                let markdown =
                    rich_text::document_to_markdown(&rich_text::from_wire(&profile.about)?);
                return context
                    .output
                    .emit(&profile, |_| Human::Text(markdown.trim_end().to_owned()));
            }
            context.output.emit(&profile, publisher_fields)
        }
        Command::Create { name } => {
            check_length("display name", &name, DISPLAY_NAME_MAX_LENGTH)?;
            let profile = publisher::create(api, name.trim()).await?;
            context.output.emit(&profile, publisher_fields)
        }
        Command::Update(args) => update(args, context).await,
        Command::Register => {
            let registration = publisher::register_creator(api).await?;
            context.output.status(
                "The publisher profile is set up in the background; check it with \
                 `cdl publisher show`.",
            );
            context.output.emit(&registration, registration_text)
        }
    }
}

/// The inputs of an update, read and checked before any upload.
struct Prepared {
    args: UpdateArgs,
    about: Option<MarkdownSource>,
    images: MarkdownImages,
    avatar: Option<FileRef>,
    cover: Option<FileRef>,
    plan: MediaPlan,
}

impl Prepared {
    async fn read(args: UpdateArgs) -> Result<Self> {
        if let Some(bio) = &args.bio {
            check_length("bio", bio, BIO_MAX_LENGTH)?;
        }
        let about = markdown::read(args.about_file.as_deref(), false).await?;
        let mut plan = MediaPlan::default();
        let images = match &about {
            Some(source) => plan.add_markdown(&source.text, &source.base, &source.label).await,
            None => MarkdownImages::default(),
        };
        let avatar = match &args.avatar_file {
            Some(path) => {
                plan.add_file(path, "--avatar-file".to_owned(), Some(MediaKind::Image)).await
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
        Ok(Self { args, about, images, avatar, cover, plan })
    }

    /// The converted about page, with the asset IDs of `uploaded`.
    fn about(&self, uploaded: &Uploaded) -> Result<Option<String>> {
        let Some(source) = &self.about else {
            return Ok(None);
        };
        let media = self.images.media_ids(uploaded);
        let document = rich_text::markdown_to_document(&source.text, &media)
            .map_err(|error| source.locate(error))?;
        Ok(Some(rich_text::to_wire(&document)))
    }

    /// The profile write: the loaded profile with the given options.
    fn request(&self, profile: &Publisher, uploaded: &Uploaded) -> Result<UpdatePublisherRequest> {
        let mut request = UpdatePublisherRequest::keeping(profile);
        if let Some(bio) = &self.args.bio {
            request.bio = (!bio.trim().is_empty()).then(|| bio.clone());
        }
        if let Some(about) = self.about(uploaded)? {
            request.about = about;
        }
        let image = |file: Option<FileRef>, remove: bool, current: Option<uuid::Uuid>| match file {
            Some(file) => Some(uploaded.id(file)),
            None if remove => None,
            None => current,
        };
        request.avatar_media_asset_id =
            image(self.avatar, self.args.no_avatar, request.avatar_media_asset_id);
        request.cover_media_asset_id =
            image(self.cover, self.args.no_cover, request.cover_media_asset_id);
        Ok(request)
    }
}

async fn update(args: UpdateArgs, context: &Context) -> Result<()> {
    if args.is_empty() {
        return Err(CliError::Input(
            "nothing to change; pass --bio, --about-file, --avatar-file, --cover-file, \
             --no-avatar or --no-cover"
                .to_owned(),
        ));
    }
    let dry_run = args.dry_run;
    let prepared = Prepared::read(args).await?;
    let planned_about = prepared.about(&Uploaded::Planned)?;
    if dry_run {
        let about = planned_about.as_deref().map(rich_text::from_wire).transpose()?;
        return media::dry_run::report(context, &prepared.plan, about.as_ref());
    }
    let profile = mine(context).await?;
    let uploaded = media::upload(&prepared.plan, Some(profile.id), context).await?;
    let request = prepared.request(&profile, &uploaded)?;
    let updated = publisher::update(context.api(), &request)
        .await
        .inspect_err(|_| media::warn_unused(context, &prepared.plan))?;
    context.output.emit(&updated, publisher_fields)
}

/// The owned publisher, with a hint when there is none yet (the error keeps its exit code).
async fn mine(context: &Context) -> Result<Publisher> {
    let result = publisher::mine(context.api()).await;
    if let Err(error) = &result
        && error.status() == Some(404)
    {
        context.output.warn(
            "you have no publisher profile yet; run `cdl publisher register`, or \
             `cdl publisher create <name>`",
        );
    }
    result
}

fn publisher_fields(profile: &Publisher) -> Human {
    let members = profile
        .members
        .iter()
        .map(|member| format!("{} ({})", member.user_id, member.role))
        .collect::<Vec<_>>()
        .join(", ");
    Human::Fields(vec![
        ("ID", profile.id.to_string()),
        ("Name", profile.display_name.clone()),
        ("Slug", profile.slug.clone()),
        ("Bio", or_dash(profile.bio.as_deref())),
        ("Avatar", or_dash(profile.avatar_media_asset_id)),
        ("Cover", or_dash(profile.cover_media_asset_id)),
        ("Members", members),
        ("Created", timestamp(profile.created_at)),
    ])
}

fn registration_text(registration: &CreatorRegistration) -> Human {
    Human::Text(format!("The account {} is a creator account.", registration.user_id))
}
