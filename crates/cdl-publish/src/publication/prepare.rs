//! The local half of a publish: scan the builds and hash every file that is not empty.

use std::sync::Arc;

use cdl_core::{CliError, Result};
use futures::{StreamExt, TryStreamExt, stream};

use crate::draft::{Digests, FileRef};
use crate::identity::hash_file;
use crate::platform::DepotSpec;
use crate::progress::{Progress, Stage};
use crate::scan::{ScannedBuild, scan_build};

/// Scans every build on the blocking pool.
pub async fn scan(specs: Vec<DepotSpec>) -> Result<Vec<ScannedBuild>> {
    let mut builds = Vec::with_capacity(specs.len());
    for spec in specs {
        let build =
            tokio::task::spawn_blocking(move || scan_build(spec)).await.map_err(join_error)??;
        builds.push(build);
    }
    Ok(builds)
}

/// Hashes every file that is not empty, `threads` files at a time on the blocking pool. The
/// identity of each file and the digest of each chunk come from this pass. Each hashing thread
/// holds one small read buffer, so memory does not grow with the file sizes.
pub async fn hash(
    builds: &[ScannedBuild],
    chunk_size: u64,
    threads: usize,
    progress: &Arc<dyn Progress>,
) -> Result<Digests> {
    let needed: Vec<FileRef> = builds
        .iter()
        .enumerate()
        .flat_map(|(build, scanned)| {
            scanned
                .files
                .iter()
                .enumerate()
                .filter(|(_, file)| file.size > 0)
                .map(move |(file, _)| FileRef { build, file })
        })
        .collect();
    let total: u64 = needed.iter().map(|at| builds[at.build].files[at.file].size).sum();
    if needed.is_empty() {
        return Ok(Digests::new());
    }
    progress.start(Stage::Hashing, total);
    let digests = stream::iter(needed)
        .map(|at: FileRef| {
            let file = builds[at.build].files[at.file].clone();
            let progress = Arc::clone(progress);
            async move {
                let digests = tokio::task::spawn_blocking(move || {
                    hash_file(&file.absolute, file.size, chunk_size, |bytes| {
                        progress.advance(bytes);
                    })
                    .map_err(|error| CliError::Input(error.to_string()))
                })
                .await
                .map_err(join_error)??;
                Ok::<_, CliError>((at, Arc::<[_]>::from(digests)))
            }
        })
        .buffer_unordered(threads.max(1))
        .try_collect::<Digests>()
        .await;
    progress.finish();
    digests
}

fn join_error(error: tokio::task::JoinError) -> CliError {
    CliError::Io(std::io::Error::other(error))
}
