//! One chunk at the upload gate: read it from disk, then PUT it with its grant.
//!
//! The gate takes every chunk at one fixed address for each origin. The grant goes in the
//! `Upload-Grant` header, and the body length must equal the length that the grant names. The
//! gate checks the SHA-256 of the body against the content key of the grant and refuses other
//! bytes with 400. A stored chunk answers `{"receipt": "..."}`; the commit sends the receipt as
//! the proof that this plan wrote the chunk.
//!
//! The chunk is read whole into memory, because a retry sends it again. The buffer lives until the
//! PUT succeeds or fails for good, so the memory of a publish is bounded by (chunks in flight) x
//! (chunk size).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use bytes::Bytes;
use cdl_core::{ApiFailure, CliError, Result};
use reqwest::header::{CONTENT_TYPE, HeaderValue};
use reqwest_retry::policies::ExponentialBackoff;
use reqwest_retry::{Jitter, RetryDecision, RetryPolicy};

use super::retry::{PutOutcome, put_outcome};
use crate::identity::{ChunkBounds, ChunkDigest, sha256};
use crate::wire::GateReceipt;

/// The request header that carries the grant.
const GRANT_HEADER: &str = "Upload-Grant";

/// One PUT may take this long; 10 MiB over a 1 Mbit/s uplink takes about 90 s.
const PUT_TIMEOUT: Duration = Duration::from_secs(600);

/// How often a chunk PUT is tried again after a transient failure.
const PUT_RETRIES: u32 = 9;

/// A chunk in memory with its digest.
#[derive(Debug, Clone)]
pub struct ChunkBytes {
    pub bytes: Bytes,
    pub digest: ChunkDigest,
}

/// Reads one chunk on the blocking pool and hashes it there.
pub async fn read_chunk(path: PathBuf, bounds: ChunkBounds) -> Result<ChunkBytes> {
    tokio::task::spawn_blocking(move || {
        let length = usize::try_from(bounds.length)
            .map_err(|_| CliError::Input("a chunk does not fit into memory".to_owned()))?;
        let mut file = File::open(&path)?;
        file.seek(SeekFrom::Start(bounds.offset))?;
        let mut buffer = vec![0_u8; length];
        file.read_exact(&mut buffer).map_err(|error| {
            CliError::Input(format!(
                "{} changed on disk during the publish (cannot read chunk {}: {error})",
                path.display(),
                bounds.position
            ))
        })?;
        let digest = sha256(&buffer);
        Ok(ChunkBytes { bytes: Bytes::from(buffer), digest })
    })
    .await
    .map_err(|error| CliError::Io(std::io::Error::other(error)))?
}

/// The grant of one chunk and the gate addresses that take it.
#[derive(Debug, Clone)]
pub struct ChunkPut<'a> {
    pub grant: &'a str,
    pub urls: &'a [String],
    /// The address to start with; a retry moves on to the next one.
    pub first_url: usize,
}

/// How a PUT ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stored {
    /// The gate stored the chunk and signed this receipt.
    Receipt(String),
    /// The gate refused the grant (403): it expired, or the gate cannot verify it. The caller
    /// asks for a fresh grant.
    GrantRefused,
}

/// Sends one chunk until the gate stores it or refuses its grant, and retries transient failures
/// with backoff. Full jitter keeps parallel chunks that failed together from retrying together.
pub async fn put_chunk(http: &reqwest::Client, put: &ChunkPut<'_>, body: Bytes) -> Result<Stored> {
    let backoff = ExponentialBackoff::builder()
        .retry_bounds(Duration::from_secs(1), Duration::from_secs(30))
        .jitter(Jitter::Full)
        .build_with_max_retries(PUT_RETRIES);
    let started = SystemTime::now();
    let mut retries = 0;
    loop {
        let url = &put.urls[(put.first_url + retries as usize) % put.urls.len()];
        let (status, text) = send(http, url, put.grant, body.clone()).await;
        match put_outcome(status) {
            PutOutcome::Stored => return receipt_of(url, &text).map(Stored::Receipt),
            PutOutcome::RefreshGrant => return Ok(Stored::GrantRefused),
            PutOutcome::Retry => match backoff.should_retry(started, retries) {
                RetryDecision::Retry { execute_after } => {
                    let wait = execute_after.duration_since(SystemTime::now()).unwrap_or_default();
                    tokio::time::sleep(wait).await;
                    retries += 1;
                }
                RetryDecision::DoNotRetry => {
                    let detail =
                        format!("a chunk failed {} times: {}", retries + 1, problem_detail(&text));
                    return Err(match status {
                        Some(status) => gate_refusal(url, status, detail),
                        None => CliError::Network(detail),
                    });
                }
            },
            PutOutcome::Fail => {
                let detail = format!("the upload gate refused a chunk: {}", problem_detail(&text));
                return Err(gate_refusal(url, status.unwrap_or_default(), detail));
            }
        }
    }
}

/// One PUT. Answers the status (none on a transport failure) and the body or the error text.
async fn send(
    http: &reqwest::Client,
    url: &str,
    grant: &str,
    body: Bytes,
) -> (Option<u16>, String) {
    let response = http
        .put(url)
        .timeout(PUT_TIMEOUT)
        .header(CONTENT_TYPE, HeaderValue::from_static("application/octet-stream"))
        .header(GRANT_HEADER, grant)
        .body(body)
        .send()
        .await;
    match response {
        Err(error) => (None, cdl_core::error::network_message(error)),
        Ok(response) => {
            let status = response.status().as_u16();
            match response.text().await {
                Ok(text) => (Some(status), text),
                // A body that breaks off is a lost transport, so the chunk retries.
                Err(error) => (None, cdl_core::error::network_message(error)),
            }
        }
    }
}

fn receipt_of(url: &str, text: &str) -> Result<String> {
    serde_json::from_str::<GateReceipt>(text)
        .ok()
        .map(|answer| answer.receipt)
        .filter(|receipt| !receipt.is_empty())
        .ok_or_else(|| {
            CliError::Protocol(format!("the upload gate {url} stored a chunk without a receipt"))
        })
}

/// An HTTP refusal of the upload gate, as the API refusals are reported (exit code 7 for a 400 or
/// a 5xx).
fn gate_refusal(url: &str, status: u16, detail: String) -> CliError {
    let path = reqwest::Url::parse(url).map(|url| url.path().to_owned()).unwrap_or_default();
    CliError::Api(Box::new(ApiFailure {
        status,
        method: "PUT".to_owned(),
        path,
        detail,
        reason: None,
        extensions: serde_json::Map::new(),
    }))
}

/// The `detail` of a problem body, or the start of the plain text.
fn problem_detail(text: &str) -> String {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|value| value.get("detail").and_then(|d| d.as_str()).map(str::to_owned))
        .unwrap_or_else(|| text.chars().take(300).collect())
}
