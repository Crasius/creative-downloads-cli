//! `cdl media`: upload images and videos for posts, galleries, covers and profile pictures.
//!
//! [`MediaPlan`] is shared with the commands that upload media on the side (`post`, `community`,
//! `publisher`): they check every file first, then call [`upload`], then save. An upload that no
//! saved record references is deleted by the backend after seven days, so those commands upload
//! and save in one run, and `cdl media upload` says so.

pub mod dry_run;
mod plan;

use std::path::PathBuf;

use futures::TryStreamExt as _;
use indicatif::{ProgressBar, ProgressStyle};
use serde::Serialize;
use tokio::io::AsyncReadExt as _;
use uuid::Uuid;

use cdl_api::content::media::{self, UNREFERENCED_GRACE_DAYS};
use cdl_core::Result;

pub use self::plan::{FileRef, MarkdownImages, MediaPlan, PlannedFile, Reused, Uploaded};
use crate::context::Context;
use crate::output::{self, Human, Output};

/// Files above this size show a progress bar while they upload.
const PROGRESS_THRESHOLD: u64 = 1024 * 1024;
const CHUNK_BYTES: usize = 64 * 1024;

const UPLOAD_HELP: &str = "\
Accepted: PNG, JPEG, WebP, GIF (animated GIFs stay animated) and AVIF images up to 25 MiB, and MP4
and WebM videos up to 90 MiB. cdl checks the type by the first bytes of each file and refuses the
whole command before the first upload when one file is bad. Files with the same content upload
once. Covers, thumbnails, avatars and galleries take images only.

An upload that no post, community or profile uses is deleted after 7 days. A post, community or
profile keeps only media that its publisher holds, so pass --publisher with the ID that `cdl
publisher show` prints. `cdl post create --file`, `--cover-file` and the other file options upload
in the name of the right publisher and save in one command, so you rarely need this command.

Examples:
  # Upload two images and use the IDs in a post body as ![alt](/media/<asset ID>):
  cdl media upload --publisher <publisher ID> screenshot.png teaser.gif

  # Upload a video and use the ID as <!-- video /media/<asset ID> \"Caption\" -->:
  cdl media upload trailer.mp4

  # The asset IDs for a script:
  cdl media upload -o json shots/*.webp";

#[derive(Debug, clap::Subcommand)]
pub enum Command {
    /// Upload images and videos and print one asset ID per file.
    #[command(after_long_help = UPLOAD_HELP)]
    Upload {
        /// The image and video files.
        #[arg(required = true, num_args = 1.., value_name = "FILE")]
        files: Vec<PathBuf>,
        /// Upload in the name of this publisher (the ID that `cdl publisher show` prints). A post,
        /// community or profile keeps only media that its publisher holds; without this option
        /// your account holds the uploads.
        #[arg(long, value_name = "ID")]
        publisher: Option<Uuid>,
    },
}

/// One uploaded file, as `cdl media upload` prints it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct UploadedFile {
    file: PathBuf,
    asset_id: Uuid,
    content_type: &'static str,
    bytes: u64,
}

pub async fn run(command: Command, context: &Context) -> Result<()> {
    let Command::Upload { files, publisher } = command;
    let mut plan = MediaPlan::default();
    let mut refs = Vec::new();
    for file in &files {
        refs.push(plan.add_file(file, file.display().to_string(), None).await);
    }
    plan.check()?;
    let uploaded = upload(&plan, publisher, context).await?;
    let rows: Vec<UploadedFile> = files
        .into_iter()
        .zip(refs)
        .filter_map(|(file, reference)| {
            let reference = reference?;
            let planned = plan.file(reference)?;
            Some(UploadedFile {
                file,
                asset_id: uploaded.id(reference),
                content_type: planned.content_type,
                bytes: planned.bytes,
            })
        })
        .collect();
    context.output.status(format!(
        "An upload that no post, community or profile uses is deleted after \
         {UNREFERENCED_GRACE_DAYS} days."
    ));
    context.output.emit(&rows, |rows| Human::Table {
        headers: vec!["File", "Asset ID", "Type", "Size"],
        rows: rows
            .iter()
            .map(|row| {
                vec![
                    row.file.display().to_string(),
                    row.asset_id.to_string(),
                    row.content_type.to_owned(),
                    output::bytes(row.bytes),
                ]
            })
            .collect(),
    })
}

/// After a failed save: says that the uploads of the command wait unused.
pub fn warn_unused(context: &Context, plan: &MediaPlan) {
    if !plan.is_empty() {
        context.output.warn(format!(
            "the save failed after the upload; the uploaded media is deleted after \
             {UNREFERENCED_GRACE_DAYS} days unless a later save uses it. Running the command \
             again uploads it again"
        ));
    }
}

/// Uploads every file of a checked plan, one after the other. `publisher` holds the uploads; a
/// post, a community or a profile keeps only media that its own publisher holds. Without it the
/// account holds them.
pub async fn upload(
    plan: &MediaPlan,
    publisher: Option<Uuid>,
    context: &Context,
) -> Result<Uploaded> {
    upload_missing(plan, &Reused::default(), publisher, context).await
}

/// [`upload`] for the files that `reused` does not hold; those keep their asset IDs.
pub async fn upload_missing(
    plan: &MediaPlan,
    reused: &Reused,
    publisher: Option<Uuid>,
    context: &Context,
) -> Result<Uploaded> {
    let mut ids = Vec::with_capacity(plan.files().len());
    let mut sent = 0_usize;
    let to_send = plan.files().len() - reused.len();
    for (file, planned) in plan.entries() {
        if let Some(asset) = reused.get(file) {
            ids.push(asset);
            continue;
        }
        let uploaded = upload_file(planned, publisher, context).await.inspect_err(|_| {
            if sent > 0 {
                context.output.warn(format!(
                    "{sent} of {to_send} files were uploaded before the error; an upload that \
                     nothing uses is deleted after {UNREFERENCED_GRACE_DAYS} days"
                ));
            }
        })?;
        sent += 1;
        context.output.status(format!(
            "Uploaded {} ({}) as {}.",
            planned.file.display(),
            output::bytes(planned.bytes),
            uploaded
        ));
        ids.push(uploaded);
    }
    Ok(Uploaded::Done(ids))
}

async fn upload_file(
    planned: &PlannedFile,
    publisher: Option<Uuid>,
    context: &Context,
) -> Result<Uuid> {
    let file = tokio::fs::File::open(&planned.file).await?;
    let bar = progress_bar(planned, context.output);
    let counter = bar.clone();
    // Read in chunks, so a large file never sits in memory as a whole.
    let chunks = futures::stream::try_unfold(file, |mut file| async move {
        let mut chunk = vec![0; CHUNK_BYTES];
        let read = file.read(&mut chunk).await?;
        if read == 0 {
            return Ok::<_, std::io::Error>(None);
        }
        chunk.truncate(read);
        Ok(Some((chunk, file)))
    })
    .inspect_ok(move |chunk| {
        if let Some(bar) = &counter {
            bar.inc(u64::try_from(chunk.len()).unwrap_or(0));
        }
    });
    let name = planned
        .file
        .file_name()
        .map_or_else(|| "media".to_owned(), |name| name.to_string_lossy().into_owned());
    let body = reqwest::Body::wrap_stream(chunks);
    let result =
        media::upload(context.api(), publisher, &name, planned.format, body, planned.bytes).await;
    if let Some(bar) = bar {
        bar.finish_and_clear();
    }
    Ok(result?.asset_id)
}

fn progress_bar(planned: &PlannedFile, output: Output) -> Option<ProgressBar> {
    if planned.bytes < PROGRESS_THRESHOLD || !output.shows_progress() {
        return None;
    }
    let style = ProgressStyle::with_template(
        "{msg} [{bar:32}] {binary_bytes}/{binary_total_bytes} {binary_bytes_per_sec}",
    )
    .map_or_else(|_| ProgressStyle::default_bar(), |style| style.progress_chars("=> "));
    let name = planned.file.file_name().map(|name| name.to_string_lossy().into_owned());
    Some(ProgressBar::new(planned.bytes).with_style(style).with_message(name.unwrap_or_default()))
}
