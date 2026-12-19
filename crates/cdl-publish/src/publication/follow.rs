//! After the start: write the rows, send the files, seal the rows, and follow the plan until the
//! server hands the version off.
//!
//! - The first write of each row names its totals, so the server checks the limits of the plan
//!   before a byte moves. A refusal of a limit (402) names the reason and the file.
//! - The seal repeats the row with `sealed`, as an update only (`If-Match: *`). A seal that meets
//!   a sealed row is done: a retry of a seal whose answer got lost meets one.
//! - A continued plan reads which rows exist and which are sealed, and which files of an open row
//!   the server holds, and sends only the rest.
//! - A file that the server fails later (a chunk that went missing, bytes that differ) is sent
//!   again, at most [`MAX_REPAIRS`] times. A run that does not wait for the version does this
//!   too before it returns.
//! - When every file is ready and the plan still collects, the draft waits: it holds the files of
//!   the live version (the plan is canceled, nothing changes), or it waits for Publish in the
//!   Studio.

use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use cdl_core::{CliError, DepotRole, Result};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::Wait;
use super::start::StartedPlan;
use crate::draft::{Draft, DraftIds};
use crate::identity::needed_extents;
use crate::plan_api::PlanApi;
use crate::plan_limit;
use crate::progress::Progress;
use crate::transfer::{Pending, Sent, Transfer};
use crate::wire::{FailedFile, FileState, LivePackage, PlanProgress, RowProgress, handoff};

/// How often the plan state is read while the server builds the version.
const POLL_INTERVAL: Duration = Duration::from_secs(2);

/// How long the tool follows a plan, as the completion timeout of the Studio.
const FOLLOW_TIMEOUT: Duration = Duration::from_hours(2);

/// How often one file is sent again after the server failed it.
const MAX_REPAIRS: u32 = 3;

/// The refusal reason of a write to a sealed row.
const ROW_SEALED: &str = "row-sealed";

/// Where the followed plan ended, and what moved.
#[derive(Debug, Clone, Copy)]
pub struct Followed {
    pub sent: Sent,
    pub end: End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// The server made the version live; the live version of the variant, when it reads.
    HandedOff(Option<LivePackage>),
    /// Every file is at the server. `version` names a version that waits for Publish.
    Uploaded { version: Option<u32> },
    /// The draft holds the files of the live version; the plan is canceled.
    Unchanged(Option<LivePackage>),
}

/// Why the follow stopped early, and whether the plan stays for a later run.
#[derive(Debug)]
pub struct Stopped {
    pub error: CliError,
    pub keeps_plan: bool,
}

impl From<CliError> for Stopped {
    fn from(error: CliError) -> Self {
        let keeps_plan = crate::transfer::retry::is_transient(&error);
        Self { error, keeps_plan }
    }
}

pub struct FollowInputs<'a> {
    pub api: &'a PlanApi,
    pub draft: &'a Draft,
    pub started: &'a StartedPlan,
    pub parallel: usize,
    pub wait: Wait,
}

pub async fn follow(
    inputs: FollowInputs<'_>,
    progress: &dyn Progress,
) -> Result<Followed, Stopped> {
    let FollowInputs { api, draft, started, parallel, wait } = inputs;
    let run = PlanRun { api, draft, plan_id: started.plan_id, ids: DraftIds::new(started.plan_id) };
    let transfer = Transfer::new(api, started.plan_id, draft, parallel, progress);
    let earlier = started.earlier.as_ref();
    if earlier.is_some_and(|state| state.handoff_state == handoff::HANDED_OFF) {
        return run.watch(&transfer, Sent::default(), progress).await;
    }
    let sent = run.upload(earlier, &transfer).await?;
    if wait == Wait::ForUploads {
        let sent = run.repair_failed(&transfer, sent, progress).await?;
        return Ok(Followed { sent, end: End::Uploaded { version: None } });
    }
    run.watch(&transfer, sent, progress).await
}

/// The plan of this run and the draft it holds.
struct PlanRun<'a> {
    api: &'a PlanApi,
    draft: &'a Draft,
    plan_id: Uuid,
    ids: DraftIds,
}

impl PlanRun<'_> {
    /// Writes the rows that the server lacks, sends the files of every open row and seals them.
    async fn upload(
        &self,
        earlier: Option<&PlanProgress>,
        transfer: &Transfer<'_>,
    ) -> Result<Sent> {
        let known: HashMap<Uuid, &RowProgress> = earlier
            .map(|state| state.rows.iter().map(|row| (row.download_id, row)).collect())
            .unwrap_or_default();
        let sender_id = sender_id(self.plan_id);
        let rows = self.row_order();
        for row in &rows {
            if !known.contains_key(&self.ids.row(*row)) {
                self.write_row(*row, sender_id, false).await?;
            }
        }
        let open: Vec<usize> = rows
            .into_iter()
            .filter(|row| !known.get(&self.ids.row(*row)).is_some_and(|state| state.sealed))
            .collect();
        let mut pending = Vec::new();
        for row in &open {
            let held = if known.contains_key(&self.ids.row(*row)) {
                self.api.file_states(self.plan_id, self.ids.row(*row)).await?
            } else {
                HashMap::new()
            };
            pending.extend(self.pending_files(*row, &held));
        }
        let sent = transfer.send(&pending).await?;
        for row in &open {
            self.write_row(*row, sender_id, true).await?;
        }
        Ok(sent)
    }

    /// The downloads first, so the layers that name them find them.
    fn row_order(&self) -> Vec<usize> {
        let (mut downloads, layers): (Vec<usize>, Vec<usize>) = (0..self.draft.rows.len())
            .partition(|at| self.draft.rows[*at].role == DepotRole::Download);
        downloads.extend(layers);
        downloads
    }

    async fn write_row(&self, row: usize, sender_id: Uuid, sealed: bool) -> Result<()> {
        let request = self.draft.row_request(row, self.ids, sender_id, sealed);
        match self.api.write_row(self.plan_id, self.ids.row(row), &request, sealed).await {
            Err(CliError::Api(failure))
                if sealed && failure.reason.as_deref() == Some(ROW_SEALED) =>
            {
                Ok(())
            }
            Err(CliError::Api(failure)) if failure.status == plan_limit::STATUS => {
                let label = self.draft.rows[row].label();
                let largest = self.draft.largest_file_of(row).map(|file| file.path.as_str());
                Err(plan_limit::explain(*failure, &label, largest))
            }
            written => written,
        }
    }

    /// The files of a row that the server does not hold whole. A failed file or one of another
    /// size goes again from its start; a part of a large file goes on at the extent count.
    fn pending_files(&self, row: usize, held: &HashMap<Uuid, FileState>) -> Vec<Pending> {
        let chunk_size = self.draft.chunk_size;
        let mut pending = Vec::new();
        for (at, file) in self.draft.files.iter().enumerate().filter(|(_, file)| file.row == row) {
            let Some(state) = held.get(&self.ids.file(at)) else {
                pending.push(Pending::whole(at));
                continue;
            };
            let is_failed = state.state.eq_ignore_ascii_case("failed") || state.size != file.size;
            let needed =
                usize::try_from(needed_extents(file.size, chunk_size)).unwrap_or(usize::MAX);
            if is_failed {
                pending.push(Pending::whole(at));
            } else if !state.state.eq_ignore_ascii_case("ready") && state.extent_count < needed {
                pending.push(Pending { file: at, from_extent: state.extent_count });
            }
        }
        pending
    }

    async fn watch(
        &self,
        transfer: &Transfer<'_>,
        mut sent: Sent,
        progress: &dyn Progress,
    ) -> Result<Followed, Stopped> {
        let deadline = Instant::now() + FOLLOW_TIMEOUT;
        let mut repairs: HashMap<Uuid, u32> = HashMap::new();
        let mut waiting_said = false;
        loop {
            let state = self.api.progress(self.plan_id).await?;
            match state.handoff_state.as_str() {
                handoff::HANDED_OFF => {
                    let end = End::HandedOff(self.live_package().await);
                    return Ok(Followed { sent, end });
                }
                handoff::FAILED => return Err(self.failed().await),
                _ => {}
            }
            if !state.failed_files.is_empty() {
                sent += self.repair(transfer, &state.failed_files, &mut repairs, progress).await?;
                continue;
            }
            if self.waits_without_handoff(&state)
                && let Some(end) = self.waiting_end().await?
            {
                return Ok(Followed { sent, end });
            }
            if !waiting_said {
                progress
                    .status("Every file is uploaded; waiting for the server to build the version");
                waiting_said = true;
            }
            if Instant::now() > deadline {
                return Err(Stopped {
                    error: CliError::OperationFailed(format!(
                        "plan {} did not finish within {} minutes; run the same command again to \
                         keep waiting",
                        self.plan_id,
                        FOLLOW_TIMEOUT.as_secs() / 60
                    )),
                    keeps_plan: true,
                });
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    }

    /// Sends the files that the server holds as failed again until it holds none, so a run that
    /// does not wait for the version returns only when every file is at the server.
    async fn repair_failed(
        &self,
        transfer: &Transfer<'_>,
        mut sent: Sent,
        progress: &dyn Progress,
    ) -> Result<Sent> {
        let mut repairs = HashMap::new();
        loop {
            let state = self.api.progress(self.plan_id).await?;
            if state.failed_files.is_empty() {
                return Ok(sent);
            }
            sent += self.repair(transfer, &state.failed_files, &mut repairs, progress).await?;
        }
    }

    /// Sends the failed files again from their start.
    async fn repair(
        &self,
        transfer: &Transfer<'_>,
        failed: &[FailedFile],
        repairs: &mut HashMap<Uuid, u32>,
        progress: &dyn Progress,
    ) -> Result<Sent> {
        let files = self.repairs(failed, repairs)?;
        progress.status(&format!("Uploading {} file(s) again after a server failure", files.len()));
        transfer.send(&files).await
    }

    /// The failed files to send again, within the budget of each file.
    fn repairs(
        &self,
        failed: &[FailedFile],
        repairs: &mut HashMap<Uuid, u32>,
    ) -> Result<Vec<Pending>> {
        let by_id: HashMap<Uuid, usize> =
            (0..self.draft.files.len()).map(|at| (self.ids.file(at), at)).collect();
        let mut files = Vec::with_capacity(failed.len());
        for file in failed {
            let Some(at) = by_id.get(&file.file_id) else {
                return Err(CliError::Protocol(format!(
                    "the plan names the file {} that this run did not send",
                    file.file_id
                )));
            };
            let count = repairs.entry(file.file_id).or_default();
            if *count >= MAX_REPAIRS {
                return Err(CliError::OperationFailed(format!(
                    "the server failed '{}' {MAX_REPAIRS} times ({})",
                    self.draft.files[*at].path, file.failure_reason
                )));
            }
            *count += 1;
            files.push(Pending::whole(*at));
        }
        Ok(files)
    }

    /// The plan still collects, but every row is sealed and every file is ready: the server did
    /// not claim the hand-off. A plan that hands off already needs no look at the drafts.
    fn waits_without_handoff(&self, state: &PlanProgress) -> bool {
        state.handoff_state == handoff::COLLECTING
            && state.rows.len() == self.draft.rows.len()
            && state.rows.iter().all(|row| row.sealed && row.ready_files >= row.expected_file_count)
    }

    /// The end of a complete plan that still collects, or `None` while the hand-off is due.
    async fn waiting_end(&self) -> Result<Option<End>> {
        let drafts = self.api.drafts().await?;
        let Some(draft) = drafts.into_iter().find(|draft| draft.plan_id == self.plan_id) else {
            return Ok(None);
        };
        if draft.publish_on_completion {
            return Ok(None);
        }
        // The server returned the plan from the hand-off, so nothing went live. The refusal
        // cancels the plan, and the same command publishes again after the page is fixed.
        if draft.page_not_ready && self.draft.open.publish_on_completion {
            return Err(self.api.page_not_ready());
        }
        if draft.nothing_changed {
            self.api.cancel(self.plan_id).await?;
            return Ok(Some(End::Unchanged(self.live_package().await)));
        }
        Ok(Some(End::Uploaded { version: Some(draft.version) }))
    }

    /// The live version of the variant; `None` when the read fails.
    async fn live_package(&self) -> Option<LivePackage> {
        let progress = self.api.creation_progress().await.ok()?;
        progress
            .variants
            .into_iter()
            .find(|variant| variant.variant_id == self.draft.open.variant_id)?
            .package
    }

    async fn failed(&self) -> Stopped {
        let reason = match self.api.creation_progress().await {
            Ok(progress) => progress
                .variants
                .into_iter()
                .find(|variant| variant.variant_id == self.draft.open.variant_id)
                .and_then(|variant| variant.last_error),
            Err(_) => None,
        };
        let reason = reason.unwrap_or_else(|| "no reason given".to_owned());
        Stopped {
            error: CliError::OperationFailed(format!("the server failed the version: {reason}")),
            keeps_plan: false,
        }
    }
}

/// The sender of this run: the server shows it as the sender of the rows. It differs from run to
/// run, so a continued plan shows the run that sends now.
fn sender_id(plan_id: Uuid) -> Uuid {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let mut hasher = Sha256::new();
    hasher.update(plan_id.as_bytes());
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(now.as_nanos().to_le_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0_u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    uuid::Builder::from_custom_bytes(bytes).into_uuid()
}
