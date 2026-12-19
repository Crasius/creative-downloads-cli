//! The upload of the files of a draft, in waves of about [`WAVE_BYTES`].
//!
//! For each wave:
//!
//! 1. Ask by file identity. A content that the server holds as a file (of any version of the
//!    owner) commits with the extents of the answer, and no byte moves.
//! 2. A small content (1 byte to 1 MiB) goes into a chunk that it shares with other small contents
//!    of the wave (see `pack`). A larger content cuts into chunks of the chunk size, and the
//!    digests of the hash pass ask which chunks the server holds.
//! 3. Send each chunk that the server lacks to the upload gate, `parallel` at a time, and keep its
//!    receipt. A grant that the gate refuses gets a fresh one. Beside the PUTs, a large content
//!    commits the finished front part of its files (see `front`).
//! 4. Commit the files of the wave with their extents and the receipts, each file from the
//!    ordinal where its last step commit ended. A file that the server failed after a step
//!    commit drops out, and the repair of `follow` sends it again (see `continuation`).
//!
//! Each chunk is read again and checked against its digest, so a file that changed since the hash
//! pass stops the publish instead of sending other bytes. Memory stays at about `parallel` chunk
//! buffers. The commit of each wave keeps the plan active on the server.

pub mod commit;
mod continuation;
pub mod front;
pub mod gate;
pub mod negotiate;
pub mod pack;
pub mod retry;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use bytes::Bytes;
use cdl_core::{CliError, Result};
use uuid::Uuid;

use self::commit::{Batch, Receipts};
use self::front::{Ordinals, WaveState};
use self::gate::{ChunkPut, Stored, put_chunk, read_chunk};
use self::negotiate::ChunkAnswer;
use self::pack::Member;
use crate::draft::{Draft, DraftIds};
use crate::identity::{ChunkBounds, chunk_bounds, chunk_count, is_packed_size};
use crate::plan_api::PlanApi;
use crate::plan_limit;
use crate::progress::{Progress, Stage};
use crate::wire::{ChunkDigest, ChunkExtent, CommittedFile, FileIdentity};

/// The bytes of contents in one wave. A larger content is a wave of its own.
pub const WAVE_BYTES: u64 = 1 << 30;

/// The contents of one wave, so many small files still commit often.
pub const WAVE_CONTENTS: usize = 4096;

/// How often one chunk gets a fresh grant after the gate refused one.
const MAX_GRANT_REFRESHES: u32 = 3;

/// One file to send, and the extent to start at. A resume starts a file that the server holds in
/// part at the extent count of the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pending {
    pub file: usize,
    pub from_extent: usize,
}

impl Pending {
    pub fn whole(file: usize) -> Self {
        Self { file, from_extent: 0 }
    }
}

/// What a transfer moved.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sent {
    /// The bytes this run sent to the upload gate.
    pub sent_bytes: u64,
    /// The bytes that the server held already.
    pub held_bytes: u64,
}

impl std::ops::AddAssign for Sent {
    fn add_assign(&mut self, other: Self) {
        self.sent_bytes += other.sent_bytes;
        self.held_bytes += other.held_bytes;
    }
}

/// The upload engine of one plan.
pub struct Transfer<'a> {
    api: &'a PlanApi,
    plan_id: Uuid,
    draft: &'a Draft,
    ids: DraftIds,
    parallel: usize,
    progress: &'a dyn Progress,
    /// Spreads the PUTs over the origins of the gate.
    next_url: AtomicUsize,
}

/// Where the bytes of a content are: its first file.
#[derive(Debug, Clone)]
struct Source {
    path: String,
    absolute: PathBuf,
}

/// A chunk of a large content that the wave needs.
#[derive(Debug, Clone)]
struct WantedChunk {
    digest: ChunkDigest,
    source: Source,
    bounds: ChunkBounds,
    /// The bytes of every place in the wave that holds this chunk, for the progress.
    progress_bytes: u64,
}

/// One unit of work in flight.
enum Job {
    /// A chunk of a large content that the server lacks.
    Chunk { chunk: WantedChunk, grant: String, urls: Arc<[String]> },
    /// The small contents that share one chunk, by wave position.
    Pack(Vec<usize>),
}

/// What one job did.
#[derive(Debug)]
struct Done {
    /// The chunk that is at the gate now.
    digest: String,
    receipt: Option<String>,
    /// The extents of the contents of a pack, by wave position.
    extents: Vec<(usize, Vec<ChunkExtent>)>,
    sent: Sent,
}

impl<'a> Transfer<'a> {
    pub fn new(
        api: &'a PlanApi,
        plan_id: Uuid,
        draft: &'a Draft,
        parallel: usize,
        progress: &'a dyn Progress,
    ) -> Self {
        Self {
            api,
            plan_id,
            draft,
            ids: DraftIds::new(plan_id),
            parallel: parallel.max(1),
            progress,
            next_url: AtomicUsize::new(0),
        }
    }

    /// Sends and commits the files. Answers what moved.
    pub async fn send(&self, files: &[Pending]) -> Result<Sent> {
        let (contents, empties) = self.contents_of(files);
        let total = contents.iter().map(|at| self.draft.contents[*at].size).sum();
        self.progress.start(Stage::Uploading, total);
        let sent = self.send_waves(files, &contents, &empties).await;
        self.progress.finish();
        sent
    }

    /// The contents of the files in order without repeats, and the empty files.
    fn contents_of(&self, files: &[Pending]) -> (Vec<usize>, Vec<usize>) {
        let mut seen = HashSet::new();
        let mut contents = Vec::new();
        let mut empties = Vec::new();
        for pending in files {
            match self.draft.files[pending.file].content {
                Some(content) if seen.insert(content) => contents.push(content),
                Some(_) => {}
                None => empties.push(pending.file),
            }
        }
        (contents, empties)
    }

    async fn send_waves(
        &self,
        files: &[Pending],
        contents: &[usize],
        empties: &[usize],
    ) -> Result<Sent> {
        let mut ordinals: Ordinals =
            files.iter().map(|pending| (pending.file, pending.from_extent)).collect();
        let mut receipts = Receipts::default();
        let mut sent = Sent::default();
        let empty = empties.iter().map(|file| self.committed(*file, Vec::new(), 0)).collect();
        self.commit(commit::batches(empty, &receipts)).await?;
        for wave in waves(contents, self.draft) {
            let (extents, wave_sent) = self.store(&wave, &mut ordinals, &mut receipts).await?;
            sent += wave_sent;
            let mut committed = Vec::new();
            for (content, extents) in wave.iter().zip(extents) {
                for file in &self.draft.contents[*content].files {
                    if let Some(from) = ordinals.get(file).filter(|from| **from < extents.len()) {
                        committed.push(self.committed(*file, extents[*from..].to_vec(), *from));
                    }
                }
            }
            self.commit(commit::batches(committed, &receipts)).await?;
        }
        Ok(sent)
    }

    fn committed(
        &self,
        file: usize,
        extents: Vec<ChunkExtent>,
        first_ordinal: usize,
    ) -> CommittedFile {
        let draft_file = &self.draft.files[file];
        CommittedFile {
            file_id: self.ids.file(file),
            download_id: self.ids.row(draft_file.row),
            path: draft_file.path.clone(),
            size: draft_file.size,
            is_executable: draft_file.is_executable,
            extents,
            first_ordinal,
        }
    }

    /// Makes the server hold every content of the wave, and step-commits the large contents on
    /// the way. Answers the extents of each content, in the order of `wave`.
    async fn store(
        &self,
        wave: &[usize],
        ordinals: &mut Ordinals,
        receipts: &mut Receipts,
    ) -> Result<(Vec<Vec<ChunkExtent>>, Sent)> {
        let mut sent = Sent::default();
        let mut extents = self.held_files(wave, &mut sent).await?;
        let chunk_size = self.draft.chunk_size;
        let size_of = |at: usize| self.draft.contents[wave[at]].size;
        let (small, large): (Vec<usize>, Vec<usize>) = (0..wave.len())
            .filter(|at| extents[*at].is_none())
            .partition(|at| is_packed_size(size_of(*at), chunk_size));
        let mut jobs = self.chunk_jobs(wave, &large, &mut extents, &mut sent).await?;
        let packs = pack::plan(small.iter().map(|at| (*at, size_of(*at))), chunk_size);
        jobs.extend(packs.into_iter().map(Job::Pack));
        let state = WaveState { wave, extents: &mut extents, ordinals, receipts };
        sent += front::send_jobs(self, &large, jobs, state).await?;
        let extents = extents
            .into_iter()
            .map(|extents| {
                extents.ok_or_else(|| CliError::Protocol("a content got no extents".to_owned()))
            })
            .collect::<Result<_>>()?;
        Ok((extents, sent))
    }

    /// Asks which contents the server holds as files. Answers their extents, by wave position.
    async fn held_files(
        &self,
        wave: &[usize],
        sent: &mut Sent,
    ) -> Result<Vec<Option<Vec<ChunkExtent>>>> {
        let identities: Vec<FileIdentity> = wave
            .iter()
            .map(|at| {
                let content = &self.draft.contents[*at];
                FileIdentity {
                    size: content.size,
                    chunk_integrity_sha256: content.integrity.clone(),
                }
            })
            .collect();
        let held =
            negotiate::files(self.api, self.plan_id, &identities, self.draft.chunk_size).await?;
        for (identity, extents) in identities.iter().zip(&held) {
            if extents.is_some() {
                sent.held_bytes += identity.size;
                self.progress.advance(identity.size);
            }
        }
        Ok(held)
    }

    /// The extents of the large contents, and a PUT for each of their chunks that the server
    /// lacks. A chunk that several places hold is asked and sent once.
    async fn chunk_jobs(
        &self,
        wave: &[usize],
        large: &[usize],
        extents: &mut [Option<Vec<ChunkExtent>>],
        sent: &mut Sent,
    ) -> Result<Vec<Job>> {
        let chunk_size = self.draft.chunk_size;
        let mut wanted: Vec<WantedChunk> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();
        for at in large {
            let content = &self.draft.contents[wave[*at]];
            let source = self.source_of(wave[*at]);
            if content.digests.len() as u64 != chunk_count(content.size, chunk_size) {
                return Err(CliError::Protocol(format!(
                    "'{}' has {} digests for its chunks",
                    source.path,
                    content.digests.len()
                )));
            }
            let mut content_extents = Vec::with_capacity(content.digests.len());
            for (bounds, digest) in
                chunk_bounds(content.size, chunk_size).zip(content.digests.iter())
            {
                let sha256 = hex::encode(digest);
                content_extents.push(ChunkExtent {
                    chunk_sha256: sha256.clone(),
                    chunk_offset: 0,
                    length: bounds.length,
                    slice_sha256: None,
                });
                if let Some(known) = index.get(&sha256) {
                    wanted[*known].progress_bytes += bounds.length;
                    continue;
                }
                index.insert(sha256.clone(), wanted.len());
                wanted.push(WantedChunk {
                    digest: ChunkDigest { sha256, length: bounds.length },
                    source: source.clone(),
                    bounds,
                    progress_bytes: bounds.length,
                });
            }
            extents[*at] = Some(content_extents);
        }
        let digests: Vec<ChunkDigest> = wanted.iter().map(|chunk| chunk.digest.clone()).collect();
        let answers = negotiate::chunks(self.api, self.plan_id, &digests).await?;
        let mut jobs = Vec::new();
        for (chunk, answer) in wanted.into_iter().zip(answers) {
            match answer {
                ChunkAnswer::Known => {
                    sent.held_bytes += chunk.digest.length;
                    self.progress.advance(chunk.progress_bytes);
                }
                ChunkAnswer::Put { grant, urls } => jobs.push(Job::Chunk { chunk, grant, urls }),
            }
        }
        Ok(jobs)
    }

    async fn run(&self, job: Job, wave: &[usize]) -> Result<Done> {
        match job {
            Job::Chunk { chunk, grant, urls } => self.send_chunk(chunk, grant, urls).await,
            Job::Pack(positions) => self.send_pack(&positions, wave).await,
        }
    }

    async fn send_chunk(
        &self,
        chunk: WantedChunk,
        grant: String,
        urls: Arc<[String]>,
    ) -> Result<Done> {
        let bytes = read_chunk(chunk.source.absolute.clone(), chunk.bounds).await?;
        if hex::encode(bytes.digest) != chunk.digest.sha256 {
            return Err(changed_on_disk(&chunk.source.path));
        }
        let receipt = self.put(&chunk.digest, grant, urls, bytes.bytes).await?;
        self.progress.advance(chunk.progress_bytes);
        Ok(Done::stored(&chunk.digest, receipt))
    }

    /// Joins the small contents into one chunk and sends it unless the server holds it. Each
    /// content is one extent; in a chunk with other contents the extent names its own SHA-256.
    async fn send_pack(&self, positions: &[usize], wave: &[usize]) -> Result<Done> {
        let members =
            positions.iter().map(|at| self.member(wave[*at])).collect::<Result<Vec<Member>>>()?;
        let joined = pack::read(members.clone()).await?;
        let digest =
            ChunkDigest { sha256: hex::encode(joined.digest), length: joined.bytes.len() as u64 };
        let answer = negotiate::chunks(self.api, self.plan_id, std::slice::from_ref(&digest))
            .await?
            .pop()
            .ok_or_else(|| CliError::Protocol("a shared chunk got no answer".to_owned()))?;
        let receipt = match answer {
            ChunkAnswer::Known => None,
            ChunkAnswer::Put { grant, urls } => {
                self.put(&digest, grant, urls, joined.bytes.clone()).await?
            }
        };
        let is_shared = members.len() > 1;
        let mut done = Done::stored(&digest, receipt);
        done.extents = positions
            .iter()
            .zip(&members)
            .zip(&joined.offsets)
            .map(|((at, member), offset)| {
                let extent = ChunkExtent {
                    chunk_sha256: digest.sha256.clone(),
                    chunk_offset: *offset,
                    length: member.size,
                    slice_sha256: is_shared.then(|| hex::encode(member.digest)),
                };
                (*at, vec![extent])
            })
            .collect();
        self.progress.advance(digest.length);
        Ok(done)
    }

    /// PUTs one chunk, and gets a fresh grant for a refused one. Answers the receipt, or `None`
    /// when the server holds the chunk meanwhile.
    async fn put(
        &self,
        digest: &ChunkDigest,
        grant: String,
        urls: Arc<[String]>,
        body: Bytes,
    ) -> Result<Option<String>> {
        let (mut grant, mut urls) = (grant, urls);
        for _ in 0..=MAX_GRANT_REFRESHES {
            let first_url = self.next_url.fetch_add(1, Ordering::Relaxed) % urls.len();
            let put = ChunkPut { grant: &grant, urls: &urls, first_url };
            if let Stored::Receipt(receipt) =
                put_chunk(self.api.raw_http(), &put, body.clone()).await?
            {
                return Ok(Some(receipt));
            }
            let fresh =
                negotiate::chunks(self.api, self.plan_id, std::slice::from_ref(digest)).await?;
            match fresh.into_iter().next() {
                Some(ChunkAnswer::Known) => return Ok(None),
                Some(ChunkAnswer::Put { grant: next, urls: next_urls }) => {
                    grant = next;
                    urls = next_urls;
                }
                None => {
                    return Err(CliError::Protocol(format!(
                        "chunk {} got no fresh grant",
                        digest.sha256
                    )));
                }
            }
        }
        Err(CliError::OperationFailed(format!(
            "the upload gate refused {} grants for chunk {} in a row",
            MAX_GRANT_REFRESHES + 1,
            digest.sha256
        )))
    }

    /// Sends the commit requests in order, and stops at the first one that the server refuses or
    /// that fails a file. A 402 names the file it refuses. A continuation of a file that the
    /// server failed meanwhile drops out with its later parts (see `continuation`). Answers the
    /// ids of the dropped files.
    async fn commit(&self, batches: Vec<Batch>) -> Result<HashSet<Uuid>> {
        let mut dropped = HashSet::new();
        for mut batch in batches {
            batch.remove_files(&dropped);
            self.commit_batch(batch, &mut dropped).await?;
        }
        Ok(dropped)
    }

    /// Sends one commit request until the server takes it, each time without the files that it
    /// failed after an earlier commit.
    async fn commit_batch(&self, mut batch: Batch, dropped: &mut HashSet<Uuid>) -> Result<()> {
        while !batch.files.is_empty() {
            let error = match self.api.commit(self.plan_id, &batch.files, &batch.receipts).await {
                Ok(response) => return commit::check(&batch.files, &response),
                Err(error) => error,
            };
            let failed = continuation::failed_files(self, &batch.files, &error).await?;
            if failed.is_empty() {
                return Err(self.plan_limit(error, &batch.files));
            }
            batch.remove_files(&failed);
            dropped.extend(failed);
        }
        Ok(())
    }

    /// A commit refuses a file above the per-file limit of the plan with 402; the answer names its
    /// size, so the message names the file and its download.
    fn plan_limit(&self, error: CliError, files: &[CommittedFile]) -> CliError {
        let CliError::Api(failure) = error else {
            return error;
        };
        if failure.status != plan_limit::STATUS {
            return CliError::Api(failure);
        }
        let size = plan_limit::file_size(&failure);
        let named = size.and_then(|size| files.iter().find(|file| file.size == size));
        let download = named
            .or(files.first())
            .and_then(|file| {
                (0..self.draft.rows.len()).find(|at| self.ids.row(*at) == file.download_id)
            })
            .map_or_else(|| "the version".to_owned(), |at| self.draft.rows[at].label());
        plan_limit::explain(*failure, &download, named.map(|file| file.path.as_str()))
    }

    fn source_of(&self, content: usize) -> Source {
        let file = &self.draft.files[self.draft.contents[content].files[0]];
        Source { path: file.path.clone(), absolute: file.absolute.clone() }
    }

    fn member(&self, content: usize) -> Result<Member> {
        let source = self.source_of(content);
        let content = &self.draft.contents[content];
        let digest = *content
            .digests
            .first()
            .ok_or_else(|| CliError::Protocol(format!("'{}' was not hashed", source.path)))?;
        Ok(Member { path: source.path, absolute: source.absolute, size: content.size, digest })
    }
}

impl Done {
    fn stored(digest: &ChunkDigest, receipt: Option<String>) -> Self {
        let sent = match receipt {
            Some(_) => Sent { sent_bytes: digest.length, held_bytes: 0 },
            None => Sent { sent_bytes: 0, held_bytes: digest.length },
        };
        Self { digest: digest.sha256.clone(), receipt, extents: Vec::new(), sent }
    }
}

/// Cuts the contents into waves of at most [`WAVE_BYTES`] and [`WAVE_CONTENTS`], in order.
fn waves(contents: &[usize], draft: &Draft) -> Vec<Vec<usize>> {
    let mut waves = Vec::new();
    let mut current = Vec::new();
    let mut bytes = 0;
    for content in contents {
        let size = draft.contents[*content].size;
        let is_full = current.len() == WAVE_CONTENTS || bytes + size > WAVE_BYTES;
        if is_full && !current.is_empty() {
            waves.push(std::mem::take(&mut current));
            bytes = 0;
        }
        current.push(*content);
        bytes += size;
    }
    if !current.is_empty() {
        waves.push(current);
    }
    waves
}

fn changed_on_disk(path: &str) -> CliError {
    CliError::Input(format!("'{path}' changed on disk since it was hashed; publish again"))
}
