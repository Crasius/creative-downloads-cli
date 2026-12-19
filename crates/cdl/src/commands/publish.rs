//! `cdl publish`: upload a build and publish it as the new version of a variant.
//!
//! The flow lives in `cdl-publish`; this module turns the arguments into its options, draws the
//! progress bar on stderr and prints the result.
//!
//! Execute bits: on Unix the file mode decides. On Windows a file is executable when it is a
//! `.sh` or `.command` script, or when it has no extension (or a native-binary one) and starts
//! with an ELF, Mach-O or PE header, the rule of the Studio's browser upload.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use cdl_core::{CliError, Result};
use cdl_publish::{
    AttachedTo, DepotSpec, DryRunReport, LayerSpec, LayerSummary, Progress, PublishOptions,
    PublishOutcome, PublishReport, PublishState, RunningPlan, Stage, Wait, tagged_name,
};
use indicatif::{ProgressBar, ProgressStyle};
use uuid::Uuid;

use crate::context::Context;
use crate::notes;
use crate::output::{self, Human, Output};

const EXAMPLES: &str = "Examples:
  cdl publish <creation-id> ./dist --notes-file CHANGELOG.md
  cdl publish <creation-id> --variant <id> --depot \"Game:windows:x64=./win\" --depot \"Game:linux:x64=./linux\"
  cdl publish <creation-id> --depot \"Game:windows:x64=./win\" --depot \"Game:linux:x64=./linux\" \\
      --shared \"Assets=./assets\" --shared \"Runtime:windows=./redist\"
  cdl publish <creation-id> ./dist --dry-run --output json

Downloads that differ only by system should share one name, as in the examples. The download
page then labels them by system, for example \"Windows (x64)\".

A shared layer is not a download. The server puts its files into the downloads it targets, and
a file of the download wins over a layer file with the same path. Without targets, a layer goes
into every download.

Builds with the same files as the live version make no new version: the result says
\"unchanged\" and names the live version.

An interrupted publish (a killed job, a network that stays down) keeps its plan; run the same
command again to continue it. Ctrl+C cancels the plan.";

/// Upload a build and publish it as the new version of a variant.
#[derive(Debug, clap::Args)]
#[command(after_help = EXAMPLES)]
pub struct Args {
    /// The creation to publish to.
    pub creation_id: Uuid,

    /// The variant (branch) that gets the version; the default variant when omitted.
    #[arg(long, value_name = "ID")]
    pub variant: Option<Uuid>,

    /// Build folders or single files; each one becomes an untagged download named after it.
    #[arg(value_name = "DIR-OR-FILE")]
    pub sources: Vec<PathBuf>,

    /// A download with compatibility tags, `<name>[:platform[:arch]]=<dir>` (repeatable).
    /// Platforms: windows, linux, mac, android. Architectures (Windows, Linux): x64, x86, arm64, arm32.
    /// A `--shared` layer selects downloads by these names and platforms.
    #[arg(long = "depot", value_name = "SPEC", value_parser = DepotSpec::parse)]
    pub depots: Vec<DepotSpec>,

    /// A shared layer, `<name>[:<target>[,<target>...]]=<dir>` (repeatable): files the server puts
    /// into downloads. A target is a download name in any case (every download with that name) or
    /// a platform (every download of that platform). Without targets, the layer goes into every
    /// download.
    #[arg(long = "shared", value_name = "SPEC", value_parser = LayerSpec::parse)]
    pub shared: Vec<LayerSpec>,

    /// The download name of a single build folder or file (default: its name).
    #[arg(long, value_name = "NAME")]
    pub name: Option<String>,

    /// Release notes of the version as Markdown.
    #[arg(long, value_name = "FILE", conflicts_with = "notes_json")]
    pub notes_file: Option<PathBuf>,

    /// Release notes of the version as a rich-text JSON document (the Studio editor format).
    #[arg(long, value_name = "FILE")]
    pub notes_json: Option<PathBuf>,

    /// Chunks uploaded at once; memory use is about this many times the chunk size (10 MiB).
    #[arg(long, value_name = "N", default_value_t = 8, value_parser = clap::value_parser!(u16).range(1..=64))]
    pub parallel: u16,

    /// Return once every file is at the server, without waiting for the new version.
    #[arg(long)]
    pub no_wait: bool,

    /// Cancel a plan that still runs on the variant, also one that another machine or the Studio
    /// started. A version that waits for Publish with new files stays; publish or discard it in the
    /// Studio.
    #[arg(long)]
    pub cancel_running: bool,

    /// Scan and hash, print the draft and its savings, and change nothing.
    #[arg(long)]
    pub dry_run: bool,
}

pub async fn run(args: Args, context: &Context) -> Result<()> {
    let options = options(&args, context).await?;
    let progress = Arc::new(BarProgress::new(context.output));
    let report = cdl_publish::publish(context.api().clone(), options, progress).await?;
    match report {
        PublishReport::DryRun(plan) => context.output.emit(&plan, dry_run_fields),
        PublishReport::Published(outcome) => context.output.emit(&outcome, outcome_fields),
    }
}

async fn options(args: &Args, context: &Context) -> Result<PublishOptions> {
    let builds = builds(args)?;
    let notes_document = match (&args.notes_file, &args.notes_json) {
        (Some(path), _) => Some(notes::from_markdown(path).await?),
        (None, Some(path)) => Some(notes::from_json(path).await?),
        (None, None) => None,
    };
    Ok(PublishOptions {
        creation_id: args.creation_id,
        variant_id: args.variant,
        builds,
        layers: args.shared.clone(),
        notes_document,
        parallel: usize::from(args.parallel),
        dry_run: args.dry_run,
        wait: if args.no_wait { Wait::ForUploads } else { Wait::ForPackage },
        running_plan: if args.cancel_running { RunningPlan::Cancel } else { RunningPlan::Keep },
        state_dir: context.paths.config_dir.join("publish"),
    })
}

fn builds(args: &Args) -> Result<Vec<DepotSpec>> {
    if args.name.is_some() && args.sources.len() != 1 {
        return Err(CliError::Input("--name names exactly one positional build".to_owned()));
    }
    let mut builds = Vec::with_capacity(args.sources.len() + args.depots.len());
    for source in &args.sources {
        builds
            .push(DepotSpec::untagged(source.clone(), args.name.clone()).map_err(CliError::Input)?);
    }
    builds.extend(args.depots.iter().cloned());
    // Layers without a download fail in cdl-publish, which owns the layer rules.
    if builds.is_empty() && args.shared.is_empty() {
        return Err(CliError::Input(
            "name a build folder or file, or pass --depot \"<name>[:platform[:arch]]=<dir>\""
                .to_owned(),
        ));
    }
    Ok(builds)
}

fn outcome_fields(outcome: &PublishOutcome) -> Human {
    let mut fields = vec![
        ("Version ID", output::or_dash(outcome.package_id)),
        ("Version", output::or_dash(outcome.version)),
        ("Plan", outcome.plan_id.to_string()),
        ("Variant", outcome.variant_id.to_string()),
        ("Downloads", outcome.downloads.to_string()),
    ];
    if !outcome.layers.is_empty() {
        fields.push(("Shared layers", outcome.layers.len().to_string()));
        fields.push(("Overridden paths", outcome.overridden_paths.len().to_string()));
    }
    fields.extend([
        ("Files", outcome.files.to_string()),
        ("Total size", output::bytes(outcome.total_bytes)),
        ("Uploaded", output::bytes(outcome.uploaded_bytes)),
        ("Carried over", output::bytes(outcome.carried_over_bytes)),
        ("Shared, sent once", output::bytes(outcome.deduplicated_bytes)),
        ("Duration", format!("{:.1} s", outcome.duration_seconds)),
    ]);
    let state = match (outcome.state, outcome.version) {
        (PublishState::HandedOff, _) => None,
        (PublishState::Uploaded, Some(_)) => {
            Some("uploaded; the version waits for Publish in the Studio")
        }
        (PublishState::Uploaded, None) => Some("uploaded; the server builds the version"),
        (PublishState::Unchanged, _) => {
            Some("unchanged; the builds hold the files of the live version")
        }
    };
    if let Some(state) = state {
        fields.push(("State", state.to_owned()));
    }
    if outcome.resumed {
        fields.push(("Resumed", "yes".to_owned()));
    }
    Human::Fields(fields)
}

fn dry_run_fields(plan: &DryRunReport) -> Human {
    let mut fields = vec![("Variant", plan.variant_id.to_string())];
    for download in &plan.downloads {
        let continues = continues(download.previous_download_id);
        fields.push((
            "Download",
            format!(
                "{}: {} files, {}{continues}",
                tagged_name(&download.name, download.platform, download.architecture),
                download.files,
                output::bytes(download.bytes)
            ),
        ));
    }
    for layer in &plan.layers {
        fields.push(("Shared layer", layer_line(layer)));
    }
    if !plan.layers.is_empty() {
        fields.push(("Overridden paths", plan.overridden_paths.len().to_string()));
    }
    fields.extend([
        ("Files", plan.files.to_string()),
        ("Distinct contents", plan.contents.to_string()),
        ("Total size", output::bytes(plan.total_bytes)),
        ("Shared, sent once", output::bytes(plan.deduplicated_bytes)),
        ("Carried over", output::bytes(plan.carry_over_bytes)),
        ("To upload", output::bytes(plan.upload_bytes)),
        ("Chunk size", output::bytes(plan.chunk_size)),
    ]);
    Human::Fields(fields)
}

/// `Assets: 120 files, 30.0 MiB, into every download`.
fn layer_line(layer: &LayerSummary) -> String {
    let into = match &layer.attached_to {
        AttachedTo::EveryDownload => "every download".to_owned(),
        AttachedTo::Downloads(downloads) => downloads
            .iter()
            .map(|download| tagged_name(&download.name, download.platform, download.architecture))
            .collect::<Vec<_>>()
            .join(", "),
    };
    format!(
        "{}: {} files, {}, into {into}{}",
        layer.name,
        layer.files,
        output::bytes(layer.bytes),
        continues(layer.previous_layer_id)
    )
}

fn continues(previous: Option<Uuid>) -> String {
    previous.map(|id| format!(", continues {id}")).unwrap_or_default()
}

/// A byte progress bar on stderr while a person watches; plain status lines otherwise.
struct BarProgress {
    output: Output,
    bar: Mutex<Option<ProgressBar>>,
}

impl BarProgress {
    fn new(output: Output) -> Self {
        Self { output, bar: Mutex::new(None) }
    }

    fn current(&self) -> Option<ProgressBar> {
        self.bar.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl Progress for BarProgress {
    fn start(&self, stage: Stage, total_bytes: u64) {
        let label = match stage {
            Stage::Hashing => "Hashing",
            Stage::Uploading => "Uploading",
        };
        if !self.output.shows_progress() {
            self.output.status(format!("{label} {}", output::bytes(total_bytes)));
            return;
        }
        let style = ProgressStyle::with_template(
            "{msg:>9} [{bar:32}] {binary_bytes}/{binary_total_bytes} {binary_bytes_per_sec} ETA {eta}",
        )
        .map_or_else(|_| ProgressStyle::default_bar(), |style| style.progress_chars("=> "));
        let bar = ProgressBar::new(total_bytes).with_style(style).with_message(label);
        *self.bar.lock().unwrap_or_else(PoisonError::into_inner) = Some(bar);
    }

    fn advance(&self, bytes: u64) {
        if let Some(bar) = self.current() {
            bar.inc(bytes);
        }
    }

    fn finish(&self) {
        if let Some(bar) = self.bar.lock().unwrap_or_else(PoisonError::into_inner).take() {
            bar.finish_and_clear();
        }
    }

    fn status(&self, message: &str) {
        match self.current() {
            Some(bar) => bar.suspend(|| self.output.status(message)),
            None => self.output.status(message),
        }
    }
}
