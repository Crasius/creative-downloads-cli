//! How the publish flow reports what it does. The command line draws a progress bar from it; a
//! pipeline without a terminal gets the status lines only.

/// A stage of the publish flow that moves a known number of bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Reading every file once for its identity and its chunk digests.
    Hashing,
    /// Sending the contents that the server lacks; contents that it holds count at once.
    Uploading,
}

/// Receives the progress of a publish. Called from several tasks at once.
pub trait Progress: Send + Sync {
    /// A stage starts; `total_bytes` is what it will move.
    fn start(&self, stage: Stage, total_bytes: u64);
    /// `bytes` more of the current stage are done.
    fn advance(&self, bytes: u64);
    /// The current stage is over.
    fn finish(&self);
    /// A line for the person or the pipeline log, for example "waiting for the server to build
    /// the version".
    fn status(&self, message: &str);
}

/// Reports nothing, for tests and `--quiet`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Silent;

impl Progress for Silent {
    fn start(&self, _stage: Stage, _total_bytes: u64) {}
    fn advance(&self, _bytes: u64) {}
    fn finish(&self) {}
    fn status(&self, _message: &str) {}
}
