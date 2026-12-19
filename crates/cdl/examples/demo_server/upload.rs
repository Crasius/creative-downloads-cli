//! The upload part of the publish protocol: the negotiation, the upload gate and the file
//! commits.
//!
//! The negotiation holds each file whose identity equals an unchanged file of version 3, so it
//! commits without a byte, and grants a PUT for every chunk. The gate checks each chunk against
//! the digest and the length of its grant and answers after a delay that grows with the chunk
//! size, so the progress bar of a recording moves for a few seconds. The router runs that check
//! before it takes the state lock, so the chunks in flight do not wait for each other's hash.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;
use wiremock::Request;

use crate::fixture::PreviousFile;
use crate::gateway::{Answer, Problem, problem, read_body, reply};
use crate::publish::PublishState;

/// A grant of the demo gate: `demo:<sha256>:<length>`.
const GRANT_PREFIX: &str = "demo:";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NegotiationRequest {
    #[serde(default)]
    chunks: Vec<ChunkDigest>,
    #[serde(default)]
    files: Vec<FileIdentity>,
}

#[derive(Deserialize)]
struct ChunkDigest {
    sha256: String,
    length: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileIdentity {
    size: u64,
    chunk_integrity_sha256: String,
}

#[derive(Deserialize)]
struct CommitRequest {
    files: Vec<CommittedFile>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommittedFile {
    file_id: Uuid,
    download_id: Uuid,
    size: u64,
}

/// `POST creations/{id}/package-plans/{plan}/chunks`.
pub fn negotiate(
    state: &PublishState,
    previous: &[PreviousFile],
    base: &str,
    plan: &str,
    request: &Request,
) -> Answer {
    state.plan(plan).ok_or_else(|| problem(404, "The plan does not exist."))?;
    let asked: NegotiationRequest = read_body(request)?;
    let files: Vec<Value> = asked
        .files
        .iter()
        .map(|file| {
            let held = previous.iter().any(|stored| {
                stored.size == file.size && stored.integrity == file.chunk_integrity_sha256
            });
            let extents = held.then(|| {
                json!([{
                    "chunkSha256": file.chunk_integrity_sha256, "chunkOffset": 0,
                    "length": file.size
                }])
            });
            json!({
                "size": file.size,
                "chunkIntegritySha256": file.chunk_integrity_sha256,
                "extents": extents,
            })
        })
        .collect();
    let chunks: Vec<Value> = asked
        .chunks
        .iter()
        .map(|chunk| {
            let grant = format!("{GRANT_PREFIX}{}:{}", chunk.sha256, chunk.length);
            json!({ "sha256": chunk.sha256, "answer": "put", "putGrant": grant })
        })
        .collect();
    let urls = [format!("{base}/gate/a/chunk"), format!("{base}/gate/b/chunk")];
    reply(200, &json!({ "chunks": chunks, "files": files, "uploadUrls": urls }))
}

/// The digest and the length of a chunk PUT whose bytes match its grant.
pub fn granted_chunk(request: &Request) -> Result<(String, u64), Problem> {
    let grant = request
        .headers
        .get("upload-grant")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix(GRANT_PREFIX))
        .ok_or_else(|| problem(403, "The chunk carries no grant of the demo gate."))?;
    let (sha256, length) = grant
        .split_once(':')
        .and_then(|(sha256, length)| Some((sha256, length.parse::<u64>().ok()?)))
        .ok_or_else(|| problem(403, "The grant of the chunk is not valid."))?;
    let actual = hex::encode(cdl_publish::identity::sha256(&request.body));
    let body_length = u64::try_from(request.body.len()).unwrap_or(u64::MAX);
    if actual != sha256 || body_length != length {
        return Err(problem(400, "The chunk does not match its grant."));
    }
    Ok((sha256.to_owned(), length))
}

/// `PUT gate/<origin>/chunk`: the upload gate stores one chunk and signs its receipt.
pub fn store_chunk(sha256: &str, length: u64) -> Answer {
    let receipt = json!({ "receipt": format!("demo-receipt-{sha256}") });
    Ok(reply(200, &receipt)?.set_delay(transfer_time(length, sha256)))
}

/// `POST creations/{id}/package-plans/{plan}/files`.
pub fn commit(state: &mut PublishState, plan: &str, request: &Request) -> Answer {
    let committed: CommitRequest = read_body(request)?;
    let current = state.plan_mut(plan)?;
    let mut outcomes = Vec::with_capacity(committed.files.len());
    for file in &committed.files {
        current.commit(file.download_id, file.file_id, file.size)?;
        outcomes.push(json!({ "fileId": file.file_id, "state": "committed" }));
    }
    reply(200, &json!({ "files": outcomes }))
}

/// About 4.5 to 9 MiB/s for one chunk, so eight chunks in flight move 35 to 70 MiB/s. The spread
/// comes from the digest, so every recording shows the same run.
fn transfer_time(length: u64, sha256: &str) -> Duration {
    let spread =
        sha256.get(..4).and_then(|head| u64::from_str_radix(head, 16).ok()).unwrap_or(0) % 110;
    let millis_per_mib = 110 + spread;
    Duration::from_millis(150 + length.saturating_mul(millis_per_mib) / (1024 * 1024))
}
