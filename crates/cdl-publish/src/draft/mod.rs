//! Turns scanned builds into the draft of a version: its rows, its files and their contents.
//!
//! - Rows. Each build is one row of the draft: a download, or a shared layer that the server puts
//!   into downloads. A folder is a row of kind `Folder`; a single file is a row of kind `Files`
//!   that names the file. The client makes the ids of the rows and files ([`DraftIds`]).
//! - Contents. Every file that is not empty is hashed once. Files with equal size and equal
//!   integrity hash are one content, so shared bytes upload once. A zero-byte file has no content
//!   and commits without an extent.
//! - Kept bytes. A content whose identity equals a file of the live version is a set of bytes the
//!   server holds already. The dry run counts it; on a real publish the server decides.
//! - Previous downloads. A row continues the row of the live version with the same name; failing
//!   that, of the same platform and architecture; failing that, a lone download continues a lone
//!   live download (a renamed build). The link keeps the identity of the download across versions.
//! - Shared layers. A layer names the download rows it goes into (none for every download), and
//!   links only to a live layer, as a download links only to a live download.
//! - Caps. [`check_depot_caps`] counts the downloads against the depot cap of the template and
//!   the shared layers against its layer cap. It needs no scan, so a publish stops before it reads
//!   a build folder. [`Draft::build`] checks the file count. The server checks every cap again.

mod layers;
mod links;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use cdl_core::{CliError, DepotRole, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub use self::layers::{OverriddenLayerPath, overridden_paths};
use crate::identity::{ChunkDigest, integrity_hash};
use crate::platform::{Architecture, Attachment, DepotSpec, Platform, tagged_name};
use crate::scan::ScannedBuild;
use crate::wire::{DownloadRowRequest, OpenDraftRequest, PackageTemplate, RowKind};

/// One file of one build, by position in the scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileRef {
    pub build: usize,
    pub file: usize,
}

/// The digests of every file that is not empty: the chunk digests of a large file, the one
/// SHA-256 of a small one.
pub type Digests = HashMap<FileRef, Arc<[ChunkDigest]>>;

/// The draft of a version and the local facts the upload needs.
#[derive(Debug, Clone)]
pub struct Draft {
    pub open: OpenDraftRequest,
    pub chunk_size: u64,
    pub rows: Vec<DraftRow>,
    /// Every file, row by row in the order of the scan.
    pub files: Vec<DraftFile>,
    pub contents: Vec<Content>,
    pub total_bytes: u64,
    /// Bytes that more than one file shares and that upload once.
    pub deduplicated_bytes: u64,
    /// Bytes of the contents that a file of the live version holds.
    pub kept_bytes: u64,
}

/// One row of the draft: a download or a shared layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftRow {
    pub name: String,
    pub platform: Option<Platform>,
    pub architecture: Option<Architecture>,
    pub role: DepotRole,
    /// The rows a layer goes into, by row index; `None` for every download and for a download.
    pub attached_to: Option<Vec<usize>>,
    /// The row of the live version that this row continues.
    pub previous_depot_id: Option<Uuid>,
    pub kind: RowKind,
    pub file_name: Option<String>,
    pub file_count: usize,
    pub bytes: u64,
    pub largest_file_bytes: u64,
}

impl DraftRow {
    /// The name with the tags of a download, for a message.
    pub fn label(&self) -> String {
        tagged_name(&self.name, self.platform, self.architecture)
    }
}

/// One file of the draft.
#[derive(Debug, Clone)]
pub struct DraftFile {
    pub row: usize,
    pub path: String,
    pub absolute: PathBuf,
    pub size: u64,
    pub is_executable: bool,
    /// The content of the file; `None` for a zero-byte file.
    pub content: Option<usize>,
}

/// One set of bytes and the files that hold it. The first file is the one the upload reads.
#[derive(Debug, Clone)]
pub struct Content {
    pub size: u64,
    pub digests: Arc<[ChunkDigest]>,
    /// The integrity hash, as lowercase hex.
    pub integrity: String,
    pub files: Vec<usize>,
}

/// The inputs of [`Draft::build`] beside the builds.
#[derive(Debug, Clone, Copy)]
pub struct DraftInputs<'a> {
    pub variant_id: Uuid,
    pub template: &'a PackageTemplate,
    pub chunk_size: u64,
    pub digests: &'a Digests,
    pub notes_document: Option<&'a str>,
}

impl Draft {
    /// Builds the draft. Every file of the builds that is not empty must have its digests.
    pub fn build(builds: &[ScannedBuild], inputs: DraftInputs<'_>) -> Result<Self> {
        let template = inputs.template;
        let file_count: usize = builds.iter().map(|build| build.files.len()).sum();
        if file_count > template.file_row_cap {
            return Err(CliError::Input(format!(
                "{file_count} files exceed the limit of {} per version",
                template.file_row_cap
            )));
        }
        let previous = links::link_previous(builds, template);
        let rows = builds
            .iter()
            .enumerate()
            .map(|(index, build)| row_of(build, previous.get(index).copied().flatten()))
            .collect();
        let grouped = group_contents(builds, inputs)?;
        let kept: HashSet<(u64, &str)> = template
            .depots
            .iter()
            .flat_map(|depot| &depot.files)
            .filter_map(|file| Some((file.size, file.chunk_integrity_sha256.as_deref()?)))
            .collect();
        let kept_bytes = grouped
            .contents
            .iter()
            .filter(|content| kept.contains(&(content.size, content.integrity.as_str())))
            .map(|content| content.size)
            .sum();
        let deduplicated_bytes = grouped
            .contents
            .iter()
            .map(|content| content.size * (content.files.len() as u64 - 1))
            .sum();
        Ok(Self {
            open: OpenDraftRequest {
                variant_id: inputs.variant_id,
                notes_document: inputs.notes_document.map(str::to_owned),
                download_selection: template.download_selection.clone(),
                publish_on_completion: true,
            },
            chunk_size: inputs.chunk_size,
            rows,
            total_bytes: grouped.files.iter().map(|file| file.size).sum(),
            files: grouped.files,
            contents: grouped.contents,
            deduplicated_bytes,
            kept_bytes,
        })
    }

    /// The write of one row. The first write already counts every file, so the server checks
    /// the plan limits before any byte uploads; the seal repeats it with `sealed`.
    pub fn row_request(
        &self,
        index: usize,
        ids: DraftIds,
        sender_id: Uuid,
        sealed: bool,
    ) -> DownloadRowRequest {
        let row = &self.rows[index];
        DownloadRowRequest {
            kind: row.kind,
            position: index,
            display_name: row.name.clone(),
            platform: row.platform,
            architecture: row.architecture,
            role: row.role,
            attached_to: row
                .attached_to
                .as_ref()
                .map(|indexes| indexes.iter().map(|at| ids.row(*at)).collect()),
            previous_depot_id: row.previous_depot_id,
            file_name: row.file_name.clone(),
            sender_id,
            expected_file_count: row.file_count,
            expected_bytes: row.bytes,
            largest_file_bytes: row.largest_file_bytes,
            sealed,
        }
    }

    /// The largest file of a row, for a message about the per-file limit.
    pub fn largest_file_of(&self, row: usize) -> Option<&DraftFile> {
        self.files.iter().filter(|file| file.row == row).max_by_key(|file| file.size)
    }

    /// A stable digest of the draft, so a later run can tell whether it would send the same
    /// draft and may continue its plan instead.
    pub fn fingerprint(&self) -> Result<String> {
        #[derive(Serialize)]
        struct Shape<'a> {
            open: &'a OpenDraftRequest,
            chunk_size: u64,
            rows: &'a [DraftRow],
            files: Vec<(usize, &'a str, u64, bool, Option<&'a str>)>,
        }
        let files = self
            .files
            .iter()
            .map(|file| {
                let integrity = file.content.map(|index| self.contents[index].integrity.as_str());
                (file.row, file.path.as_str(), file.size, file.is_executable, integrity)
            })
            .collect();
        let shape =
            Shape { open: &self.open, chunk_size: self.chunk_size, rows: &self.rows, files };
        Ok(hex::encode(crate::identity::sha256(&serde_json::to_vec(&shape)?)))
    }
}

/// The client ids of the rows and the files of one plan. They derive from the plan id, so a later
/// run that continues the plan names the same rows and files, and no other plan meets them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DraftIds {
    plan_id: Uuid,
}

impl DraftIds {
    pub fn new(plan_id: Uuid) -> Self {
        Self { plan_id }
    }

    pub fn row(self, index: usize) -> Uuid {
        derived_id(self.plan_id, b"row", index)
    }

    pub fn file(self, index: usize) -> Uuid {
        derived_id(self.plan_id, b"file", index)
    }
}

/// A version 8 UUID from the SHA-256 of the plan id, the kind and the index.
fn derived_id(plan_id: Uuid, kind: &[u8], index: usize) -> Uuid {
    let mut hasher = Sha256::new();
    hasher.update(plan_id.as_bytes());
    hasher.update(kind);
    hasher.update((index as u64).to_le_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0_u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    uuid::Builder::from_custom_bytes(bytes).into_uuid()
}

fn row_of(build: &ScannedBuild, previous_depot_id: Option<Uuid>) -> DraftRow {
    let spec = &build.spec;
    let (kind, file_name) = if build.single_file {
        (RowKind::Files, build.files.first().map(|file| file.path.clone()))
    } else {
        (RowKind::Folder, None)
    };
    DraftRow {
        name: spec.name.clone(),
        platform: spec.platform(),
        architecture: spec.architecture(),
        role: spec.role(),
        attached_to: match spec.attachment() {
            Some(Attachment::Downloads(indexes)) => Some(indexes.clone()),
            Some(Attachment::EveryDownload) | None => None,
        },
        previous_depot_id,
        kind,
        file_name,
        file_count: build.files.len(),
        bytes: build.files.iter().map(|file| file.size).sum(),
        largest_file_bytes: build.files.iter().map(|file| file.size).max().unwrap_or(0),
    }
}

struct Grouped {
    files: Vec<DraftFile>,
    contents: Vec<Content>,
}

fn group_contents(builds: &[ScannedBuild], inputs: DraftInputs<'_>) -> Result<Grouped> {
    let mut by_identity: HashMap<(u64, String), usize> = HashMap::new();
    let mut contents: Vec<Content> = Vec::new();
    let mut files = Vec::new();
    for (build_index, build) in builds.iter().enumerate() {
        for (file_index, file) in build.files.iter().enumerate() {
            let content = if file.size == 0 {
                None
            } else {
                let at = FileRef { build: build_index, file: file_index };
                let digests =
                    inputs.digests.get(&at).cloned().ok_or_else(|| {
                        CliError::Protocol(format!("'{}' was not hashed", file.path))
                    })?;
                let integrity = integrity_hash(&digests, file.size, inputs.chunk_size);
                let next = contents.len();
                let index = *by_identity.entry((file.size, integrity.clone())).or_insert(next);
                if index == next {
                    contents.push(Content {
                        size: file.size,
                        digests,
                        integrity,
                        files: Vec::new(),
                    });
                }
                contents[index].files.push(files.len());
                Some(index)
            };
            files.push(DraftFile {
                row: build_index,
                path: file.path.clone(),
                absolute: file.absolute.clone(),
                size: file.size,
                is_executable: file.is_executable,
                content,
            });
        }
    }
    Ok(Grouped { files, contents })
}

/// Refuses more downloads or more shared layers than the template allows.
pub fn check_depot_caps(specs: &[DepotSpec], template: &PackageTemplate) -> Result<()> {
    let downloads = specs.iter().filter(|spec| spec.role() == DepotRole::Download).count();
    let layers = specs.iter().filter(|spec| spec.role() == DepotRole::SharedLayer).count();
    if downloads > template.depot_cap {
        return Err(CliError::Input(format!(
            "{downloads} downloads exceed the limit of {} per version",
            template.depot_cap
        )));
    }
    if layers > template.layer_cap {
        return Err(CliError::Input(format!(
            "{layers} shared layers exceed the limit of {} per version",
            template.layer_cap
        )));
    }
    Ok(())
}
