//! Starting the server half: continue the plan that an earlier run left, or open a new draft.
//!
//! The open refuses while another plan runs on the variant (`already-running`). That plan is the
//! version draft of the variant in the Studio. When it waits for Publish with other files than the
//! live version, the refusal says so, and `--cancel-running` keeps it: only the owner discards a
//! version that is ready. Every other running plan, also a waiting draft with the files of the
//! live version, `--cancel-running` cancels.

use cdl_core::{ApiFailure, CliError, Result};
use uuid::Uuid;

use super::RunningPlan;
use crate::draft::Draft;
use crate::plan_api::PlanApi;
use crate::progress::Progress;
use crate::resume::{PlanRecord, SavedPlan};
use crate::wire::{PlanProgress, handoff};

/// The refusal reason of an open while another plan runs on the variant.
const ALREADY_RUNNING: &str = "already-running";

/// The extension of that refusal that names the running plan.
const RUNNING_PLAN: &str = "packagePlanId";

/// A plan on the server for this run.
#[derive(Debug)]
pub struct StartedPlan {
    pub plan_id: Uuid,
    /// The state of a plan that an earlier run opened; `None` for a new plan.
    pub earlier: Option<PlanProgress>,
}

/// What became of the plan the record names.
enum Earlier {
    /// It holds the same draft and goes on.
    Continue(PlanProgress),
    /// It ended or is gone; forget it.
    Gone,
    /// It is live but holds another draft.
    Blocking,
}

/// The inputs of [`start`].
pub struct StartInputs<'a> {
    pub api: &'a PlanApi,
    pub record: &'a PlanRecord,
    pub draft: &'a Draft,
    pub fingerprint: &'a str,
    pub api_url: &'a str,
    pub running_plan: RunningPlan,
}

pub async fn start(inputs: StartInputs<'_>, progress: &dyn Progress) -> Result<StartedPlan> {
    if let Some(saved) = inputs.record.load().await
        && saved.api_url == inputs.api_url
    {
        match earlier(&inputs, &saved).await? {
            Earlier::Continue(state) => {
                progress.status(&format!("Continuing the upload of plan {}", saved.plan_id));
                return Ok(StartedPlan { plan_id: saved.plan_id, earlier: Some(state) });
            }
            Earlier::Gone => inputs.record.remove().await?,
            Earlier::Blocking if inputs.running_plan == RunningPlan::Cancel => {
                progress.status(&format!(
                    "Canceling plan {}: it publishes another build",
                    saved.plan_id
                ));
                inputs.api.cancel(saved.plan_id).await?;
                inputs.record.remove().await?;
            }
            Earlier::Blocking => {
                return Err(CliError::Input(format!(
                    "plan {} of an earlier publish is still running on this variant (it publishes \
                     another build); rerun with --cancel-running to cancel it",
                    saved.plan_id
                )));
            }
        }
    }
    open(&inputs, progress).await
}

async fn earlier(inputs: &StartInputs<'_>, saved: &SavedPlan) -> Result<Earlier> {
    let state = match inputs.api.progress(saved.plan_id).await {
        Ok(state) => state,
        Err(error) if error.status() == Some(404) => return Ok(Earlier::Gone),
        Err(error) => return Err(error),
    };
    let is_same =
        saved.fingerprint == inputs.fingerprint && saved.chunk_size == inputs.draft.chunk_size;
    let is_live =
        matches!(state.handoff_state.as_str(), handoff::COLLECTING | handoff::HANDING_OFF);
    let is_handed_off = state.handoff_state == handoff::HANDED_OFF;
    let earlier = if is_same && (is_live || is_handed_off) {
        Earlier::Continue(state)
    } else if is_live {
        Earlier::Blocking
    } else {
        Earlier::Gone
    };
    Ok(earlier)
}

async fn open(inputs: &StartInputs<'_>, progress: &dyn Progress) -> Result<StartedPlan> {
    let opened = match inputs.api.open_draft(&inputs.draft.open).await {
        Ok(opened) => opened,
        Err(CliError::Api(failure)) if failure.reason.as_deref() == Some(ALREADY_RUNNING) => {
            clear_running(inputs, *failure, progress).await?;
            inputs.api.open_draft(&inputs.draft.open).await?
        }
        Err(error) => return Err(error),
    };
    if opened.chunk_size != inputs.draft.chunk_size {
        inputs.api.cancel(opened.plan_id).await?;
        return Err(CliError::Protocol(format!(
            "the server changed its chunk size from {} to {} bytes during the hash pass; publish \
             again",
            inputs.draft.chunk_size, opened.chunk_size
        )));
    }
    inputs
        .record
        .save(&SavedPlan {
            plan_id: opened.plan_id,
            api_url: inputs.api_url.to_owned(),
            fingerprint: inputs.fingerprint.to_owned(),
            chunk_size: opened.chunk_size,
        })
        .await?;
    Ok(StartedPlan { plan_id: opened.plan_id, earlier: None })
}

/// Cancels the running plan of the variant, or refuses with what to do.
async fn clear_running(
    inputs: &StartInputs<'_>,
    failure: ApiFailure,
    progress: &dyn Progress,
) -> Result<()> {
    let running = failure.extension_str(RUNNING_PLAN).and_then(|id| Uuid::parse_str(id).ok());
    let waiting = match running {
        Some(plan_id) => waiting_version(inputs.api, plan_id).await,
        None => None,
    };
    if let Some(version) = waiting {
        let detail = format!(
            "Version {version} of this variant waits for Publish. Publish or discard it in the \
             Studio, then publish again."
        );
        return Err(CliError::Api(Box::new(ApiFailure { detail, ..failure })));
    }
    if let (Some(plan_id), RunningPlan::Cancel) = (running, inputs.running_plan) {
        progress.status(&format!("Canceling the running plan {plan_id}"));
        return inputs.api.cancel(plan_id).await;
    }
    let detail =
        format!("{} Wait for it to finish, or rerun with --cancel-running.", failure.detail);
    Err(CliError::Api(Box::new(ApiFailure { detail, ..failure })))
}

/// The version of the plan when it waits for Publish with files that differ from the live
/// version. A failed read of the drafts leaves the plan to the generic refusal.
async fn waiting_version(api: &PlanApi, plan_id: Uuid) -> Option<u32> {
    let drafts = api.drafts().await.ok()?;
    drafts
        .into_iter()
        .find(|draft| draft.plan_id == plan_id)
        .filter(|draft| draft.waits_for_publish() && !draft.nothing_changed)
        .map(|draft| draft.version)
}
