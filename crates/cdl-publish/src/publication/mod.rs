//! `cdl publish` end to end: one build folder (or several) becomes the next version of a variant.
//!
//! 1. Resolve the shared layer targets, the variant and the package template (live files, chunk
//!    size, caps). Refuse more downloads or more layers than the caps allow.
//! 2. Scan the builds, refuse a layer path conflict, and hash every file that is not empty (see
//!    `draft`).
//! 3. Open a draft, or continue the plan that an interrupted run left (see `resume`).
//! 4. Write the rows, send the files (see `transfer`), seal the rows, and follow the plan until
//!    the server hands the version off.
//!
//! Failure policy: a permanent failure and Ctrl+C cancel the plan, so no plan blocks the variant.
//! A transient failure that outlives every retry (the network stays down) keeps the plan and its
//! record, and the same command continues it later.

mod follow;
mod prepare;
mod start;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use cdl_core::{ApiClient, CliError, DepotRole, Result};
use uuid::Uuid;

use self::follow::{End, FollowInputs, Followed, Stopped, follow};
use self::start::{StartInputs, start};
use crate::draft::{Draft, DraftInputs, OverriddenLayerPath, check_depot_caps, overridden_paths};
use crate::plan_api::PlanApi;
use crate::platform::{DepotSpec, LayerSpec, depots};
use crate::progress::Progress;
use crate::report::{
    DryRunReport, PublishOutcome, PublishReport, PublishState, layer_summaries, named_overrides,
};
use crate::resume::PlanRecord;

/// The chunk sizes the tool accepts from the server. Every chunk in flight is one buffer, so the
/// upper end bounds the memory; the upload gate takes at most 64 MiB in one PUT.
const CHUNK_SIZES: std::ops::RangeInclusive<u64> = 1..=(64 << 20);

/// When the publish returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    /// When the server handed the version off to the variant.
    ForPackage,
    /// When every file is committed and every row sealed; the server finishes on its own.
    ForUploads,
}

/// What to do with a live plan of an earlier publish on the same variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunningPlan {
    Keep,
    Cancel,
}

#[derive(Debug, Clone)]
pub struct PublishOptions {
    pub creation_id: Uuid,
    /// `None` publishes to the default variant of the creation.
    pub variant_id: Option<Uuid>,
    /// The downloads.
    pub builds: Vec<DepotSpec>,
    /// The shared layers; their targets name the downloads of `builds`.
    pub layers: Vec<LayerSpec>,
    /// A rich-text notes document (JSON text) for the version.
    pub notes_document: Option<String>,
    /// Chunks in flight at once; memory is about this many times the chunk size.
    pub parallel: usize,
    pub dry_run: bool,
    pub wait: Wait,
    pub running_plan: RunningPlan,
    /// Where the records of interrupted publishes live.
    pub state_dir: PathBuf,
}

/// Runs a publish. Ctrl+C during the upload cancels the plan.
pub async fn publish(
    client: ApiClient,
    options: PublishOptions,
    progress: Arc<dyn Progress>,
) -> Result<PublishReport> {
    let started_at = Instant::now();
    let depots = depots(options.builds, options.layers).map_err(CliError::Input)?;
    let api_url = client.base_url().to_string();
    let api = PlanApi::new(client, options.creation_id);
    let variant_id = match options.variant_id {
        Some(variant_id) => variant_id,
        None => default_variant(&api).await?,
    };
    let template = api.template(variant_id).await?;
    let chunk_size = checked_chunk_size(template.chunk_size)?;
    check_depot_caps(&depots, &template)?;
    let builds = prepare::scan(depots).await?;
    // The server reports no list of the layer paths that a download overrides, so the local fold
    // refuses a conflict before any hash and names the overrides in the result.
    let overridden = overridden_paths(&builds)?;
    let threads = std::thread::available_parallelism().map_or(1, usize::from).min(options.parallel);
    let digests = prepare::hash(&builds, chunk_size, threads, &progress).await?;
    let draft = Draft::build(
        &builds,
        DraftInputs {
            variant_id,
            template: &template,
            chunk_size,
            digests: &digests,
            notes_document: options.notes_document.as_deref(),
        },
    )?;
    if options.dry_run {
        return Ok(PublishReport::DryRun(DryRunReport::new(&draft, &overridden)));
    }

    let record = PlanRecord::new(&options.state_dir, options.creation_id, variant_id);
    let fingerprint = draft.fingerprint()?;
    let started = start(
        StartInputs {
            api: &api,
            record: &record,
            draft: &draft,
            fingerprint: &fingerprint,
            api_url: &api_url,
            running_plan: options.running_plan,
        },
        progress.as_ref(),
    )
    .await?;
    let inputs = FollowInputs {
        api: &api,
        draft: &draft,
        started: &started,
        parallel: options.parallel,
        wait: options.wait,
    };
    let followed = tokio::select! {
        followed = follow(inputs, progress.as_ref()) => followed,
        () = interrupted() => Err(Stopped {
            error: CliError::OperationFailed(
                "the publish was interrupted; its plan is canceled".to_owned(),
            ),
            keeps_plan: false,
        }),
    };
    let followed = match followed {
        Ok(followed) => followed,
        Err(stopped) => {
            return Err(stop(&api, &record, started.plan_id, stopped, progress.as_ref()).await);
        }
    };
    record.remove().await?;
    let resumed = started.earlier.is_some();
    let outcome = Outcome {
        creation_id: options.creation_id,
        draft: &draft,
        overridden: &overridden,
        plan_id: started.plan_id,
    };
    Ok(PublishReport::Published(outcome.of(followed, resumed, started_at)))
}

fn checked_chunk_size(chunk_size: u64) -> Result<u64> {
    if CHUNK_SIZES.contains(&chunk_size) {
        return Ok(chunk_size);
    }
    Err(CliError::Protocol(format!(
        "the server names a chunk size of {chunk_size} bytes for the new version; \
         this tool accepts 1 byte to 64 MiB"
    )))
}

async fn default_variant(api: &PlanApi) -> Result<Uuid> {
    let variants = api.variants().await?;
    variants
        .iter()
        .find(|variant| variant.is_default)
        .or_else(|| variants.first())
        .map(|variant| variant.id)
        .ok_or_else(|| CliError::Input("the creation has no variant; create one first".to_owned()))
}

/// Resolves on Ctrl+C. A process that cannot listen for it never resolves.
async fn interrupted() {
    if tokio::signal::ctrl_c().await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// Ends a stopped publish: cancels the plan unless a later run can continue it.
async fn stop(
    api: &PlanApi,
    record: &PlanRecord,
    plan_id: Uuid,
    stopped: Stopped,
    progress: &dyn Progress,
) -> CliError {
    if stopped.keeps_plan {
        progress.status(&format!(
            "Plan {plan_id} is kept; run the same command again to continue the upload"
        ));
        return stopped.error;
    }
    if let Err(error) = api.cancel(plan_id).await {
        progress.status(&format!("Could not cancel plan {plan_id}: {error}"));
        return stopped.error;
    }
    if let Err(error) = record.remove().await {
        progress.status(&format!("Could not remove the record of plan {plan_id}: {error}"));
    }
    stopped.error
}

/// The facts of the result that the draft holds.
struct Outcome<'a> {
    creation_id: Uuid,
    draft: &'a Draft,
    overridden: &'a [OverriddenLayerPath],
    plan_id: Uuid,
}

impl Outcome<'_> {
    fn of(&self, followed: Followed, resumed: bool, started_at: Instant) -> PublishOutcome {
        let draft = self.draft;
        let (state, package, waiting) = match followed.end {
            End::HandedOff(package) => (PublishState::HandedOff, package, None),
            End::Uploaded { version } => (PublishState::Uploaded, None, version),
            End::Unchanged(package) => (PublishState::Unchanged, package, None),
        };
        PublishOutcome {
            state,
            plan_id: self.plan_id,
            creation_id: self.creation_id,
            variant_id: draft.open.variant_id,
            package_id: package.map(|package| package.id),
            version: package.map(|package| package.version).or(waiting),
            downloads: draft.rows.iter().filter(|row| row.role == DepotRole::Download).count(),
            layers: layer_summaries(draft),
            overridden_paths: named_overrides(draft, self.overridden),
            files: draft.files.len(),
            total_bytes: draft.total_bytes,
            uploaded_bytes: followed.sent.sent_bytes,
            carried_over_bytes: followed.sent.held_bytes,
            deduplicated_bytes: draft.deduplicated_bytes,
            resumed,
            duration_seconds: started_at.elapsed().as_secs_f64(),
        }
    }
}
