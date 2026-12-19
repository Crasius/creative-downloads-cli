//! The media files of one command, checked before the first upload.
//!
//! A command first adds every file it will upload: the images and videos of a Markdown file and
//! the files of options such as `--cover-file`. [`MediaPlan::check`] then reports every bad file at
//! once (missing, empty, too large, of the wrong type), so one wrong path stops the command before
//! anything reaches the server. Files with the same content upload once: the plan keys them by
//! content hash.

use std::collections::HashMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use cdl_api::content::media::{self, MediaFormat, MediaKind};
use cdl_api::creator::rich_text::{self, MediaIds};
use cdl_core::{CliError, Result};

/// A planned file, by its place in the plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FileRef(usize);

/// A file to upload and the places that use it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedFile {
    pub file: PathBuf,
    pub content_type: &'static str,
    pub bytes: u64,
    /// Where the file is used, for example `post.md line 4` or `--cover-file`.
    pub used_by: Vec<String>,
    #[serde(skip)]
    pub format: MediaFormat,
    /// The SHA-256 of the content.
    #[serde(skip)]
    pub hash: [u8; 32],
}

/// The planned files that a post holds already, with their asset IDs; they need no upload.
#[derive(Debug, Default)]
pub struct Reused(HashMap<FileRef, Uuid>);

impl Reused {
    pub fn insert(&mut self, file: FileRef, asset: Uuid) {
        self.0.insert(file, asset);
    }

    pub fn get(&self, file: FileRef) -> Option<Uuid> {
        self.0.get(&file).copied()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The asset IDs before the upload: real when the post holds every file already, else
    /// placeholders.
    pub fn planned(&self, plan: &MediaPlan) -> Uploaded {
        let ids: Option<Vec<Uuid>> = plan.entries().map(|(file, _)| self.get(file)).collect();
        ids.map_or(Uploaded::Planned, Uploaded::Done)
    }
}

/// The images and videos of one Markdown source: each address and the file it names.
#[derive(Debug, Default)]
pub struct MarkdownImages {
    entries: Vec<(String, FileRef)>,
}

impl MarkdownImages {
    /// The asset IDs for the conversion.
    pub fn media_ids(&self, uploaded: &Uploaded) -> MediaIds {
        self.entries
            .iter()
            .map(|(destination, file)| (destination.clone(), uploaded.text(*file)))
            .collect()
    }
}

/// The asset IDs of a plan: real after the upload, or placeholders for a dry run and the check
/// before the upload.
#[derive(Debug)]
pub enum Uploaded {
    Done(Vec<Uuid>),
    Planned,
}

impl Uploaded {
    /// The asset ID, or the nil ID while the file is only planned.
    pub fn id(&self, file: FileRef) -> Uuid {
        match self {
            Self::Done(ids) => ids.get(file.0).copied().unwrap_or_default(),
            Self::Planned => Uuid::nil(),
        }
    }

    /// The asset ID as text, or `upload:<n>` (1-based) while the file is only planned.
    pub fn text(&self, file: FileRef) -> String {
        match self {
            Self::Done(_) => self.id(file).to_string(),
            Self::Planned => format!("upload:{}", file.0 + 1),
        }
    }
}

#[derive(Debug, Default)]
pub struct MediaPlan {
    files: Vec<PlannedFile>,
    /// Canonical path and content hash to the planned file.
    by_path: HashMap<PathBuf, FileRef>,
    by_hash: HashMap<[u8; 32], FileRef>,
    problems: Vec<String>,
}

impl MediaPlan {
    pub fn files(&self) -> &[PlannedFile] {
        &self.files
    }

    pub fn file(&self, file: FileRef) -> Option<&PlannedFile> {
        self.files.get(file.0)
    }

    /// Every planned file with its reference.
    pub fn entries(&self) -> impl Iterator<Item = (FileRef, &PlannedFile)> {
        self.files.iter().enumerate().map(|(index, file)| (FileRef(index), file))
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Adds one file. `kind` is what the place of use takes; `None` takes any media. `None` as the
    /// result when the file is bad; [`Self::check`] reports it.
    pub async fn add_file(
        &mut self,
        path: &Path,
        used_by: String,
        kind: Option<MediaKind>,
    ) -> Option<FileRef> {
        let canonical = match tokio::fs::canonicalize(path).await {
            Ok(canonical) => canonical,
            Err(error) => {
                self.problems.push(format!("{used_by}: cannot read {}: {error}", path.display()));
                return None;
            }
        };
        if let Some(&file) = self.by_path.get(&canonical) {
            return self.use_file(file, path, used_by, kind);
        }
        let inspected = match inspect(canonical.clone()).await {
            Ok(inspected) => inspected,
            Err(problem) => {
                self.problems.push(format!("{used_by}: {}: {problem}", path.display()));
                return None;
            }
        };
        if let Some(&file) = self.by_hash.get(&inspected.hash) {
            self.by_path.insert(canonical, file);
            return self.use_file(file, path, used_by, kind);
        }
        if let Some(problem) = wrong_kind(inspected.format, kind) {
            self.problems.push(format!("{used_by}: {}: {problem}", path.display()));
            return None;
        }
        let file = FileRef(self.files.len());
        self.files.push(PlannedFile {
            file: path.to_path_buf(),
            content_type: inspected.format.mime(),
            bytes: inspected.size,
            used_by: vec![used_by],
            format: inspected.format,
            hash: inspected.hash,
        });
        self.by_path.insert(canonical, file);
        self.by_hash.insert(inspected.hash, file);
        Some(file)
    }

    /// Adds the local images and videos of a Markdown source. Relative paths start at `base`, the
    /// folder of the Markdown file; `label` names the source in messages.
    pub async fn add_markdown(
        &mut self,
        markdown: &str,
        base: &Path,
        label: &str,
    ) -> MarkdownImages {
        let references = match rich_text::media_references(markdown) {
            Ok(references) => references,
            Err(error) => {
                self.problems
                    .extend(error.to_string().lines().map(|line| format!("{label}: {line}")));
                return MarkdownImages::default();
            }
        };
        let mut images = MarkdownImages::default();
        for reference in references {
            let path = base.join(&reference.destination);
            let used_by = format!("{label} line {}", reference.line);
            if let Some(file) = self.add_file(&path, used_by, Some(reference.kind)).await {
                images.entries.push((reference.destination, file));
            }
        }
        images
    }

    /// Fails with every problem found so far.
    pub fn check(&self) -> Result<()> {
        if self.problems.is_empty() {
            return Ok(());
        }
        let count = self.problems.len();
        let heading = if count == 1 {
            "a media file cannot be uploaded; nothing was changed:".to_owned()
        } else {
            format!("{count} media files cannot be uploaded; nothing was changed:")
        };
        Err(CliError::Input(format!("{heading}\n  {}", self.problems.join("\n  "))))
    }

    /// One more use of a planned file, if the place of use takes its kind.
    fn use_file(
        &mut self,
        file: FileRef,
        path: &Path,
        used_by: String,
        kind: Option<MediaKind>,
    ) -> Option<FileRef> {
        let planned = self.files.get_mut(file.0)?;
        if let Some(problem) = wrong_kind(planned.format, kind) {
            self.problems.push(format!("{used_by}: {}: {problem}", path.display()));
            return None;
        }
        planned.used_by.push(used_by);
        Some(file)
    }
}

/// Why a file of `format` does not fit a place that takes `kind`.
fn wrong_kind(format: MediaFormat, kind: Option<MediaKind>) -> Option<String> {
    match (format.kind(), kind?) {
        (MediaKind::Video, MediaKind::Image) => Some(format!(
            "the file is an {format} video, and only an image fits here; a video goes in a post \
             body or an about page as <!-- video <path> \"Caption\" -->"
        )),
        (MediaKind::Image, MediaKind::Video) => Some(format!(
            "the file is a {format} image, not an MP4 or WebM video; write an image as \
             ![alt](<path>)"
        )),
        _ => None,
    }
}

struct Inspected {
    format: MediaFormat,
    size: u64,
    hash: [u8; 32],
}

/// Checks a file like the backend does and hashes it, on the blocking pool. The type and size
/// check reads only the first bytes, and the hash reads in chunks, so a large file never sits in
/// memory as a whole.
async fn inspect(path: PathBuf) -> std::result::Result<Inspected, String> {
    let task = tokio::task::spawn_blocking(move || {
        let mut file = std::fs::File::open(&path).map_err(|error| error.to_string())?;
        let size = file.metadata().map_err(|error| error.to_string())?.len();
        let mut head = Vec::with_capacity(media::SIGNATURE_LENGTH);
        let limit = u64::try_from(media::SIGNATURE_LENGTH).unwrap_or(u64::MAX);
        (&mut file).take(limit).read_to_end(&mut head).map_err(|error| error.to_string())?;
        let format = media::check(size, &head).map_err(|refusal| refusal.to_string())?;
        let mut hasher = Sha256::new();
        hasher.update(&head);
        let mut chunk = vec![0; 64 * 1024];
        loop {
            let read = file.read(&mut chunk).map_err(|error| error.to_string())?;
            let Some(bytes) = chunk.get(..read).filter(|bytes| !bytes.is_empty()) else {
                break;
            };
            hasher.update(bytes);
        }
        Ok(Inspected { format, size, hash: hasher.finalize().into() })
    });
    task.await.map_err(|error| error.to_string())?
}
