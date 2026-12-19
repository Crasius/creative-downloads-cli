//! `cdl post apply <file.md>`: the post of a pipeline, created on the first run and changed on
//! every later run.
//!
//! The name follows `kubectl apply`: the file states what the post should be, and the command
//! finds the post by its `key` in the community and makes it so. The flow:
//!
//! 1. Parse the front matter and check every field, the body and every media file.
//! 2. Look the post up by its key; read the community (it names the publisher that holds the
//!    uploads and the slugs of the public address), the tiers, the collection and the publish
//!    result that the file names.
//! 3. Match the planned media against the media that the post holds already (`reuse.rs`).
//! 4. Convert with placeholder IDs; `--dry-run` reports here and stops.
//! 5. Upload the rest, create the post when the key is new, and save it with the loaded row version
//!    only when the save changes something.
//! 6. Publish when the front matter says `publish: true` and the post is not public, or when it is
//!    public and the save changed its draft.
//!
//! A second run with the same file therefore creates no draft, uploads nothing and saves nothing.

mod front_matter;
mod report;
mod reuse;

use std::path::PathBuf;

use uuid::Uuid;

use cdl_api::creator::authoring_contract::{self, PostKey};
use cdl_api::creator::community::{self, Community};
use cdl_api::creator::post::{self, Post, PostStatus, SavePostRequest};
use cdl_core::{CliError, Result};

use self::front_matter::{FrontMatter, Link, PostFile};
use self::report::{Action, Applied, plan};
use super::PostFields;
use super::draft::{Edits, Origin};
use super::resolve::{self, Lookups};
use super::save::{Prepared, Start, blank_post};
use crate::commands::media::{self, Reused, Uploaded};
use crate::context::Context;

#[derive(Debug, clap::Args)]
pub struct Args {
    /// The post file: YAML front matter, then the Markdown body.
    #[arg(value_name = "FILE")]
    file: PathBuf,
    /// The body as a rich-text JSON document instead of the Markdown of the file.
    #[arg(long, value_name = "FILE")]
    body_json: Option<PathBuf>,
    /// The result file of `cdl -o json publish`, for `last` and `package="last"`.
    #[arg(long, value_name = "FILE", env = "CDL_PUBLISH_RESULT")]
    publish_result: Option<PathBuf>,
    /// Check everything and print the plan (create or update, uploads, publish); change nothing.
    #[arg(long)]
    dry_run: bool,
}

/// The checked file and what the server holds for it.
struct Loaded {
    front: FrontMatter,
    fields: PostFields,
    prepared: Prepared,
    community: Community,
    existing: Option<Post>,
    lookups: Lookups,
}

pub async fn run(args: Args, context: &Context) -> Result<()> {
    let loaded = load(&args, context).await?;
    let Loaded { front, fields, prepared, community, existing, lookups } = loaded;
    let origin = if existing.is_some() { Origin::Existing } else { Origin::Created };
    let edits = Edits { title: Some(front.title.clone()), community: None };
    let start = Start { edits, fields: &fields, origin, lookups: &lookups };
    let base = existing.clone().unwrap_or_else(|| blank_post(&front.title, front.community));
    let reused = match &existing {
        Some(post) if !prepared.plan.is_empty() => reuse::find(context, post, &prepared.plan).await,
        _ => Reused::default(),
    };
    prepared.check(&start, &base)?;
    if args.dry_run {
        let planned = prepared.merge(&start, &base, &reused.planned(&prepared.plan))?;
        let plan = plan(&front.key, existing.as_ref(), &prepared, &reused, &planned, &fields)?;
        return report::emit_plan(context, &plan);
    }
    let uploaded =
        media::upload_missing(&prepared.plan, &reused, Some(community.publisher_id), context)
            .await?;
    let target = Target { title: &front.title, community: front.community, existing };
    let (post, action) = write(context, target, &start, &prepared, &uploaded)
        .await
        .inspect_err(|_| media::warn_unused(context, &prepared.plan))?;
    let applied = Applied::new(context, &community, post, action, &front.key, &reused, &prepared);
    report::emit_applied(context, &applied)
}

/// Reads the file and everything that the run needs from the server and the publish result.
async fn load(args: &Args, context: &Context) -> Result<Loaded> {
    let text = tokio::fs::read_to_string(&args.file).await.map_err(|error| {
        CliError::Input(format!("cannot read {}: {error}", args.file.display()))
    })?;
    let file = PostFile::parse(&text, &args.file)?;
    let (mut fields, link) = file.front.to_fields(&file.body.base)?;
    fields.publish_result.clone_from(&args.publish_result);
    fields.body_json.clone_from(&args.body_json);
    fields.dry_run = args.dry_run;
    if args.body_json.is_some() && file.has_body() {
        return Err(CliError::Input(format!(
            "{}: --body-json replaces the body, so the file must hold only front matter",
            args.file.display()
        )));
    }
    let PostFile { front, body } = file;
    let markdown = if args.body_json.is_some() { None } else { Some(body) };
    let prepared = Prepared::with_markdown(markdown, &fields).await?;
    let api = context.api();
    let community = community::get(api, front.community).await?;
    let existing = match authoring_contract::find_by_key(api, front.community, &front.key).await? {
        Some(item) => Some(post::get(api, item.id).await?),
        None => None,
    };
    let lookups = linked_lookups(context, &front, &mut fields, &link, &prepared).await?;
    if let Some(post) = existing.as_ref().filter(|post| post.status == PostStatus::Published)
        && fields.schedule.is_some()
    {
        context
            .output
            .status(format!("The post {} is public already; the schedule is left out.", post.id));
        fields.schedule = None;
    }
    Ok(Loaded { front, fields, prepared, community, existing, lookups })
}

/// The lookups of the fields and the markers, with `last` written into the link of `fields`.
async fn linked_lookups(
    context: &Context,
    front: &FrontMatter,
    fields: &mut PostFields,
    link: &Link,
    prepared: &Prepared,
) -> Result<Lookups> {
    let mut needs = prepared.needs();
    needs.latest_package |= link.needs_latest();
    let lookups = resolve::lookups(context, Some(front.community), fields, needs).await?;
    link.apply(fields, lookups.latest)?;
    Ok(lookups)
}

/// The post that a write changes, or the title and community of the one it creates.
struct Target<'a> {
    title: &'a str,
    community: Uuid,
    existing: Option<Post>,
}

/// Creates the post when the key is new, saves what changed and publishes when asked.
async fn write(
    context: &Context,
    target: Target<'_>,
    start: &Start<'_>,
    prepared: &Prepared,
    uploaded: &Uploaded,
) -> Result<(Post, Action)> {
    let api = context.api();
    let (post, action) = if let Some(post) = target.existing {
        (post, Action::Unchanged)
    } else {
        let key = PostKey::new(start.fields.key.clone());
        let created = post::create(api, target.title, Some(target.community), &key).await.map_err(
            |error| authoring_contract::explain_key_conflict(error, key.value.as_deref()),
        )?;
        context.output.status(format!("Created the draft {}.", created.id));
        (created, Action::Created)
    };
    let was_public = post.status == PostStatus::Published;
    let saved = start.save(context, post, prepared, uploaded).await?;
    let mut current = saved.post;
    let publishes = publish_step(start.fields.publish, was_public, saved.changed);
    if publishes {
        current = post::publish(api, current.id).await?;
        context.output.status(format!("Published the post {}.", current.id));
    } else if was_public && saved.changed {
        context.output.warn(format!(
            "the post {} is public; this run changed its draft only. Set publish: true to make \
             the change public",
            current.id
        ));
    }
    let changed = saved.changed || publishes;
    let action = if action == Action::Unchanged && changed { Action::Updated } else { action };
    Ok((current, action))
}

/// Whether the run publishes: a post that is not public yet, or a public one whose draft changed.
fn publish_step(wants: bool, was_public: bool, changed: bool) -> bool {
    wants && (!was_public || changed)
}

/// Whether a planned save changes the post.
fn changes(post: Option<&Post>, planned: &SavePostRequest) -> bool {
    post.is_none_or(|post| *planned != SavePostRequest::keeping(post))
}

#[cfg(test)]
mod tests {
    use super::publish_step;

    #[test]
    fn a_rerun_publishes_only_what_is_not_public_yet() {
        assert!(publish_step(true, false, false), "a new or draft post goes public");
        assert!(publish_step(true, true, true), "a changed public post goes public again");
        assert!(!publish_step(true, true, false), "an unchanged public post stays as it is");
        assert!(!publish_step(false, false, true), "without publish: true the draft stays");
    }
}
