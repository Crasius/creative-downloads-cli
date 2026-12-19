//! Publishes builds as the next version of a Creative Downloads variant.
//!
//! The flow is the Downloads board of the Studio without the browser: each build folder is one
//! download or one shared layer that the server merges into downloads. The tool opens a draft,
//! writes one row for each build, and commits every file with the chunk ranges (extents) that hold
//! its bytes. Files with equal bytes upload once, a file that the server holds already (from any
//! version of the owner) commits without a byte, and the other chunks go straight to the upload
//! gate with a grant each. When every row is sealed and every file is ready, the server builds the
//! version and makes it live.
//!
//! The design goals are those of a CI step: fast (a file is read once to hash and once to send,
//! and not at all to send when the server holds it), low on memory (bounded by chunks in flight x
//! chunk size, never by file size), resilient (every call retries transient failures; a file that
//! the server fails is sent again) and resumable (an interrupted run leaves a record that the
//! next run of the same command continues).
//!
//! [`publish`] runs the whole flow. The modules below hold the pieces, most of them pure:
//! `identity` (the cut rule, chunk digests and the integrity hash), `scan` (files, paths, execute
//! bits), `draft` (rows, contents, previous downloads), `transfer` (negotiation, chunk upload and
//! file commit), `plan_limit` (the messages of a plan limit) and `resume` (the record of an
//! interrupted publish).

pub mod draft;
pub mod identity;
pub mod plan_api;
pub mod plan_limit;
pub mod platform;
pub mod progress;
pub mod publication;
pub mod report;
pub mod resume;
pub mod scan;
pub mod transfer;
pub mod wire;

pub use cdl_core::DepotRole;
pub use platform::{
    Architecture, Attachment, DepotKind, DepotSpec, LayerSpec, Platform, tagged_name,
};
pub use progress::{Progress, Silent, Stage};
pub use publication::{PublishOptions, RunningPlan, Wait, publish};
pub use report::{
    AttachedTo, DownloadRef, DownloadSummary, DryRunReport, LayerSummary, OverriddenPath,
    PublishOutcome, PublishReport, PublishState,
};
