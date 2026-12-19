//! Download compatibility tags and the `--depot` and `--shared` arguments.
//!
//! A download (depot) may name the operating system it serves and, for Windows and Linux, the
//! CPU architecture. Both are optional: an untagged download serves everyone. The server writes
//! the tokens camelCase (`"windows"`) and reads any case, so the reader here is case-insensitive
//! and the writer sends the member name (`"Windows"`).
//!
//! A shared layer is a depot that is never a download: the server merges its files into the
//! downloads it is attached to, and a file of the download wins. A layer has no platform. Its
//! `--shared` targets resolve to download indexes here, before any file is read, so a typo fails
//! at once.

use std::collections::BTreeSet;
use std::fmt;
use std::path::PathBuf;

use cdl_core::DepotRole;
use serde::{Deserialize, Deserializer, Serialize};

/// The operating system a download serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum Platform {
    Windows,
    Linux,
    Mac,
    Android,
    /// A member this tool does not know yet; only ever read, never sent.
    #[serde(skip)]
    Unknown,
}

/// The CPU architecture a Windows or Linux download serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum Architecture {
    X64,
    X86,
    Arm64,
    Arm32,
    /// A member this tool does not know yet; only ever read, never sent.
    #[serde(skip)]
    Unknown,
}

impl Platform {
    /// Reads a user or server token in any case. `macos` and `osx` name the Mac.
    pub fn parse(token: &str) -> Option<Self> {
        match token.to_ascii_lowercase().as_str() {
            "windows" | "win" => Some(Self::Windows),
            "linux" => Some(Self::Linux),
            "mac" | "macos" | "osx" => Some(Self::Mac),
            "android" => Some(Self::Android),
            _ => None,
        }
    }

    /// Only the picker of Windows and Linux can read the visitor's CPU; the server refuses an
    /// architecture on the other platforms.
    pub fn takes_architecture(self) -> bool {
        matches!(self, Self::Windows | Self::Linux)
    }
}

impl Architecture {
    pub fn parse(token: &str) -> Option<Self> {
        match token.to_ascii_lowercase().as_str() {
            "x64" | "amd64" | "x86_64" => Some(Self::X64),
            "x86" | "i686" | "i386" => Some(Self::X86),
            "arm64" | "aarch64" => Some(Self::Arm64),
            "arm32" | "arm" | "armv7" => Some(Self::Arm32),
            _ => None,
        }
    }
}

impl fmt::Display for Platform {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::Windows => "Windows",
            Self::Linux => "Linux",
            Self::Mac => "macOS",
            Self::Android => "Android",
            Self::Unknown => "unknown",
        };
        formatter.write_str(label)
    }
}

impl fmt::Display for Architecture {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::X64 => "x64",
            Self::X86 => "x86",
            Self::Arm64 => "ARM64",
            Self::Arm32 => "ARM32",
            Self::Unknown => "unknown",
        };
        formatter.write_str(label)
    }
}

impl<'de> Deserialize<'de> for Platform {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let token = String::deserialize(deserializer)?;
        Ok(Self::parse(&token).unwrap_or(Self::Unknown))
    }
}

impl<'de> Deserialize<'de> for Architecture {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let token = String::deserialize(deserializer)?;
        Ok(Self::parse(&token).unwrap_or(Self::Unknown))
    }
}

/// A download name with its tags, `Game [Windows x64]`, so downloads that share a name differ.
pub fn tagged_name(
    name: &str,
    platform: Option<Platform>,
    architecture: Option<Architecture>,
) -> String {
    match (platform, architecture) {
        (Some(platform), Some(architecture)) => format!("{name} [{platform} {architecture}]"),
        (Some(platform), None) => format!("{name} [{platform}]"),
        _ => name.to_owned(),
    }
}

/// The downloads a shared layer goes into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Attachment {
    /// Every download of the package. The server keeps this choice for the next package.
    EveryDownload,
    /// The downloads at these depot indexes, ascending and without repeats.
    Downloads(Vec<usize>),
}

/// What a depot of a publish becomes. Only a download carries tags; only a layer goes into
/// other depots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DepotKind {
    Download {
        platform: Option<Platform>,
        architecture: Option<Architecture>,
    },
    /// Made only by [`depots`], which resolves the `--shared` targets.
    Layer(Attachment),
}

/// One build to publish: a folder (or one file) and the depot it becomes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepotSpec {
    pub name: String,
    pub source: PathBuf,
    pub kind: DepotKind,
}

/// One shared layer to publish, as `--shared` names it: a folder (or one file) and its targets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerSpec {
    pub name: String,
    /// Download names or platform tokens. Empty attaches the layer to every download.
    pub targets: Vec<String>,
    pub source: PathBuf,
}

/// The longest download name the server stores.
const MAX_NAME_CHARS: usize = 450;

impl DepotSpec {
    /// An untagged build named after its folder or file.
    pub fn untagged(source: PathBuf, name: Option<String>) -> Result<Self, String> {
        let name = match name {
            Some(name) => name,
            None => default_name(&source)?,
        };
        check_name("download", &name)?;
        let kind = DepotKind::Download { platform: None, architecture: None };
        Ok(Self { name, source, kind })
    }

    /// Parses `<name>[:platform[:arch]]=<dir>`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let (head, source) = split_spec(text, "<name>[:platform[:arch]]=<folder>")?;
        let mut parts = head.split(':');
        let name = parts.next().unwrap_or_default().trim().to_owned();
        let platform = parts.next().map(parse_platform).transpose()?;
        let architecture = parts.next().map(parse_architecture).transpose()?;
        if parts.next().is_some() {
            return Err(format!("'{head}' has more than <name>:<platform>:<arch>"));
        }
        check_name("download", &name)?;
        check_tags(platform, architecture)?;
        Ok(Self { name, source, kind: DepotKind::Download { platform, architecture } })
    }

    pub fn role(&self) -> DepotRole {
        match self.kind {
            DepotKind::Download { .. } => DepotRole::Download,
            DepotKind::Layer(_) => DepotRole::SharedLayer,
        }
    }

    /// The platform tag of a download; a layer has none.
    pub fn platform(&self) -> Option<Platform> {
        match self.kind {
            DepotKind::Download { platform, .. } => platform,
            DepotKind::Layer(_) => None,
        }
    }

    /// The architecture tag of a download; a layer has none.
    pub fn architecture(&self) -> Option<Architecture> {
        match self.kind {
            DepotKind::Download { architecture, .. } => architecture,
            DepotKind::Layer(_) => None,
        }
    }

    pub fn attachment(&self) -> Option<&Attachment> {
        match &self.kind {
            DepotKind::Download { .. } => None,
            DepotKind::Layer(attachment) => Some(attachment),
        }
    }

    /// `download` or `shared layer`, for messages.
    pub fn noun(&self) -> &'static str {
        match self.kind {
            DepotKind::Download { .. } => "download",
            DepotKind::Layer(_) => "shared layer",
        }
    }

    /// The name with the tags of a download, see [`tagged_name`].
    pub fn label(&self) -> String {
        tagged_name(&self.name, self.platform(), self.architecture())
    }
}

impl LayerSpec {
    /// Parses `<name>[:<target>[,<target>...]]=<dir>`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let (head, source) = split_spec(text, "<name>[:<target>[,<target>...]]=<folder>")?;
        let (name, targets) = match head.split_once(':') {
            Some((name, list)) => (name, parse_targets(list)?),
            None => (head, Vec::new()),
        };
        let name = name.trim().to_owned();
        check_name("layer", &name)?;
        Ok(Self { name, targets, source })
    }
}

/// Splits a `--depot` or `--shared` value at its first `=`. The folder after it may hold `:` and
/// `=` (a Windows drive letter); the head before it holds neither.
fn split_spec<'a>(text: &'a str, shape: &str) -> Result<(&'a str, PathBuf), String> {
    let Some((head, source)) = text.split_once('=') else {
        return Err(format!("'{text}' is not {shape}"));
    };
    if source.is_empty() {
        return Err(format!("'{text}' names no folder after '='"));
    }
    Ok((head, PathBuf::from(source)))
}

/// The depots of one publish: the downloads in their order, then each shared layer with its
/// targets resolved to download indexes. Refuses layers without a download.
pub fn depots(downloads: Vec<DepotSpec>, layers: Vec<LayerSpec>) -> Result<Vec<DepotSpec>, String> {
    if downloads.is_empty() && !layers.is_empty() {
        return Err(
            "a shared layer goes into downloads; add a build folder or a --depot".to_owned()
        );
    }
    let mut resolved = Vec::with_capacity(layers.len());
    for layer in layers {
        let attachment = attachment(&downloads, &layer)?;
        resolved.push(DepotSpec {
            name: layer.name,
            source: layer.source,
            kind: DepotKind::Layer(attachment),
        });
    }
    let mut depots = downloads;
    depots.extend(resolved);
    Ok(depots)
}

fn attachment(downloads: &[DepotSpec], layer: &LayerSpec) -> Result<Attachment, String> {
    if layer.targets.is_empty() {
        return Ok(Attachment::EveryDownload);
    }
    let mut indexes = BTreeSet::new();
    for target in &layer.targets {
        indexes.extend(target_downloads(downloads, &layer.name, target)?);
    }
    Ok(Attachment::Downloads(indexes.into_iter().collect()))
}

/// The downloads one target selects: a download name in any case, or every download of a
/// platform. When the name and the platform both select downloads, they must select the same.
fn target_downloads(
    downloads: &[DepotSpec],
    layer: &str,
    target: &str,
) -> Result<Vec<usize>, String> {
    let selected = |matches: &dyn Fn(&DepotSpec) -> bool| -> Vec<usize> {
        downloads.iter().enumerate().filter(|(_, spec)| matches(spec)).map(|(at, _)| at).collect()
    };
    let lowered = target.to_lowercase();
    let by_name = selected(&|spec| spec.name.to_lowercase() == lowered);
    let by_platform = Platform::parse(target)
        .map(|platform| selected(&|spec| spec.platform() == Some(platform)))
        .unwrap_or_default();
    match (by_name.is_empty(), by_platform.is_empty()) {
        (true, true) => Err(format!(
            "the target '{target}' of the shared layer '{layer}' matches no download; \
             name a download or a platform (windows, linux, mac, android)"
        )),
        (false, true) => Ok(by_name),
        (true, false) => Ok(by_platform),
        (false, false) if by_name == by_platform => Ok(by_name),
        (false, false) => Err(format!(
            "the target '{target}' of the shared layer '{layer}' names a download and a platform \
             that select other downloads; rename that download"
        )),
    }
}

fn parse_targets(list: &str) -> Result<Vec<String>, String> {
    let targets: Vec<String> = list.split(',').map(|target| target.trim().to_owned()).collect();
    if targets.iter().any(String::is_empty) {
        return Err(format!("'{list}' holds an empty target; separate targets with one ','"));
    }
    if let Some(target) = targets.iter().find(|target| target.contains(':')) {
        return Err(format!(
            "'{target}' is not one target; separate targets with ',' (a shared layer has no architecture)"
        ));
    }
    Ok(targets)
}

fn parse_platform(token: &str) -> Result<Platform, String> {
    Platform::parse(token.trim())
        .ok_or_else(|| format!("unknown platform '{token}' (windows, linux, mac, android)"))
}

fn parse_architecture(token: &str) -> Result<Architecture, String> {
    Architecture::parse(token.trim())
        .ok_or_else(|| format!("unknown architecture '{token}' (x64, x86, arm64, arm32)"))
}

fn check_tags(
    platform: Option<Platform>,
    architecture: Option<Architecture>,
) -> Result<(), String> {
    match (platform, architecture) {
        (Some(platform), Some(_)) if !platform.takes_architecture() => {
            Err(format!("a {platform} download serves every architecture, so it takes none"))
        }
        _ => Ok(()),
    }
}

fn check_name(kind: &str, name: &str) -> Result<(), String> {
    let length = name.chars().count();
    if length == 0 || length > MAX_NAME_CHARS || name.chars().any(char::is_control) {
        return Err(format!(
            "the {kind} name '{name}' must have 1 to {MAX_NAME_CHARS} characters and no control characters"
        ));
    }
    Ok(())
}

fn default_name(source: &std::path::Path) -> Result<String, String> {
    let absolute = std::path::absolute(source).unwrap_or_else(|_| source.to_path_buf());
    absolute
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or_else(|| format!("cannot name a download after '{}'; pass --name", source.display()))
}

#[cfg(test)]
mod tests;
