//! `cdl post`: write, publish and manage community posts.
//!
//! A post body is a Markdown file (or stdin) that `cdl_api::creator::rich_text` converts to the
//! editor's document format, or a rich-text JSON document (`--body-json`). `create` and `update`
//! share [`PostFields`]: both load the post, apply only the options that were given and save the
//! whole draft with the loaded row version, so a field that the command line does not name keeps
//! its value. `apply` (module `apply`) reads the same fields from the front matter of a Markdown
//! file and finds the post by its key, for pipelines that run again.
//!
//! The media of a post (body images and `--cover-file`) go through one `MediaPlan` (see
//! `save.rs`): every file is checked and the body is converted with placeholder IDs before the
//! first upload, then the files upload, and only then is the draft created and saved. A bad path
//! or a bad body therefore changes nothing on the server. Tier names, a collection title and the
//! publish result resolve before that check too (`resolve.rs`).

use std::path::PathBuf;

use serde::Serialize;
use time::OffsetDateTime;
use uuid::Uuid;

mod apply;
#[cfg(test)]
mod apply_tests;
mod draft;
#[cfg(test)]
mod draft_tests;
mod help;
mod resolve;
mod save;

use cdl_api::creator::check_length;
use cdl_api::creator::post::{self, Post, PostAccess, PostListItem, PostStatus, TITLE_MAX_LENGTH};
use cdl_api::creator::rich_text;
use cdl_core::{CliError, Result};

use self::draft::{Edits, Origin};
use self::help::{APPLY_HELP, BODY_HELP, CREATE_HELP, UPDATE_HELP};
use self::save::{Prepared, Start, blank_post, create_and_save};
use crate::commands::creation::timestamp;
use crate::commands::media;
use crate::context::Context;
use crate::output::{Human, or_dash};

#[derive(Debug, clap::Subcommand)]
pub enum Command {
    /// List your posts (at most 100).
    List {
        /// Only the posts of this community.
        #[arg(long, value_name = "ID")]
        community: Option<Uuid>,
    },
    /// Show a post.
    Show {
        /// The post ID (see `cdl post list`).
        id: Uuid,
        /// Print the draft body as Markdown instead of the fields.
        #[arg(long)]
        body: bool,
    },
    /// Create a post in a community, optionally with a body, and publish it.
    #[command(after_long_help = format!("{BODY_HELP}\n\n{CREATE_HELP}"))]
    Create {
        /// The community that the post belongs to.
        #[arg(long, value_name = "ID")]
        community: Uuid,
        /// The title (at most 256 characters).
        #[arg(long)]
        title: String,
        #[command(flatten)]
        fields: PostFields,
    },
    /// Change a post; options that are not given keep their value.
    #[command(after_long_help = format!("{BODY_HELP}\n\n{UPDATE_HELP}"))]
    Update {
        /// The post ID (see `cdl post list`).
        id: Uuid,
        /// The new title (at most 256 characters).
        #[arg(long)]
        title: Option<String>,
        /// Move the post to another of your communities.
        #[arg(long, value_name = "ID")]
        community: Option<Uuid>,
        #[command(flatten)]
        fields: PostFields,
    },
    /// Create or change the post of a Markdown file with front matter, found by its key.
    #[command(after_long_help = format!("{APPLY_HELP}\n\n{BODY_HELP}"))]
    Apply(apply::Args),
    /// Publish the saved draft (again, for a post that is public already).
    Publish {
        /// The post ID (see `cdl post list`).
        id: Uuid,
    },
    /// Take a post off the public pages; it becomes a draft.
    Unpublish {
        /// The post ID (see `cdl post list`).
        id: Uuid,
    },
    /// Delete a post.
    Delete {
        /// The post ID (see `cdl post list`).
        id: Uuid,
        /// Confirm the delete; without it the command refuses.
        #[arg(long)]
        yes: bool,
    },
}

/// The draft fields that `create` and `update` share. `apply` fills them from front matter.
#[derive(Debug, Default, clap::Args)]
#[expect(clippy::struct_excessive_bools, reason = "independent command line switches")]
pub struct PostFields {
    /// Read the Markdown body from this file.
    #[arg(long, value_name = "FILE", conflicts_with_all = ["stdin", "body_json"])]
    file: Option<PathBuf>,
    /// Read the Markdown body from stdin.
    #[arg(long, conflicts_with = "body_json")]
    stdin: bool,
    /// Read the body from a rich-text JSON document (the Studio editor format).
    #[arg(long, value_name = "FILE")]
    body_json: Option<PathBuf>,
    /// Your key of the post: 1 to 100 characters of a-z, 0-9, '-', '_' and '.', unique in the
    /// community. `cdl post apply` finds the post by it.
    #[arg(long)]
    key: Option<String>,
    /// The teaser text of post cards (at most 512 characters; empty clears it).
    #[arg(long)]
    excerpt: Option<String>,
    /// Members only: everything, or everything below the paywall marker.
    #[arg(long, conflicts_with = "public")]
    members_only: bool,
    /// Everyone can read the post, except below a paywall marker.
    #[arg(long)]
    public: bool,
    /// Members of this tier only, a tier title or ID (repeatable; replaces the tiers). Without a
    /// tier, any member can read.
    #[arg(long = "tier", value_name = "TIER", conflicts_with = "no_tiers")]
    tiers: Vec<String>,
    /// Let any member read again.
    #[arg(long)]
    no_tiers: bool,
    /// A tag of the post (repeatable; replaces the tags).
    #[arg(long = "tag", value_name = "TAG", conflicts_with = "no_tags")]
    tags: Vec<String>,
    /// Remove every tag.
    #[arg(long)]
    no_tags: bool,
    /// Put the post into a collection of its community, by title or ID.
    #[arg(long, value_name = "COLLECTION", conflicts_with = "no_collection")]
    collection: Option<String>,
    /// Take the post out of its collection.
    #[arg(long)]
    no_collection: bool,
    /// Publish the draft at this time (RFC 3339, for example 2026-12-24T18:00:00Z).
    #[arg(long, value_name = "TIME", value_parser = parse_time, conflicts_with_all = ["no_schedule", "publish"])]
    schedule: Option<OffsetDateTime>,
    /// Cancel the scheduled publish.
    #[arg(long)]
    no_schedule: bool,
    /// Mail the post to the community when it is first published (the default for a new post).
    #[arg(long, conflicts_with = "no_mail")]
    mail: bool,
    /// Do not mail the post to the community.
    #[arg(long)]
    no_mail: bool,
    /// Let readers comment (the default for a new post).
    #[arg(long, conflicts_with = "no_comments")]
    comments: bool,
    /// Close the comments.
    #[arg(long)]
    no_comments: bool,
    /// Link a creation of yours: the post links to it and shows its download card.
    #[arg(long, value_name = "ID", conflicts_with = "unlink_creation")]
    creation: Option<Uuid>,
    /// Link a variant of the creation.
    #[arg(long, value_name = "ID", conflicts_with = "unlink_creation")]
    variant: Option<Uuid>,
    /// Link a version of the variant by its ID; it must be the live version of the variant.
    #[arg(long, value_name = "ID", conflicts_with = "unlink_creation")]
    package: Option<Uuid>,
    /// Remove the creation link.
    #[arg(long)]
    unlink_creation: bool,
    /// Do not add a download card for the linked creation.
    #[arg(long)]
    no_download_card: bool,
    /// The result file of `cdl -o json publish`, for `<!-- download package="last" -->`.
    #[arg(long, value_name = "FILE", env = "CDL_PUBLISH_RESULT")]
    publish_result: Option<PathBuf>,
    /// The cover image, as the asset ID of uploaded media (see `cdl media upload`).
    #[arg(long, value_name = "ASSET_ID", conflicts_with_all = ["no_cover", "cover_file"])]
    cover: Option<Uuid>,
    /// Upload this image as the cover, for example --cover-file cover.png.
    #[arg(long, value_name = "FILE", conflicts_with = "no_cover")]
    cover_file: Option<PathBuf>,
    /// Remove the cover image.
    #[arg(long)]
    no_cover: bool,
    /// Check the body and every image, print the planned uploads and blocks, and stop.
    #[arg(long)]
    dry_run: bool,
    /// Promote the post on the community page.
    #[arg(long, conflicts_with = "no_promote")]
    promote: bool,
    /// Stop promoting the post.
    #[arg(long)]
    no_promote: bool,
    /// Publish the post after the save.
    #[arg(long)]
    publish: bool,
}

/// An RFC 3339 time with an offset, for example 2026-12-24T18:00:00Z, cut to whole seconds as
/// the server stores it.
pub(crate) fn parse_time(text: &str) -> std::result::Result<OffsetDateTime, String> {
    let time = OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339)
        .map_err(|error| format!("{error}; write an RFC 3339 time such as 2026-12-24T18:00:00Z"))?;
    Ok(time.replace_nanosecond(0).unwrap_or(time))
}

pub async fn run(command: Command, context: &Context) -> Result<()> {
    let api = context.api();
    match command {
        Command::List { community } => {
            let items = post::list(api, community).await?;
            context.output.emit(&items, |items| post_table(items))
        }
        Command::Show { id, body } => {
            let loaded = post::get(api, id).await?;
            if body {
                let document = rich_text::from_wire(&loaded.body)?;
                let markdown = rich_text::document_to_markdown(&document);
                return context
                    .output
                    .emit(&loaded, |_| Human::Text(markdown.trim_end().to_owned()));
            }
            context.output.emit(&loaded, post_fields)
        }
        Command::Create { community, title, fields } => {
            create(context, community, &title, &fields).await
        }
        Command::Update { id, title, community, fields } => {
            update(context, id, Edits { title, community }, &fields).await
        }
        Command::Apply(args) => apply::run(args, context).await,
        Command::Publish { id } => {
            let published = post::publish(api, id).await?;
            context.output.emit(&published, post_fields)
        }
        Command::Unpublish { id } => {
            let draft = post::unpublish(api, id).await?;
            context.output.emit(&draft, post_fields)
        }
        Command::Delete { id, yes } => {
            if !yes {
                let loaded = post::get(api, id).await?;
                return Err(CliError::Input(format!(
                    "deleting the post \"{}\" cannot be undone; pass --yes to delete it",
                    loaded.title
                )));
            }
            post::delete(api, id).await?;
            context.output.emit(&Deleted { id }, |deleted| {
                Human::Text(format!("Deleted the post {}.", deleted.id))
            })
        }
    }
}

async fn create(
    context: &Context,
    community: Uuid,
    title: &str,
    fields: &PostFields,
) -> Result<()> {
    check_length("title", title, TITLE_MAX_LENGTH)?;
    let prepared = Prepared::read(fields).await?;
    let lookups = resolve::lookups(context, Some(community), fields, prepared.needs()).await?;
    let start =
        Start { edits: Edits::default(), fields, origin: Origin::Created, lookups: &lookups };
    let blank = blank_post(title, community);
    let planned = prepared.check(&start, &blank)?;
    if fields.dry_run {
        return prepared.report(context, &blank, &planned);
    }
    let uploaded =
        crate::commands::community::upload_for(context, community, &prepared.plan).await?;
    let saved = create_and_save(context, title, community, &start, &prepared, &uploaded)
        .await
        .inspect_err(|_| media::warn_unused(context, &prepared.plan))?;
    context.output.emit(&saved, post_fields)
}

async fn update(context: &Context, id: Uuid, edits: Edits, fields: &PostFields) -> Result<()> {
    let loaded = post::get(context.api(), id).await?;
    let prepared = Prepared::read(fields).await?;
    let community = edits.community.or(loaded.community_id);
    let lookups = resolve::lookups(context, community, fields, prepared.needs()).await?;
    let start = Start { edits, fields, origin: Origin::Existing, lookups: &lookups };
    let planned = prepared.check(&start, &loaded)?;
    if fields.dry_run {
        return prepared.report(context, &loaded, &planned);
    }
    let uploaded = media::upload(&prepared.plan, Some(loaded.publisher_id), context).await?;
    let saved = start
        .run(context, loaded, &prepared, &uploaded)
        .await
        .inspect_err(|_| media::warn_unused(context, &prepared.plan))?;
    context.output.emit(&saved, post_fields)
}

#[derive(Debug, Serialize)]
struct Deleted {
    id: Uuid,
}

pub(crate) fn post_table(items: &[PostListItem]) -> Human {
    Human::Table {
        headers: vec!["ID", "Title", "Status", "Access", "Published"],
        rows: items
            .iter()
            .map(|item| {
                vec![
                    item.id.to_string(),
                    item.title.clone(),
                    status_label(item.status).to_owned(),
                    access_label(item.access).to_owned(),
                    or_dash(item.published_at.map(timestamp)),
                ]
            })
            .collect(),
    }
}

fn post_fields(post: &Post) -> Human {
    let list = |values: &[String]| (!values.is_empty()).then(|| values.join(", "));
    let switch = |on: bool| if on { "yes" } else { "no" }.to_owned();
    Human::Fields(vec![
        ("ID", post.id.to_string()),
        ("Key", or_dash(post.key.value.as_deref())),
        ("Title", post.title.clone()),
        ("Slug", post.slug.clone()),
        ("Status", status_label(post.status).to_owned()),
        ("Access", access_label(post.access).to_owned()),
        ("Tiers", or_dash(list(&post.required_tier_ids))),
        ("Excerpt", or_dash(post.excerpt.as_deref())),
        ("Tags", or_dash(list(&post.tags))),
        ("Community", or_dash(post.community_id)),
        ("Collection", or_dash(post.collection_id)),
        ("Creation", or_dash(post.creation_id.as_deref())),
        ("Variant", or_dash(post.variant_id)),
        ("Version ID", or_dash(post.package_id)),
        ("Cover", or_dash(post.cover_media_asset_id)),
        ("Promoted", switch(post.is_promoted)),
        ("Comments", switch(post.comments_enabled)),
        ("Mail", switch(post.send_mail)),
        ("Scheduled", or_dash(post.scheduled_publish_at.map(timestamp))),
        ("Published", or_dash(post.published_at.map(timestamp))),
        ("Modified", or_dash(post.modified_at.map(timestamp))),
    ])
}

fn status_label(status: PostStatus) -> &'static str {
    match status {
        PostStatus::Blank => "blank",
        PostStatus::Draft => "draft",
        PostStatus::Published => "published",
        PostStatus::Unknown => "unknown",
    }
}

fn access_label(access: PostAccess) -> &'static str {
    match access {
        PostAccess::Public => "public",
        PostAccess::Members => "members",
        PostAccess::Unknown => "unknown",
    }
}
