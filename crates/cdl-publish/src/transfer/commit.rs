//! `POST .../files`: the requests that commit the files, within the limits of the server.
//!
//! One request holds at most 512 files, 4,096 extents and 2 MiB of JSON, and names each file id
//! once. A file with more extents commits in parts: each part names its first ordinal and goes in
//! a later request than the part before. Each request carries the gate receipts of the chunks
//! that its extents name. The commit is idempotent by file id, so a retried request is safe.

use std::collections::{HashMap, HashSet};

use cdl_core::{CliError, Result};
use uuid::Uuid;

use crate::wire::{CommittedFile, FileCommitResponse, PutReceipt};

/// The most files one file commit may carry.
pub const MAX_FILES: usize = 512;

/// The most extents one file commit may carry.
pub const MAX_EXTENTS: usize = 4096;

/// The largest body of one file commit, less the bytes of the envelope.
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024 - 64;

/// The JSON of one receipt without its two values.
const RECEIPT_ENVELOPE_BYTES: usize = 40;

/// The failed files that one message names.
const NAMED_FAILURES: usize = 5;

/// The receipts of the chunks that this run sent, by chunk digest. A chunk without a receipt was
/// known to the server and needs none.
#[derive(Debug, Clone, Default)]
pub struct Receipts {
    by_digest: HashMap<String, String>,
}

impl Receipts {
    fn get(&self, digest: &str) -> Option<&String> {
        self.by_digest.get(digest)
    }
}

impl Extend<(String, String)> for Receipts {
    fn extend<T: IntoIterator<Item = (String, String)>>(&mut self, receipts: T) {
        self.by_digest.extend(receipts);
    }
}

/// One commit request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Batch {
    pub files: Vec<CommittedFile>,
    pub receipts: Vec<PutReceipt>,
}

impl Batch {
    /// Removes the files with these ids, and the receipts of the chunks that only they name.
    pub fn remove_files(&mut self, ids: &HashSet<Uuid>) {
        if ids.is_empty() {
            return;
        }
        self.files.retain(|file| !ids.contains(&file.file_id));
        let named: HashSet<&str> = self
            .files
            .iter()
            .flat_map(|file| &file.extents)
            .map(|extent| extent.chunk_sha256.as_str())
            .collect();
        self.receipts.retain(|receipt| named.contains(receipt.chunk_sha256.as_str()));
    }
}

/// Cuts the files into requests, in order, each with the receipts of the chunks it names.
pub fn batches(files: Vec<CommittedFile>, receipts: &Receipts) -> Vec<Batch> {
    let mut batches = Vec::new();
    let mut open = Open::default();
    for part in files.into_iter().flat_map(parts) {
        if !open.takes(&part, receipts) {
            batches.push(std::mem::take(&mut open).batch);
        }
        open.add(part, receipts);
    }
    if !open.batch.files.is_empty() {
        batches.push(open.batch);
    }
    batches
}

/// The request that fills.
#[derive(Debug, Default)]
struct Open {
    batch: Batch,
    digests: HashSet<String>,
    extents: usize,
    bytes: usize,
}

impl Open {
    /// Whether the part fits into this request. An empty request takes every part.
    fn takes(&self, part: &CommittedFile, receipts: &Receipts) -> bool {
        self.batch.files.is_empty()
            || (self.batch.files.len() < MAX_FILES
                && self.extents + part.extents.len() <= MAX_EXTENTS
                && self.bytes + self.cost(part, receipts) <= MAX_BODY_BYTES
                && self.batch.files.iter().all(|file| file.file_id != part.file_id))
    }

    fn add(&mut self, part: CommittedFile, receipts: &Receipts) {
        self.bytes += self.cost(&part, receipts);
        self.extents += part.extents.len();
        for extent in &part.extents {
            if let Some(receipt) = receipts.get(&extent.chunk_sha256)
                && self.digests.insert(extent.chunk_sha256.clone())
            {
                self.batch.receipts.push(PutReceipt {
                    chunk_sha256: extent.chunk_sha256.clone(),
                    receipt: receipt.clone(),
                });
            }
        }
        self.batch.files.push(part);
    }

    /// The JSON bytes that the part and its receipts not yet in this request add.
    fn cost(&self, part: &CommittedFile, receipts: &Receipts) -> usize {
        let new: HashSet<&String> = part
            .extents
            .iter()
            .map(|extent| &extent.chunk_sha256)
            .filter(|digest| !self.digests.contains(*digest))
            .collect();
        let receipt_bytes: usize = new
            .into_iter()
            .filter_map(|digest| receipts.get(digest).map(|receipt| (digest, receipt)))
            .map(|(digest, receipt)| digest.len() + receipt.len() + RECEIPT_ENVELOPE_BYTES)
            .sum();
        json_length(part) + receipt_bytes
    }
}

/// A file in parts of at most [`MAX_EXTENTS`] extents. A file without an extent is one part.
fn parts(file: CommittedFile) -> Vec<CommittedFile> {
    if file.extents.len() <= MAX_EXTENTS {
        return vec![file];
    }
    file.extents
        .chunks(MAX_EXTENTS)
        .enumerate()
        .map(|(at, extents)| CommittedFile {
            extents: extents.to_vec(),
            first_ordinal: file.first_ordinal + at * MAX_EXTENTS,
            ..file.clone()
        })
        .collect()
}

fn json_length(file: &CommittedFile) -> usize {
    serde_json::to_vec(file).map_or(0, |bytes| bytes.len() + 1)
}

/// Refuses an answer that leaves a file uncommitted: a failed file stops the publish, and the
/// message names the first files with their reasons.
pub fn check(files: &[CommittedFile], response: &FileCommitResponse) -> Result<()> {
    if response.files.len() != files.len() {
        return Err(CliError::Protocol(format!(
            "the server answered {} file outcomes for {} files",
            response.files.len(),
            files.len()
        )));
    }
    let mut failed = Vec::new();
    for (file, outcome) in files.iter().zip(&response.files) {
        if outcome.file_id != file.file_id {
            return Err(CliError::Protocol(format!(
                "the server answered file {} for file {}",
                outcome.file_id, file.file_id
            )));
        }
        match outcome.state.to_ascii_lowercase().as_str() {
            "committed" | "ready" => {}
            "failed" => {
                let reason = outcome.failure_reason.as_deref().unwrap_or("no reason given");
                failed.push(format!("'{}' ({reason})", file.path));
            }
            other => {
                return Err(CliError::Protocol(format!(
                    "the server answered the state '{other}' for '{}'",
                    file.path
                )));
            }
        }
    }
    if failed.is_empty() {
        return Ok(());
    }
    let count = failed.len();
    failed.truncate(NAMED_FAILURES);
    Err(CliError::OperationFailed(format!(
        "the server refused {count} file(s): {}",
        failed.join(", ")
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::ChunkExtent;

    fn file(id: u128, extents: usize) -> CommittedFile {
        CommittedFile {
            file_id: Uuid::from_u128(id),
            download_id: Uuid::from_u128(99),
            path: format!("file-{id}"),
            size: extents as u64,
            is_executable: false,
            extents: (0..extents)
                .map(|at| ChunkExtent {
                    chunk_sha256: format!("{at:064x}"),
                    chunk_offset: 0,
                    length: 1,
                    slice_sha256: None,
                })
                .collect(),
            first_ordinal: 0,
        }
    }

    #[test]
    fn splits_a_long_file_into_ordered_parts_with_their_receipts() {
        let mut receipts = Receipts::default();
        receipts.extend([(format!("{MAX_EXTENTS:064x}"), "r-last".to_owned())]);
        let batches = batches(vec![file(1, MAX_EXTENTS + 1), file(2, 0)], &receipts);
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].files[0].first_ordinal, 0);
        assert_eq!(batches[0].receipts, Vec::<PutReceipt>::new());
        assert_eq!(batches[1].files[0].first_ordinal, MAX_EXTENTS);
        assert_eq!(batches[1].files[0].extents.len(), 1);
        assert_eq!(batches[1].receipts[0].receipt, "r-last");
        assert_eq!(batches[1].files[1].extents, Vec::<ChunkExtent>::new());
    }

    #[test]
    fn closes_a_request_at_the_file_limit_and_sends_a_receipt_once() {
        let mut receipts = Receipts::default();
        receipts.extend([(format!("{0:064x}", 0), "r0".to_owned())]);
        let files: Vec<_> = (0..=MAX_FILES as u128).map(|id| file(id, 1)).collect();
        let batches = batches(files, &receipts);
        let sizes: Vec<_> = batches.iter().map(|batch| batch.files.len()).collect();
        assert_eq!(sizes, [MAX_FILES, 1]);
        assert_eq!(batches[0].receipts.len(), 1);
        assert_eq!(batches[1].receipts.len(), 1);
    }
}
