//! The wire shapes of the Content API calls the publish flow makes.
//!
//! Requests serialize camelCase and carry only members the server reads. Responses read
//! tolerantly: unknown members are ignored and optional members default. The shapes follow the
//! JSON of the package plan, chunk negotiation and creation routes of the Content service
//! (`/content/v1/...`).

use cdl_core::DepotRole;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::platform::{Architecture, Platform};

/// `GET creations/{id}/packages/template?variantId=`: the live version and the caps.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageTemplate {
    pub depots: Vec<TemplateDepot>,
    pub chunk_size: u64,
    /// The most downloads of one version. Shared layers do not count.
    pub depot_cap: usize,
    /// The most shared layers of one version.
    pub layer_cap: usize,
    pub file_row_cap: usize,
    /// How a visitor takes the downloads of the live version (`one` or `several`). A new version
    /// keeps it.
    #[serde(default = "one")]
    pub download_selection: String,
}

fn one() -> String {
    "one".to_owned()
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateDepot {
    pub id: Uuid,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub platform: Option<Platform>,
    #[serde(default)]
    pub architecture: Option<Architecture>,
    #[serde(default)]
    pub files: Vec<TemplateFile>,
    #[serde(default)]
    pub role: DepotRole,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateFile {
    pub path: String,
    pub size: u64,
    #[serde(default)]
    pub chunk_integrity_sha256: Option<String>,
}

/// `POST creations/{id}/package-plans`: an empty draft of one variant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenDraftRequest {
    pub variant_id: Uuid,
    pub notes_document: Option<String>,
    pub download_selection: String,
    /// True: the hand-off makes the version live in the variant. False would leave it waiting
    /// for Publish in the Studio.
    pub publish_on_completion: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenDraftResponse {
    pub plan_id: Uuid,
    pub chunk_size: u64,
}

/// The kind of a planned row: a picked folder, or a set of loose files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum RowKind {
    Folder,
    Files,
}

/// `PUT creations/{id}/package-plans/{planId}/downloads/{downloadId}`: creates or replaces a row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadRowRequest {
    pub kind: RowKind,
    pub position: usize,
    pub display_name: String,
    pub platform: Option<Platform>,
    pub architecture: Option<Architecture>,
    pub role: DepotRole,
    /// The download rows a layer goes into; `None` for a layer that goes into every download, and
    /// always `None` for a download.
    pub attached_to: Option<Vec<Uuid>>,
    pub previous_depot_id: Option<Uuid>,
    /// The name of the one loose file of a row of kind `Files`.
    pub file_name: Option<String>,
    pub sender_id: Uuid,
    pub expected_file_count: usize,
    pub expected_bytes: u64,
    pub largest_file_bytes: u64,
    pub sealed: bool,
}

/// `POST .../package-plans/{planId}/chunks`: chunk digests and file identities to ask about.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NegotiationRequest {
    pub chunks: Vec<ChunkDigest>,
    pub files: Vec<FileIdentity>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChunkDigest {
    pub sha256: String,
    pub length: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileIdentity {
    pub size: u64,
    pub chunk_integrity_sha256: String,
}

/// The answer of a negotiation, in the order of the request.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NegotiationResponse {
    pub chunks: Vec<ChunkGrant>,
    pub files: Vec<FileMatch>,
    /// The fixed PUT address of each origin of the upload gate. Every address takes every grant.
    pub upload_urls: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChunkGrant {
    pub sha256: String,
    pub answer: String,
    #[serde(default)]
    pub put_grant: Option<String>,
    #[serde(default)]
    pub retry_after_seconds: Option<u64>,
}

/// The answer tokens of chunk negotiation.
pub mod answer {
    /// The server holds the chunk; the sender skips the PUT.
    pub const KNOWN: &str = "known";
    /// The sender writes the chunk with the grant.
    pub const PUT: &str = "put";
    /// A delete of the stored object is pending; ask again later.
    pub const RETRY: &str = "retry";
    /// The digest names stored bytes that a version may not use.
    pub const REFUSED: &str = "refused";
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileMatch {
    #[serde(default)]
    pub extents: Option<Vec<ChunkExtent>>,
}

/// One range of a chunk that a file holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChunkExtent {
    pub chunk_sha256: String,
    pub chunk_offset: u64,
    pub length: u64,
    /// The SHA-256 of the range, for a range that does not cover its whole chunk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slice_sha256: Option<String>,
}

/// `POST .../package-plans/{planId}/files`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileCommitRequest<'a> {
    pub files: &'a [CommittedFile],
    pub receipts: &'a [PutReceipt],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommittedFile {
    pub file_id: Uuid,
    pub download_id: Uuid,
    pub path: String,
    pub size: u64,
    pub is_executable: bool,
    pub extents: Vec<ChunkExtent>,
    pub first_ordinal: usize,
}

/// The proof of the upload gate that this plan wrote a chunk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PutReceipt {
    pub chunk_sha256: String,
    pub receipt: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FileCommitResponse {
    pub files: Vec<FileCommitOutcome>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileCommitOutcome {
    pub file_id: Uuid,
    /// `committed`, `ready` or `failed`.
    pub state: String,
    #[serde(default)]
    pub failure_reason: Option<String>,
}

/// The answer of the upload gate to a stored chunk.
#[derive(Debug, Clone, Deserialize)]
pub struct GateReceipt {
    pub receipt: String,
}

/// `GET .../package-plans/{planId}/progress`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanProgress {
    pub handoff_state: String,
    #[serde(default)]
    pub rows: Vec<RowProgress>,
    #[serde(default)]
    pub failed_files: Vec<FailedFile>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RowProgress {
    pub download_id: Uuid,
    #[serde(default)]
    pub sealed: bool,
    #[serde(default)]
    pub expected_file_count: usize,
    #[serde(default)]
    pub ready_files: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FailedFile {
    pub file_id: Uuid,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub failure_reason: String,
}

/// `GET .../package-plans/{planId}/downloads/{downloadId}/files?after=&limit=`: one page of the
/// files of a row, by id.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileStatesPage {
    #[serde(default)]
    pub files: Vec<FileState>,
    /// The `after` value of the next page; `None` on the last page.
    #[serde(default)]
    pub next: Option<Uuid>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileState {
    pub file_id: Uuid,
    pub size: u64,
    /// `committed`, `ready` or `failed`.
    pub state: String,
    /// The extents that the server holds for the file.
    #[serde(default)]
    pub extent_count: usize,
    /// Why the file failed; `None` unless the state is `failed`.
    #[serde(default)]
    pub failure_reason: Option<String>,
}

/// The handoff states of a plan.
pub mod handoff {
    pub const COLLECTING: &str = "Collecting";
    pub const HANDING_OFF: &str = "HandingOff";
    pub const HANDED_OFF: &str = "HandedOff";
    pub const FAILED: &str = "Failed";
}

/// One entry of `GET creations/{id}/drafts`: the version of a variant that is not live yet.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionDraft {
    pub variant_id: Uuid,
    pub version: u32,
    pub plan_id: Uuid,
    /// `uploading`, `paused`, `uploaded`, `publishing` or `failed`.
    pub state: String,
    #[serde(default)]
    pub publish_on_completion: bool,
    /// The draft holds the same files as the live version, so Publish changes nothing.
    #[serde(default)]
    pub nothing_changed: bool,
    /// The page draft of the creation fails the publish rules, so the server refuses a Publish.
    /// A plan that opened with Publish and met this rule at the hand-off waits for Publish.
    #[serde(default)]
    pub page_not_ready: bool,
}

impl VersionDraft {
    /// An uploaded version that waits for Publish in the Studio.
    pub fn waits_for_publish(&self) -> bool {
        self.state.eq_ignore_ascii_case("uploaded") && !self.publish_on_completion
    }
}

/// `GET creations/{id}/progress`, reduced to the plan and the live version of each variant.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CreationProgress {
    pub variants: Vec<VariantProgress>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VariantProgress {
    pub variant_id: Uuid,
    #[serde(default)]
    pub plan_id: Option<Uuid>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub package: Option<LivePackage>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LivePackage {
    pub id: Uuid,
    pub version: u32,
}

/// One entry of `GET creations/{id}/variants`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VariantSummary {
    pub id: Uuid,
    #[serde(default)]
    pub is_default: bool,
}
