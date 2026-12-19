//! The scan: the files of each build, with their declared paths, sizes and execute bits.
//!
//! A build is a folder (every file below it, paths relative to it) or one file (its name is the
//! path). The scan reads metadata only, never content, so it is fast on any build size.
//!
//! Symbolic links: a link to a file inside the build folder is published as that file. A link to
//! a folder, a link that leaves the build folder and a broken link fail the scan with the link's
//! path. Silently skipping them would publish a build that misses files; following a folder link
//! could publish a file twice or loop.

pub mod executable;
pub mod path_rules;

use std::path::{Component, Path, PathBuf};

use cdl_core::{CliError, Result};
use walkdir::WalkDir;

use crate::platform::DepotSpec;

/// One file of a build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    /// The declared path: relative to the build folder, `/` between folders.
    pub path: String,
    /// Where the bytes are read from (the link target for a linked file).
    pub absolute: PathBuf,
    pub size: u64,
    pub is_executable: bool,
}

/// A build and its files, sorted by path.
#[derive(Debug, Clone)]
pub struct ScannedBuild {
    pub spec: DepotSpec,
    pub files: Vec<SourceFile>,
    /// The build is one file, not a folder. The draft then names the file on its row.
    pub single_file: bool,
}

/// Scans one build. Blocking: run it on the blocking pool.
pub fn scan_build(spec: DepotSpec) -> Result<ScannedBuild> {
    let metadata = std::fs::metadata(&spec.source).map_err(|error| {
        CliError::Input(format!("cannot read the build '{}': {error}", spec.source.display()))
    })?;
    let is_file = metadata.is_file();
    let mut files = if is_file {
        vec![single_file(&spec.source, &metadata)?]
    } else {
        scan_folder(&spec.source)?
    };
    if files.is_empty() {
        return Err(CliError::Input(format!(
            "the build '{}' holds no file",
            spec.source.display()
        )));
    }
    files.sort_by(|left, right| left.path.cmp(&right.path));
    if let Some((first, second)) =
        path_rules::first_collision(files.iter().map(|f| f.path.as_str()))
    {
        return Err(CliError::Input(format!(
            "'{first}' and '{second}' in the {} '{}' land on the same file on a disk that \
             ignores case; rename one of them",
            spec.noun(),
            spec.label()
        )));
    }
    Ok(ScannedBuild { spec, files, single_file: is_file })
}

fn single_file(path: &Path, metadata: &std::fs::Metadata) -> Result<SourceFile> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| CliError::Input(format!("'{}' has no UTF-8 file name", path.display())))?
        .to_owned();
    checked_file(path.to_path_buf(), name, metadata)
}

fn scan_folder(root: &Path) -> Result<Vec<SourceFile>> {
    let canonical_root = std::fs::canonicalize(root)?;
    let mut files = Vec::new();
    for entry in WalkDir::new(root).follow_links(false).min_depth(1) {
        let entry =
            entry.map_err(|error| CliError::Input(format!("cannot scan the build: {error}")))?;
        let file_type = entry.file_type();
        if file_type.is_dir() {
            continue;
        }
        let relative = relative_path(root, entry.path())?;
        let (absolute, metadata) = if file_type.is_symlink() {
            resolve_link(&canonical_root, entry.path(), &relative)?
        } else {
            (entry.path().to_path_buf(), entry.metadata().map_err(std::io::Error::from)?)
        };
        if !metadata.is_file() {
            return Err(CliError::Input(format!(
                "'{relative}' is not a regular file (a device, a socket or a pipe)"
            )));
        }
        files.push(checked_file(absolute, relative, &metadata)?);
    }
    Ok(files)
}

fn resolve_link(
    canonical_root: &Path,
    link: &Path,
    relative: &str,
) -> Result<(PathBuf, std::fs::Metadata)> {
    let target = std::fs::canonicalize(link).map_err(|error| {
        CliError::Input(format!("the link '{relative}' points nowhere: {error}"))
    })?;
    if !target.starts_with(canonical_root) {
        return Err(CliError::Input(format!(
            "the link '{relative}' points outside the build folder; copy the file into the build instead"
        )));
    }
    let metadata = std::fs::metadata(&target)?;
    if metadata.is_dir() {
        return Err(CliError::Input(format!(
            "the link '{relative}' points to a folder; only links to files are published"
        )));
    }
    Ok((target, metadata))
}

fn relative_path(root: &Path, path: &Path) -> Result<String> {
    let relative = path.strip_prefix(root).map_err(|_| {
        CliError::Input(format!("'{}' is not inside '{}'", path.display(), root.display()))
    })?;
    let mut segments = Vec::new();
    for component in relative.components() {
        let Component::Normal(segment) = component else {
            return Err(CliError::Input(format!("'{}' is not a plain path", relative.display())));
        };
        let segment = segment.to_str().ok_or_else(|| {
            CliError::Input(format!("'{}' is not a UTF-8 path", relative.display()))
        })?;
        segments.push(segment);
    }
    Ok(segments.join("/"))
}

fn checked_file(
    absolute: PathBuf,
    path: String,
    metadata: &std::fs::Metadata,
) -> Result<SourceFile> {
    path_rules::validate(&path).map_err(CliError::Input)?;
    let is_executable = executable::is_executable(&absolute, &path, metadata);
    Ok(SourceFile { path, absolute, size: metadata.len(), is_executable })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(source: &Path) -> DepotSpec {
        DepotSpec::untagged(source.to_path_buf(), Some("Build".to_owned())).unwrap()
    }

    #[test]
    fn lists_every_file_with_slash_paths_sorted() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(folder.path().join("data/levels")).unwrap();
        std::fs::create_dir_all(folder.path().join("empty")).unwrap();
        std::fs::write(folder.path().join("game.bin"), b"abc").unwrap();
        std::fs::write(folder.path().join("data/levels/01.pak"), b"").unwrap();
        let build = scan_build(spec(folder.path())).unwrap();
        let paths: Vec<_> = build.files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, ["data/levels/01.pak", "game.bin"]);
        assert_eq!(build.files[1].size, 3);
    }

    #[test]
    fn publishes_a_single_file_under_its_name() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("album.flac");
        std::fs::write(&file, b"fLaC").unwrap();
        let build = scan_build(spec(&file)).unwrap();
        assert_eq!(build.files.len(), 1);
        assert_eq!(build.files[0].path, "album.flac");
        assert!(build.single_file);
    }

    #[test]
    fn refuses_an_empty_build() {
        let folder = tempfile::tempdir().unwrap();
        assert!(scan_build(spec(folder.path())).is_err());
    }

    /// NTFS and ext4 keep both spellings of one NFC path; APFS would merge them.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn names_the_shared_layer_that_holds_two_spellings_of_one_path() {
        use crate::platform::{Attachment, DepotKind};
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("Caf\u{e9}.txt"), b"a").unwrap();
        std::fs::write(folder.path().join("cafe\u{301}.txt"), b"b").unwrap();
        let layer = DepotSpec {
            name: "Shared".to_owned(),
            source: folder.path().to_path_buf(),
            kind: DepotKind::Layer(Attachment::EveryDownload),
        };
        let error = scan_build(layer).unwrap_err().to_string();
        assert!(error.contains("in the shared layer 'Shared'"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn refuses_a_link_that_leaves_the_build() {
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret"), b"x").unwrap();
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("a"), b"a").unwrap();
        std::os::unix::fs::symlink(outside.path().join("secret"), folder.path().join("link"))
            .unwrap();
        assert!(scan_build(spec(folder.path())).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn reads_the_execute_bit() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("run");
        std::fs::write(&path, b"#!/bin/sh").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(folder.path().join("readme"), b"text").unwrap();
        let build = scan_build(spec(folder.path())).unwrap();
        assert!(build.files.iter().find(|file| file.path == "run").unwrap().is_executable);
        assert!(!build.files.iter().find(|file| file.path == "readme").unwrap().is_executable);
    }
}
