//! Step commits: a large content commits the finished front part of its files while its later
//! chunks still send.
//!
//! The server reads (attests) a chunk only after a commit names it. A file that commits once,
//! after its last chunk, makes the finalize wait for the reads of all its chunks: about 36 s for
//! a large file. So a file commits its front part each time [`STEP_COMMIT_EXTENTS`] more of its
//! extents are at the gate, and the commit at the end of the wave sends only the rest.
//!
//! - A chunk is at the gate when the negotiation answers `known` or when its PUT ends. The front
//!   part of a content is the run of extents from its start whose chunks are all at the gate.
//! - A step commit sends the extents of the front part that a file did not commit yet, from the
//!   ordinal where the file goes on. It leaves only while chunks of the wave still send.
//! - One commit of a content runs at a time, and the next step goes on at the end of the last
//!   one. A step above 4,096 extents goes in parts, in order (see `commit`).
//! - A step commit that the server fails stops the publish, as every failed commit does, so no
//!   PUT and no commit of the file follows. A lost answer sends the same request again.
//! - The server can fail a file after one of its steps. It then refuses the next step, and the
//!   file drops out of this send (see `continuation`); the repair of `follow` sends it again.
//! - A later run continues at the extent count of the server. The record of the plan exists
//!   before the first commit, and its fingerprint covers every chunk digest, so the extents
//!   before that count are the ones this run would send.
//!
//! `send_jobs` runs the jobs of a wave and the step commits beside them; `Fronts` holds the pure
//! decisions, so the rules are tested without a network.

use std::collections::{HashMap, HashSet};

use cdl_core::Result;
use futures::stream::FuturesUnordered;
use futures::{StreamExt, stream};

use super::commit::{self, Batch, Receipts};
use super::{Job, Sent, Transfer};
use crate::wire::ChunkExtent;

/// A content commits its front part each time this many more of its extents are at the gate:
/// 160 MiB at the 10 MiB chunk size of the server. Our own budget, the same as the Studio's.
pub const STEP_COMMIT_EXTENTS: usize = 16;

/// The ordinal where each pending file goes on, by draft file: the extent count of the server at
/// the start, then the end of its last step commit.
pub(super) type Ordinals = HashMap<usize, usize>;

/// The state of one wave that its jobs and step commits change.
pub(super) struct WaveState<'w> {
    pub(super) wave: &'w [usize],
    /// The extents of each content, by wave position; a pack fills those of its contents.
    pub(super) extents: &'w mut [Option<Vec<ChunkExtent>>],
    pub(super) ordinals: &'w mut Ordinals,
    pub(super) receipts: &'w mut Receipts,
}

/// Runs the jobs of a wave, `parallel` at a time, and beside them the step commits of the large
/// contents whose front part grew. A step leaves only while a job still runs; the commit of the
/// wave sends the rest. Ends when every job and every step commit ended, or at the first failure.
pub(super) async fn send_jobs(
    transfer: &Transfer<'_>,
    large: &[usize],
    jobs: Vec<Job>,
    state: WaveState<'_>,
) -> Result<Sent> {
    let mut fronts = fronts_of(transfer, large, &jobs, &state);
    let wave = state.wave;
    let mut open = jobs.len();
    let mut sent = Sent::default();
    let mut running =
        stream::iter(jobs).map(|job| transfer.run(job, wave)).buffer_unordered(transfer.parallel);
    let mut steps = FuturesUnordered::new();
    let mut grown = fronts.positions();
    loop {
        let due =
            if open > 0 { due_steps(transfer, &mut fronts, &mut grown, &state) } else { vec![] };
        for (step, batches) in due {
            steps
                .push(async move { transfer.commit(batches).await.map(|dropped| (step, dropped)) });
        }
        tokio::select! {
            Some(done) = running.next(), if open > 0 => {
                let done = done?;
                open -= 1;
                sent += done.sent;
                grown.extend(fronts.stored(&done.digest));
                state.receipts.extend(done.receipt.map(|receipt| (done.digest, receipt)));
                for (at, pack_extents) in done.extents {
                    state.extents[at] = Some(pack_extents);
                }
            }
            Some(step) = steps.next(), if !steps.is_empty() => {
                let (step, dropped) = step?;
                let is_dropped = |file: usize| dropped.contains(&transfer.ids.file(file));
                fronts.committed(&step, is_dropped, state.ordinals);
                grown.push(step.at);
            }
            else => break,
        }
    }
    Ok(sent)
}

/// The front parts of the large contents of the wave: a chunk with a PUT job is not at the gate
/// yet.
fn fronts_of(
    transfer: &Transfer<'_>,
    large: &[usize],
    jobs: &[Job],
    state: &WaveState<'_>,
) -> Fronts {
    let lacking: HashSet<&str> = jobs
        .iter()
        .filter_map(|job| match job {
            Job::Chunk { chunk, .. } => Some(chunk.digest.sha256.as_str()),
            Job::Pack(_) => None,
        })
        .collect();
    let mut fronts = Fronts::default();
    for at in large {
        let Some(content_extents) = state.extents[*at].as_deref() else {
            continue;
        };
        let files = transfer.draft.contents[state.wave[*at]].files.iter().copied();
        fronts.add(
            *at,
            content_extents.iter().map(|extent| extent.chunk_sha256.as_str()),
            &lacking,
            files.filter(|file| state.ordinals.contains_key(file)).collect(),
        );
    }
    fronts
}

/// The step commits that the grown contents need now, each with its requests: every file of a
/// step with its extents `from..to`. Empties `grown`.
fn due_steps(
    transfer: &Transfer<'_>,
    fronts: &mut Fronts,
    grown: &mut Vec<usize>,
    state: &WaveState<'_>,
) -> Vec<(Step, Vec<Batch>)> {
    let mut due = Vec::new();
    for step in grown.drain(..).filter_map(|at| fronts.step(at, state.ordinals)) {
        let content_extents = state.extents[step.at]
            .as_deref()
            .expect("a large content has its extents before its first job runs");
        let files = step
            .files
            .iter()
            .map(|file| {
                let part = content_extents[file.from..file.to].to_vec();
                transfer.committed(file.file, part, file.from)
            })
            .collect();
        due.push((step, commit::batches(files, state.receipts)));
    }
    due
}

/// The front parts of the large contents of one wave.
#[derive(Debug, Default)]
struct Fronts {
    /// By wave position.
    contents: HashMap<usize, Front>,
    /// The places of each chunk that is not at the gate yet: wave position and extent position.
    waiting: HashMap<String, Vec<(usize, usize)>>,
}

#[derive(Debug)]
struct Front {
    at_gate: Vec<bool>,
    /// The extents from the start whose chunks are all at the gate.
    reached: usize,
    /// The pending files that hold the content.
    files: Vec<usize>,
    committing: bool,
}

/// One step commit of the content at wave position `at`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Step {
    at: usize,
    files: Vec<StepFile>,
}

/// One file of a step and its extents `from..to`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StepFile {
    file: usize,
    from: usize,
    to: usize,
}

impl Fronts {
    /// Adds the large content at wave position `at`: the chunk digest of each extent in file
    /// order, the chunks that the server lacks yet, and the pending files that hold the content.
    fn add<'d>(
        &mut self,
        at: usize,
        digests: impl IntoIterator<Item = &'d str>,
        lacking: &HashSet<&str>,
        files: Vec<usize>,
    ) {
        let mut at_gate = Vec::new();
        for (position, digest) in digests.into_iter().enumerate() {
            let is_lacking = lacking.contains(digest);
            if is_lacking {
                self.waiting.entry(digest.to_owned()).or_default().push((at, position));
            }
            at_gate.push(!is_lacking);
        }
        let reached = at_gate.iter().take_while(|stored| **stored).count();
        self.contents.insert(at, Front { at_gate, reached, files, committing: false });
    }

    /// The wave positions of the contents.
    fn positions(&self) -> Vec<usize> {
        self.contents.keys().copied().collect()
    }

    /// Marks a chunk at the gate. Answers the contents whose front part grew.
    fn stored(&mut self, digest: &str) -> Vec<usize> {
        let mut grown = Vec::new();
        for (at, position) in self.waiting.remove(digest).unwrap_or_default() {
            let Some(front) = self.contents.get_mut(&at) else {
                continue;
            };
            if let Some(stored) = front.at_gate.get_mut(position) {
                *stored = true;
            }
            let before = front.reached;
            while front.at_gate.get(front.reached).copied().unwrap_or(false) {
                front.reached += 1;
            }
            if front.reached > before && !grown.contains(&at) {
                grown.push(at);
            }
        }
        grown
    }

    /// The step commit that the content at `at` needs now: each file whose front part holds
    /// [`STEP_COMMIT_EXTENTS`] or more extents that it did not commit. `None` while a commit of
    /// the content runs.
    fn step(&mut self, at: usize, ordinals: &Ordinals) -> Option<Step> {
        let front = self.contents.get_mut(&at).filter(|front| !front.committing)?;
        let reached = front.reached;
        let files: Vec<StepFile> = front
            .files
            .iter()
            .filter_map(|file| {
                let from = *ordinals.get(file)?;
                let is_due = reached >= from.saturating_add(STEP_COMMIT_EXTENTS);
                is_due.then_some(StepFile { file: *file, from, to: reached })
            })
            .collect();
        if files.is_empty() {
            return None;
        }
        front.committing = true;
        Some(Step { at, files })
    }

    /// Ends a step commit that the server took: its files go on at the end of the step. A file
    /// that dropped out (see `continuation`) commits no more in this send.
    fn committed(
        &mut self,
        step: &Step,
        is_dropped: impl Fn(usize) -> bool,
        ordinals: &mut Ordinals,
    ) {
        for file in &step.files {
            if is_dropped(file.file) {
                ordinals.remove(&file.file);
            } else {
                ordinals.insert(file.file, file.to);
            }
        }
        if let Some(front) = self.contents.get_mut(&step.at) {
            front.committing = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digests(count: usize) -> Vec<String> {
        (0..count).map(|at| format!("{at:064x}")).collect()
    }

    /// One content with the chunks at wave position 0, held by the files with their ordinals.
    /// The server holds the chunks before `known`.
    fn one_content(
        chunks: &[String],
        known: usize,
        files: &[(usize, usize)],
    ) -> (Fronts, Ordinals) {
        let lacking: HashSet<&str> = chunks[known..].iter().map(String::as_str).collect();
        let mut fronts = Fronts::default();
        let pending = files.iter().map(|(file, _)| *file).collect();
        fronts.add(0, chunks.iter().map(String::as_str), &lacking, pending);
        (fronts, files.iter().copied().collect())
    }

    #[test]
    fn steps_only_when_sixteen_extents_from_the_start_are_at_the_gate() {
        let chunks = digests(40);
        let (mut fronts, ordinals) = one_content(&chunks, 0, &[(7, 0)]);
        for at in (0..16).filter(|at| *at != 3) {
            fronts.stored(&chunks[at]);
        }
        assert_eq!(fronts.step(0, &ordinals), None, "the gap at extent 3 holds the front back");
        assert_eq!(fronts.stored(&chunks[3]), [0]);
        let step = fronts.step(0, &ordinals);
        assert_eq!(step, Some(Step { at: 0, files: vec![StepFile { file: 7, from: 0, to: 16 }] }));
    }

    #[test]
    fn runs_one_step_at_a_time_and_goes_on_at_the_end_of_the_last() {
        let chunks = digests(40);
        let (mut fronts, mut ordinals) = one_content(&chunks, 0, &[(7, 0)]);
        for chunk in &chunks[..20] {
            fronts.stored(chunk);
        }
        let first = fronts.step(0, &ordinals).unwrap();
        assert_eq!(first.files[0].to, 20);
        for chunk in &chunks[20..] {
            fronts.stored(chunk);
        }
        assert_eq!(fronts.step(0, &ordinals), None, "the first step still runs");
        fronts.committed(&first, |_| false, &mut ordinals);
        assert_eq!(ordinals[&7], 20);
        let second = fronts.step(0, &ordinals).unwrap();
        assert_eq!(second.files, [StepFile { file: 7, from: 20, to: 40 }]);
    }

    #[test]
    fn steps_each_file_from_its_own_ordinal() {
        let chunks = digests(40);
        // The server holds the first 20 chunks, and file 8 holds 20 extents already.
        let (mut fronts, mut ordinals) = one_content(&chunks, 20, &[(7, 0), (8, 20)]);
        let first = fronts.step(0, &ordinals).unwrap();
        assert_eq!(first.files, [StepFile { file: 7, from: 0, to: 20 }]);
        fronts.committed(&first, |_| false, &mut ordinals);
        for chunk in &chunks[20..36] {
            fronts.stored(chunk);
        }
        let second = fronts.step(0, &ordinals).unwrap();
        assert_eq!(
            second.files,
            [StepFile { file: 7, from: 20, to: 36 }, StepFile { file: 8, from: 20, to: 36 }]
        );
    }
}
