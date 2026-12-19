//! A continuation of a file that the server failed after an earlier step commit.
//!
//! The server can fail a file between two of its commits: an attest finds other bytes, or the
//! object of a chunk is gone. It takes a failed file again only from ordinal 0, so it refuses the
//! next part as an invalid extent (400 `invalid-extent`), and with it the whole request.
//!
//! Then the file states of the rows of the request tell which continuations meet a failed file.
//! Only those files drop out, with the reason of the server, and the rest of the request goes
//! again. The repair of `follow` sends a dropped file again from its start. Any other invalid
//! extent stays a refusal of the request. The Studio does the same.

use std::collections::{HashMap, HashSet};

use cdl_core::{CliError, Result};
use uuid::Uuid;

use super::Transfer;
use crate::wire::CommittedFile;

/// The status of a request that the server refuses for its content.
const BAD_REQUEST: u16 = 400;

/// The problem reason of an extent that the server refuses.
const INVALID_EXTENT: &str = "invalid-extent";

/// The state of a file that commits again only from ordinal 0.
const FAILED: &str = "failed";

/// The ids of the files of a refused request that continue a file which the server holds as
/// failed. Empty for any other refusal.
pub(super) async fn failed_files(
    transfer: &Transfer<'_>,
    files: &[CommittedFile],
    error: &CliError,
) -> Result<HashSet<Uuid>> {
    let refuses_an_extent = matches!(
        error,
        CliError::Api(failure)
            if failure.status == BAD_REQUEST && failure.reason.as_deref() == Some(INVALID_EXTENT)
    );
    let continuations: Vec<&CommittedFile> =
        files.iter().filter(|file| file.first_ordinal > 0).collect();
    if !refuses_an_extent || continuations.is_empty() {
        return Ok(HashSet::new());
    }
    let rows: HashSet<Uuid> = continuations.iter().map(|file| file.download_id).collect();
    let mut states = HashMap::new();
    for row in rows {
        states.extend(transfer.api.file_states(transfer.plan_id, row).await?);
    }
    let mut failed = HashSet::new();
    for file in continuations {
        let Some(state) =
            states.get(&file.file_id).filter(|state| state.state.eq_ignore_ascii_case(FAILED))
        else {
            continue;
        };
        let reason = state.failure_reason.as_deref().unwrap_or("no reason given");
        transfer.progress.status(&format!(
            "The server failed '{}' ({reason}); it goes again from its start",
            file.path
        ));
        failed.insert(file.file_id);
    }
    Ok(failed)
}
