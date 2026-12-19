//! `POST .../chunks`: what the server holds, by chunk digest and by file identity.
//!
//! The server never cuts a list, so each request stays within its limits: 512 chunk digests, 1,024
//! file identities whose sizes take at most 4,096 chunks. The answers come in the order of the
//! request. A `retry` answer (a delete of the stored object is pending) asks again after the wait
//! that the server names.

use std::sync::Arc;
use std::time::Duration;

use cdl_core::{CliError, Result};
use uuid::Uuid;

use crate::plan_api::PlanApi;
use crate::wire::{
    ChunkDigest, ChunkExtent, FileIdentity, NegotiationRequest, NegotiationResponse, answer,
};

/// The most chunk digests one negotiation request may carry.
pub const MAX_CHUNKS: usize = 512;

/// The most file identities one negotiation request may carry.
pub const MAX_FILES: usize = 1024;

/// The most extents that the answer to one negotiation request may name.
pub const MAX_ANSWER_EXTENTS: u64 = 4096;

/// Rounds of `retry` answers before the publish stops. With the 15 s wait of the server, a chunk
/// waits about three minutes in total, as in the Studio.
const MAX_RETRY_ROUNDS: u32 = 10;

/// The longest wait after a `retry` answer.
const MAX_RETRY_WAIT: Duration = Duration::from_secs(60);

/// What the sender does with one chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChunkAnswer {
    /// The server holds the chunk; no PUT.
    Known,
    /// The sender writes the chunk with this grant to one of the gate addresses.
    Put { grant: String, urls: Arc<[String]> },
}

/// Asks about every digest, at most [`MAX_CHUNKS`] in one request, until no answer is `retry`.
/// Answers in the order of `digests`.
pub async fn chunks(
    api: &PlanApi,
    plan_id: Uuid,
    digests: &[ChunkDigest],
) -> Result<Vec<ChunkAnswer>> {
    let mut answers: Vec<Option<ChunkAnswer>> = vec![None; digests.len()];
    let mut open: Vec<usize> = (0..digests.len()).collect();
    for round in 0.. {
        let mut wait = Duration::ZERO;
        let mut again = Vec::new();
        for batch in open.chunks(MAX_CHUNKS) {
            let request = NegotiationRequest {
                chunks: batch.iter().map(|at| digests[*at].clone()).collect(),
                files: Vec::new(),
            };
            let response = api.negotiate(plan_id, &request).await?;
            let urls: Arc<[String]> = response.upload_urls.clone().into();
            check_count("chunks", response.chunks.len(), batch.len())?;
            for (at, grant) in batch.iter().zip(&response.chunks) {
                if !grant.sha256.eq_ignore_ascii_case(&digests[*at].sha256) {
                    return Err(CliError::Protocol(format!(
                        "the server answered chunk {} for chunk {}",
                        grant.sha256, digests[*at].sha256
                    )));
                }
                match grant.answer.to_ascii_lowercase().as_str() {
                    answer::KNOWN => answers[*at] = Some(ChunkAnswer::Known),
                    answer::PUT => answers[*at] = Some(put_answer(grant, &urls)?),
                    answer::RETRY => {
                        let asked = Duration::from_secs(grant.retry_after_seconds.unwrap_or(1));
                        wait = wait.max(asked.clamp(Duration::from_secs(1), MAX_RETRY_WAIT));
                        again.push(*at);
                    }
                    answer::REFUSED => {
                        return Err(CliError::OperationFailed(format!(
                            "the server refuses chunk {}: the same bytes are stored as media \
                             that a version cannot use. Change the file and publish again",
                            grant.sha256
                        )));
                    }
                    other => {
                        return Err(CliError::Protocol(format!(
                            "the server answered '{other}' for chunk {}",
                            grant.sha256
                        )));
                    }
                }
            }
        }
        if again.is_empty() {
            break;
        }
        if round + 1 >= MAX_RETRY_ROUNDS {
            return Err(CliError::OperationFailed(format!(
                "the server held back {} chunk(s) for {MAX_RETRY_ROUNDS} rounds while it deletes \
                 their old copies; publish again later",
                again.len()
            )));
        }
        tokio::time::sleep(wait).await;
        open = again;
    }
    answers
        .into_iter()
        .map(|answer| answer.ok_or_else(|| CliError::Protocol("a chunk got no answer".to_owned())))
        .collect()
}

/// Asks which files the server holds by identity, within the limits of one request each.
/// Answers the extents of each held file, in the order of `identities`.
pub async fn files(
    api: &PlanApi,
    plan_id: Uuid,
    identities: &[FileIdentity],
    chunk_size: u64,
) -> Result<Vec<Option<Vec<ChunkExtent>>>> {
    let mut matches = Vec::with_capacity(identities.len());
    for batch in identity_batches(identities, chunk_size) {
        let request = NegotiationRequest { chunks: Vec::new(), files: batch.to_vec() };
        let NegotiationResponse { files, .. } = api.negotiate(plan_id, &request).await?;
        check_count("files", files.len(), batch.len())?;
        matches.extend(
            files.into_iter().map(|file| file.extents.filter(|extents| !extents.is_empty())),
        );
    }
    Ok(matches)
}

/// Splits the identities into requests of at most [`MAX_FILES`] files whose sizes take at most
/// [`MAX_ANSWER_EXTENTS`] chunks.
fn identity_batches(identities: &[FileIdentity], chunk_size: u64) -> Vec<&[FileIdentity]> {
    let mut batches = Vec::new();
    let mut start = 0;
    let mut extents = 0;
    for (at, identity) in identities.iter().enumerate() {
        let needs = identity.size.div_ceil(chunk_size.max(1)).max(1);
        if at > start && (at - start == MAX_FILES || extents + needs > MAX_ANSWER_EXTENTS) {
            batches.push(&identities[start..at]);
            start = at;
            extents = 0;
        }
        extents += needs;
    }
    if start < identities.len() {
        batches.push(&identities[start..]);
    }
    batches
}

fn put_answer(grant: &crate::wire::ChunkGrant, urls: &Arc<[String]>) -> Result<ChunkAnswer> {
    match grant.put_grant.as_deref().filter(|grant| !grant.is_empty()) {
        Some(header) if !urls.is_empty() => {
            Ok(ChunkAnswer::Put { grant: header.to_owned(), urls: Arc::clone(urls) })
        }
        _ => Err(CliError::Protocol(format!(
            "the server answered a put for chunk {} without a grant or an upload address",
            grant.sha256
        ))),
    }
}

fn check_count(member: &str, answered: usize, asked: usize) -> Result<()> {
    if answered == asked {
        return Ok(());
    }
    Err(CliError::Protocol(format!(
        "the server answered {answered} {member} for {asked} in the request"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(size: u64) -> FileIdentity {
        FileIdentity { size, chunk_integrity_sha256: "00".repeat(32) }
    }

    #[test]
    fn keeps_each_identity_request_within_the_file_and_extent_limits() {
        let small: Vec<_> = (0..MAX_FILES + 5).map(|_| identity(10)).collect();
        let sizes: Vec<_> = identity_batches(&small, 4).iter().map(|batch| batch.len()).collect();
        // Each file takes three chunks, so the file limit closes the first request at 3,072.
        assert_eq!(sizes, [1024, 5]);

        let large: Vec<_> = (0..3).map(|_| identity(2048 * 4)).collect();
        let sizes: Vec<_> = identity_batches(&large, 4).iter().map(|batch| batch.len()).collect();
        assert_eq!(sizes, [2, 1]);
        assert_eq!(identity_batches(&[], 4).len(), 0);
    }
}
