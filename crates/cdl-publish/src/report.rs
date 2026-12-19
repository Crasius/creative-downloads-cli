//! The results the publish flow hands back: the draft a dry run would send, or the published
//! version. Both serialize camelCase for `--output json`.
//!
//! Downloads and shared layers are listed apart: a layer is never a download. A download that a
//! layer goes into, or that overrides a layer path, appears as a [`DownloadRef`] with its tags,
//! because several downloads may share a name. The overridden paths come from the fold of the
//! server (see `draft::overridden_paths`), because the server reports no such list.

use serde::{Serialize, Serializer};
use uuid::Uuid;

use cdl_core::DepotRole;

use crate::draft::{Draft, OverriddenLayerPath};
use crate::platform::{Architecture, Platform};

/// What `--dry-run` found: the draft, without any write.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DryRunReport {
    pub variant_id: Uuid,
    pub chunk_size: u64,
    pub downloads: Vec<DownloadSummary>,
    pub layers: Vec<LayerSummary>,
    pub overridden_paths: Vec<OverriddenPath>,
    pub files: usize,
    pub contents: usize,
    pub total_bytes: u64,
    /// Bytes that several files share and that upload once.
    pub deduplicated_bytes: u64,
    /// Bytes that a file of the live version holds already (the server decides on the publish).
    pub carry_over_bytes: u64,
    pub upload_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadSummary {
    pub name: String,
    pub platform: Option<Platform>,
    pub architecture: Option<Architecture>,
    pub files: usize,
    pub bytes: u64,
    /// The download of the live version this one continues.
    pub previous_download_id: Option<Uuid>,
}

/// A shared layer: files that the server merges into the downloads it goes into.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerSummary {
    pub name: String,
    pub files: usize,
    pub bytes: u64,
    pub attached_to: AttachedTo,
    /// The layer of the live version this one continues.
    pub previous_layer_id: Option<Uuid>,
}

/// The downloads a layer goes into. JSON writes `"every"` for a layer without targets, otherwise
/// a list of download objects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachedTo {
    EveryDownload,
    Downloads(Vec<DownloadRef>),
}

/// One download, named with its tags. The tags serialize as in [`DownloadSummary`], and as
/// `null` when the download has none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadRef {
    pub name: String,
    pub platform: Option<Platform>,
    pub architecture: Option<Architecture>,
}

/// A layer file that a download it goes into also holds; the file of the download wins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverriddenPath {
    pub layer: String,
    pub download: DownloadRef,
    pub layer_path: String,
    pub download_path: String,
}

impl DryRunReport {
    /// `overridden` is the list of [`crate::draft::overridden_paths`].
    pub fn new(draft: &Draft, overridden: &[OverriddenLayerPath]) -> Self {
        let downloads = draft
            .rows
            .iter()
            .filter(|row| row.role == DepotRole::Download)
            .map(|row| DownloadSummary {
                name: row.name.clone(),
                platform: row.platform,
                architecture: row.architecture,
                files: row.file_count,
                bytes: row.bytes,
                previous_download_id: row.previous_depot_id,
            })
            .collect();
        let stored: u64 = draft.contents.iter().map(|content| content.size).sum();
        Self {
            variant_id: draft.open.variant_id,
            chunk_size: draft.chunk_size,
            downloads,
            layers: layer_summaries(draft),
            overridden_paths: named_overrides(draft, overridden),
            files: draft.files.len(),
            contents: draft.contents.len(),
            total_bytes: draft.total_bytes,
            deduplicated_bytes: draft.deduplicated_bytes,
            carry_over_bytes: draft.kept_bytes,
            upload_bytes: stored - draft.kept_bytes,
        }
    }
}

/// The row at `index`. Every index comes from the draft itself: the targets of a layer and the
/// local fold of the overrides.
fn row_ref(draft: &Draft, index: usize) -> DownloadRef {
    let row = &draft.rows[index];
    DownloadRef { name: row.name.clone(), platform: row.platform, architecture: row.architecture }
}

/// The shared layers of a draft, in draft order.
pub(crate) fn layer_summaries(draft: &Draft) -> Vec<LayerSummary> {
    draft
        .rows
        .iter()
        .filter(|row| row.role == DepotRole::SharedLayer)
        .map(|row| LayerSummary {
            name: row.name.clone(),
            files: row.file_count,
            bytes: row.bytes,
            attached_to: match &row.attached_to {
                None => AttachedTo::EveryDownload,
                Some(indexes) => {
                    AttachedTo::Downloads(indexes.iter().map(|at| row_ref(draft, *at)).collect())
                }
            },
            previous_layer_id: row.previous_depot_id,
        })
        .collect()
}

pub(crate) fn named_overrides(
    draft: &Draft,
    overridden: &[OverriddenLayerPath],
) -> Vec<OverriddenPath> {
    overridden
        .iter()
        .map(|path| OverriddenPath {
            layer: row_ref(draft, path.layer_index).name,
            download: row_ref(draft, path.download_index),
            layer_path: path.layer_path.clone(),
            download_path: path.download_path.clone(),
        })
        .collect()
}

impl Serialize for AttachedTo {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::EveryDownload => serializer.serialize_str("every"),
            Self::Downloads(downloads) => serializer.collect_seq(downloads),
        }
    }
}

/// How far a publish went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PublishState {
    /// The version exists and the variant serves it.
    HandedOff,
    /// Every file is at the server; the server builds the version on its own (`--no-wait`), or
    /// the version waits for Publish in the Studio.
    Uploaded,
    /// The builds hold the same files as the live version. The server made no new version, and
    /// the plan is canceled; `packageId` and `version` name the live version.
    Unchanged,
}

/// The result of a publish.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishOutcome {
    pub state: PublishState,
    pub plan_id: Uuid,
    /// The creation that received the version; `cdl post apply` reads it from the result file.
    pub creation_id: Uuid,
    pub variant_id: Uuid,
    pub package_id: Option<Uuid>,
    pub version: Option<u32>,
    /// The number of downloads; the shared layers are in `layers`.
    pub downloads: usize,
    pub layers: Vec<LayerSummary>,
    /// The layer files that a download overrides.
    pub overridden_paths: Vec<OverriddenPath>,
    pub files: usize,
    pub total_bytes: u64,
    /// The bytes this run sent to the upload gate.
    pub uploaded_bytes: u64,
    /// The bytes that the server held already, from any version of the owner.
    pub carried_over_bytes: u64,
    pub deduplicated_bytes: u64,
    /// True when this run continued a plan an earlier, interrupted run opened.
    pub resumed: bool,
    pub duration_seconds: f64,
}

/// What a `cdl publish` run produced.
#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum PublishReport {
    DryRun(DryRunReport),
    Published(PublishOutcome),
}
