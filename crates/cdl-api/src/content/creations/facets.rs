//! The closed value sets of a creation: its form, kind and cover tone, and the form and status
//! filters of the list.
//!
//! A JSON body carries each one as a camelCase token (`"print3D"`, `"fileLink"`). A query value binds
//! by member name (`status=NeedsYou`, `form=FileLink`), so the list sends `query_value`.

use std::fmt;

use serde::{Deserialize, Serialize};

/// The form of a creation. A shared file can become a page; a page never becomes a shared file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CreationForm {
    /// A creation with its own page.
    Page,
    /// One file behind a short link, without a page.
    FileLink,
    /// A form that this version of the tool does not know.
    #[serde(other)]
    Unknown,
}

/// What a creation page offers. The Studio offers the kinds in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CreationKind {
    Game,
    Print3D,
    Model3D,
    Album,
    BrushSet,
    Wallpapers,
    SamplePack,
    PrintAndPlay,
    Other,
    /// A kind that this version of the tool does not know.
    #[serde(other)]
    Unknown,
}

/// The color of the generated cover of a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CoverTone {
    Blue,
    Teal,
    Moss,
    Amber,
    Clay,
    Plum,
    Slate,
    Indigo,
    /// A tone that this version of the tool does not know.
    #[serde(other)]
    Unknown,
}

/// The form filter of the list. It has no `Unknown` member, because the list endpoint binds only
/// the forms that it knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormFilter {
    Page,
    FileLink,
}

/// The status filter of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreationStatus {
    /// A version is live in at least one variant.
    Live,
    /// No version is live.
    Drafts,
    /// Something waits for the creator: a version to publish, a failed or paused upload, or a
    /// moderation notice. A live creation can be in this set too.
    NeedsYou,
}

impl FormFilter {
    /// The member name, for the `form` query parameter.
    pub fn query_value(self) -> &'static str {
        match self {
            Self::Page => "Page",
            Self::FileLink => "FileLink",
        }
    }
}

impl CreationStatus {
    /// The member name, for the `status` query parameter.
    pub fn query_value(self) -> &'static str {
        match self {
            Self::Live => "Live",
            Self::Drafts => "Drafts",
            Self::NeedsYou => "NeedsYou",
        }
    }
}

impl fmt::Display for CreationForm {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Page => "page",
            Self::FileLink => "shared file",
            Self::Unknown => "unknown",
        })
    }
}

/// The words of the Studio.
impl fmt::Display for CreationKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Game => "Game",
            Self::Print3D => "3D print",
            Self::Model3D => "3D model",
            Self::Album => "Album",
            Self::BrushSet => "Brush set",
            Self::Wallpapers => "Wallpapers",
            Self::SamplePack => "Sample pack",
            Self::PrintAndPlay => "Print and play",
            Self::Other => "Other",
            Self::Unknown => "Unknown",
        })
    }
}

impl fmt::Display for CoverTone {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Blue => "blue",
            Self::Teal => "teal",
            Self::Moss => "moss",
            Self::Amber => "amber",
            Self::Clay => "clay",
            Self::Plum => "plum",
            Self::Slate => "slate",
            Self::Indigo => "indigo",
            Self::Unknown => "unknown",
        })
    }
}
