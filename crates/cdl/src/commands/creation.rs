//! `cdl creation`: create, list, inspect, rename and delete creations, publish the page draft, and
//! show the images and the storage use of the account.
//!
//! A creation is a page (with a kind) or a shared file (one file behind a short link). Who can
//! download is a setting of each variant; `create --access` sets it on the default variant. A page
//! changes in its draft (module `page`).
//!
//! The module also holds the presentation pieces that the other content commands (`variant`,
//! `access`, `package`) share: Studio links, timestamps, the visitor note and the delete
//! confirmation.

use serde::Serialize;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

use cdl_api::content::access::DownloadAccess;
use cdl_api::content::activity::{self, MAX_STATS_DAYS};
use cdl_api::content::creations::{self, CreationForm, CreationKind, NewCreation};
use cdl_api::content::storage;
use cdl_api::content::variants::CreationVisibility;
use cdl_core::{ApiFailure, CliError, Result};

use crate::commands::access::AccessLevel;
use crate::context::Context;
use crate::output::{Human, bytes, or_dash};

mod image;
mod list;
mod page;
mod show;

pub use self::image::ImageCommand;
pub use self::list::ListArgs;

#[derive(Debug, clap::Subcommand)]
pub enum Command {
    /// List your pages, or your shared files, last changed first.
    List(ListArgs),
    /// Show a creation with its counters and variants.
    Show {
        /// The creation ID.
        id: Uuid,
    },
    /// Create a page, or a shared file. Prints its ID and the ID of its default variant.
    Create {
        /// The public name.
        name: String,
        /// What the page offers (the server default is other).
        #[arg(long, value_enum, conflicts_with = "shared_file")]
        kind: Option<KindArg>,
        /// Create a shared file: one file behind a short link, without a page.
        #[arg(long)]
        shared_file: bool,
        /// The access level of the default variant. Without it, the variant starts private.
        /// `members` needs a tier, which a new creation does not have yet.
        #[arg(long, value_enum)]
        access: Option<AccessLevel>,
    },
    /// Rename a creation. A page gets the name in its page draft; `cdl creation publish` shows it
    /// to visitors.
    Rename {
        /// The creation ID.
        id: Uuid,
        /// The new public name.
        name: String,
    },
    /// Show the changes of the page draft that visitors do not see yet.
    Plan {
        /// The creation ID of a page.
        id: Uuid,
    },
    /// Show the changes of the page draft and publish them to visitors. New versions go live with
    /// `cdl publish`.
    Publish {
        /// The creation ID of a page.
        id: Uuid,
        /// Confirm the publish; without it the command shows the changes and refuses.
        #[arg(long)]
        yes: bool,
    },
    /// Delete creations with all their variants and versions. This cannot be undone.
    Delete {
        /// The creation IDs.
        #[arg(required = true)]
        ids: Vec<Uuid>,
        /// Confirm the delete.
        #[arg(long)]
        yes: bool,
    },
    /// Show the download count and the traffic per day.
    Stats {
        /// The creation ID.
        id: Uuid,
        /// How many days, up to today (1 to 90; the server default is 60).
        #[arg(long, value_parser = clap::value_parser!(u16).range(1..=i64::from(MAX_STATS_DAYS)))]
        days: Option<u16>,
    },
    /// Show the upload and processing state of every variant.
    Progress {
        /// The creation ID.
        id: Uuid,
    },
    /// Set or remove the header, cover or thumbnail image.
    #[command(subcommand)]
    Image(ImageCommand),
    /// Show the storage that your creations use against the limit of your plan.
    Storage,
}

/// The kinds of a page, in the order of the Studio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum KindArg {
    Game,
    #[value(name = "print-3d")]
    Print3D,
    #[value(name = "model-3d")]
    Model3D,
    Album,
    BrushSet,
    Wallpapers,
    SamplePack,
    PrintAndPlay,
    Other,
}

impl From<KindArg> for CreationKind {
    fn from(kind: KindArg) -> Self {
        match kind {
            KindArg::Game => Self::Game,
            KindArg::Print3D => Self::Print3D,
            KindArg::Model3D => Self::Model3D,
            KindArg::Album => Self::Album,
            KindArg::BrushSet => Self::BrushSet,
            KindArg::Wallpapers => Self::Wallpapers,
            KindArg::SamplePack => Self::SamplePack,
            KindArg::PrintAndPlay => Self::PrintAndPlay,
            KindArg::Other => Self::Other,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CreatedView {
    id: Uuid,
    default_variant_id: Uuid,
    name: Option<String>,
    form: CreationForm,
    /// `None` for a shared file, which has no kind.
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<CreationKind>,
    default_variant_access: DownloadAccess,
    studio_url: Option<String>,
}

pub async fn run(command: Command, context: &Context) -> Result<()> {
    let api = context.api();
    match command {
        Command::List(args) => list::list(args, context).await,
        Command::Show { id } => show::show(id, context).await,
        Command::Create { name, kind, shared_file, access } => {
            let new = if shared_file {
                NewCreation::FileLink
            } else {
                NewCreation::Page(kind.map(CreationKind::from))
            };
            create(&name, new, access.map(DownloadAccess::from), context).await
        }
        Command::Rename { id, name } => page::rename(id, &name, context).await,
        Command::Plan { id } => page::plan(id, context).await,
        Command::Publish { id, yes } => page::publish(id, yes, context).await,
        Command::Delete { ids, yes } => delete(&ids, yes, context).await,
        Command::Stats { id, days } => stats(id, days, context).await,
        Command::Progress { id } => progress(id, context).await,
        Command::Image(command) => image::run(command, context).await,
        Command::Storage => {
            let usage = storage::usage(api).await?;
            context.output.emit(&usage, |usage| {
                let free =
                    usage.bytes_limit.map(|limit| bytes(limit.saturating_sub(usage.bytes_used)));
                Human::Fields(vec![
                    ("Plan", usage.plan_name.clone()),
                    ("Used", bytes(usage.bytes_used)),
                    ("Limit", usage.bytes_limit.map_or_else(|| "unlimited".to_owned(), bytes)),
                    ("Free", or_dash(free)),
                ])
            })
        }
    }
}

async fn create(
    name: &str,
    new: NewCreation,
    access: Option<DownloadAccess>,
    context: &Context,
) -> Result<()> {
    let name = creations::validate_name(name)?;
    if access == Some(DownloadAccess::Members) {
        return Err(CliError::Input(
            "a new creation has no membership tier, so its default variant cannot open to \
             members yet; create it, add a source and a tier ('cdl access sources set', \
             'cdl access tiers set'), then run 'cdl access set <variant-id> members'"
                .to_owned(),
        ));
    }
    let created = creations::create(context.api(), name, new, access).await?;
    let id = created.creation.id;
    let form = created.creation.form;
    let view = CreatedView {
        id,
        default_variant_id: created.default_variant_id,
        name: created.creation.public_display_name,
        form,
        kind: (form != CreationForm::FileLink).then_some(created.creation.kind),
        default_variant_access: created.creation.default_variant_access,
        studio_url: studio_url(context, id),
    };
    context.output.emit(&view, |view| {
        let mut fields = vec![
            ("ID", view.id.to_string()),
            ("Default variant", view.default_variant_id.to_string()),
            ("Form", view.form.to_string()),
        ];
        if let Some(kind) = view.kind {
            fields.push(("Kind", kind.to_string()));
        }
        fields.push(("Access", view.default_variant_access.to_string()));
        fields.push(("Studio", or_dash(view.studio_url.as_ref())));
        Human::Fields(fields)
    })?;
    // A server that does not read the level of the create request makes the variant private.
    match access {
        Some(requested) if requested != view.default_variant_access => {
            Err(CliError::Protocol(format!(
                "the server created the default variant {variant} as {actual}, not {requested}; \
                 run 'cdl access set {variant} {requested}'",
                variant = view.default_variant_id,
                actual = view.default_variant_access,
            )))
        }
        _ => Ok(()),
    }
}

async fn delete(ids: &[Uuid], yes: bool, context: &Context) -> Result<()> {
    confirm_delete(yes, "creations and all their variants and versions")?;
    let outcome = creations::delete(context.api(), ids).await?;
    let missing: Vec<Uuid> = ids
        .iter()
        .copied()
        .filter(|id| {
            !outcome.deleted_ids.contains(id) && !outcome.held.iter().any(|held| held.id == *id)
        })
        .collect();
    context.output.emit(&outcome, |outcome| {
        Human::Text(format!("Deleted {} creation(s).", outcome.deleted_ids.len()))
    })?;
    for held in &outcome.held {
        let until = held.ends_at.map_or_else(|| "a decision".to_owned(), timestamp);
        context.output.warn(format!(
            "{} is held by a moderation case ({}) until {until}",
            held.id, held.reason
        ));
    }
    for id in &missing {
        context.output.warn(format!("{id} was not found or belongs to another account"));
    }
    if !outcome.held.is_empty() {
        return Err(not_deleted(409, "a moderation case holds some creations", "moderation-hold"));
    }
    if !missing.is_empty() {
        return Err(not_deleted(404, "some creations were not found", "not-found"));
    }
    Ok(())
}

fn not_deleted(status: u16, detail: &str, reason: &str) -> CliError {
    CliError::Api(Box::new(ApiFailure {
        status,
        method: "DELETE".to_owned(),
        path: "/content/v1/creations".to_owned(),
        detail: detail.to_owned(),
        reason: Some(reason.to_owned()),
        extensions: serde_json::Map::new(),
    }))
}

async fn stats(id: Uuid, days: Option<u16>, context: &Context) -> Result<()> {
    let stats = activity::daily_stats(context.api(), id, days).await?;
    if let Some(last) = stats.last_download_at {
        context.output.status(format!("Last downloaded: {}", timestamp(last)));
    }
    context.output.emit(&stats, |stats| Human::Table {
        headers: vec!["Day", "Downloaded", "Traffic"],
        rows: stats
            .days
            .iter()
            .map(|day| vec![day.date.clone(), day.downloads.to_string(), bytes(day.traffic_bytes)])
            .collect(),
    })
}

async fn progress(id: Uuid, context: &Context) -> Result<()> {
    let progress = activity::progress(context.api(), id).await?;
    context.output.status(format!("Overall: {}", progress.overall_phase));
    context.output.emit(&progress, |progress| Human::Table {
        headers: vec!["Variant", "Plan", "Files", "Upload", "Archive", "Version", "Error"],
        rows: progress
            .variants
            .iter()
            .map(|variant| {
                let archive = variant.snapshot_status.as_ref().map(|status| status.status.clone());
                let error = variant.last_error.clone().or_else(|| {
                    variant.snapshot_status.as_ref().and_then(|status| status.error_message.clone())
                });
                vec![
                    display_name(variant.variant_name.as_deref()),
                    variant.plan_state.clone(),
                    format!("{}/{}", variant.blob_ready_count, variant.expected_file_count),
                    or_dash(variant.upload_percent.map(|percent| format!("{percent} %"))),
                    or_dash(archive),
                    or_dash(variant.package.map(|package| package.version)),
                    or_dash(error),
                ]
            })
            .collect(),
    })
}

/// Refuses a delete without `--yes`. The tool has no prompt yet, so a person passes the flag too.
pub fn confirm_delete(yes: bool, what: &str) -> Result<()> {
    if yes {
        return Ok(());
    }
    Err(CliError::Input(format!("this deletes the {what} for good; pass --yes to confirm")))
}

/// The Studio page of a creation, `/studio/<creation>`, when the profile names the web app. The
/// Studio sends a shared file on to its side sheet, so the address fits both forms.
pub fn studio_url(context: &Context, creation: Uuid) -> Option<String> {
    let mut url = context.profile.profile.web_url.clone()?;
    let id = creation.to_string();
    url.path_segments_mut().ok()?.pop_if_empty().extend(["studio", id.as_str()]);
    Some(url.to_string())
}

/// The end of the result line of a variant write: the server answer whether visitors can open the
/// creation.
pub fn visitor_note(visibility: CreationVisibility) -> &'static str {
    if visibility.is_viewable_by_visitors {
        "visitors can open the creation"
    } else {
        "visitors cannot open the creation"
    }
}

/// A timestamp in UTC to the second, for people.
pub fn timestamp(value: OffsetDateTime) -> String {
    let utc = value.to_offset(time::UtcOffset::UTC);
    let whole = utc.replace_nanosecond(0).unwrap_or(utc);
    whole.format(&Rfc3339).unwrap_or_else(|_| whole.to_string())
}

/// A name for a table cell; drafts have none.
pub fn display_name(name: Option<&str>) -> String {
    name.filter(|name| !name.trim().is_empty()).unwrap_or("(untitled)").to_owned()
}
