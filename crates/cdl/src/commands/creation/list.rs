//! `cdl creation list`: the creations of the account, last changed first.
//!
//! The list holds one form at a time, as the Studio does: the pages by default, the shared files
//! with `--shared-files`. A shared file has no kind and one file, so its table shows the file type
//! instead of the kind and the variant count.

use cdl_api::content::creations::{
    self, CreationFilter, CreationStatus, CreationSummary, FormFilter, MAX_PAGE_SIZE,
};
use cdl_core::Result;

use super::display_name;
use crate::context::Context;
use crate::output::{Human, bytes, or_dash};

const DEFAULT_LIST_LIMIT: usize = 50;

#[derive(Debug, clap::Args)]
pub struct ListArgs {
    /// Only creations whose name contains this text.
    #[arg(long)]
    search: Option<String>,
    /// Only creations with this status.
    #[arg(long, value_enum)]
    status: Option<StatusArg>,
    /// List your shared files instead of your pages.
    #[arg(long)]
    shared_files: bool,
    /// The most creations to list.
    #[arg(long, default_value_t = DEFAULT_LIST_LIMIT, conflicts_with = "all")]
    limit: usize,
    /// List every creation, page by page.
    #[arg(long)]
    all: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum StatusArg {
    /// A version is live in at least one variant.
    Live,
    /// No version is live.
    Drafts,
    /// Something waits for you: a version to publish, a failed or paused upload, or a moderation
    /// notice.
    NeedsYou,
}

impl From<StatusArg> for CreationStatus {
    fn from(status: StatusArg) -> Self {
        match status {
            StatusArg::Live => Self::Live,
            StatusArg::Drafts => Self::Drafts,
            StatusArg::NeedsYou => Self::NeedsYou,
        }
    }
}

pub async fn list(args: ListArgs, context: &Context) -> Result<()> {
    let api = context.api();
    let owner = creations::owner_user_id(api).await?;
    let form = if args.shared_files { FormFilter::FileLink } else { FormFilter::Page };
    let filter = CreationFilter { search: args.search, status: args.status.map(Into::into), form };
    let limit = (!args.all).then_some(args.limit);
    let mut rows: Vec<CreationSummary> = Vec::new();
    let mut token: Option<String> = None;
    let more = loop {
        let size = limit.map_or(MAX_PAGE_SIZE, |limit| {
            u32::try_from(limit.saturating_sub(rows.len())).unwrap_or(MAX_PAGE_SIZE)
        });
        let page = creations::list_page(api, &owner, &filter, size, token.as_deref()).await?;
        rows.extend(page.items);
        token = page.next_token;
        let limit_reached = limit.is_some_and(|limit| rows.len() >= limit);
        if token.is_none() || limit_reached {
            break token.is_some();
        }
    };
    if let Some(limit) = limit {
        rows.truncate(limit);
    }
    if more {
        context.output.status("More creations exist; pass --all or a higher --limit.");
    }
    context.output.emit(&rows, |rows| match form {
        FormFilter::FileLink => Human::Table {
            headers: vec!["ID", "Name", "File", "Access", "Version", "Downloaded", "Size"],
            rows: rows.iter().map(shared_file_row).collect(),
        },
        FormFilter::Page => Human::Table {
            headers: vec![
                "ID",
                "Name",
                "Kind",
                "Access",
                "Variants",
                "Version",
                "Downloaded",
                "Size",
            ],
            rows: rows.iter().map(page_row).collect(),
        },
    })
}

fn page_row(row: &CreationSummary) -> Vec<String> {
    vec![
        row.creation.id.to_string(),
        display_name(row.creation.public_display_name.as_deref()),
        row.creation.kind.to_string(),
        access_cell(row),
        row.variant_count.to_string(),
        version_cell(row),
        row.download_count.to_string(),
        bytes(row.download_size),
    ]
}

fn shared_file_row(row: &CreationSummary) -> Vec<String> {
    vec![
        row.creation.id.to_string(),
        display_name(row.creation.public_display_name.as_deref()),
        or_dash(row.file_extension.as_ref()),
        access_cell(row),
        version_cell(row),
        row.download_count.to_string(),
        bytes(row.download_size),
    ]
}

pub(super) fn access_cell(row: &CreationSummary) -> String {
    let level = row.creation.default_variant_access;
    if row.creation.access_varies { format!("{level} (varies)") } else { level.to_string() }
}

fn version_cell(row: &CreationSummary) -> String {
    let live = or_dash(row.live_version);
    match row.ready_version {
        Some(ready) => format!("{live} ({ready} waits)"),
        None => live,
    }
}
