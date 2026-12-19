//! The page draft of a creation page.
//!
//! A page has a head (name, kind, cover tone, short description) and parts (the blocks of the page,
//! each a JSON payload of its part type). The owner edits both in a private draft, and only a
//! publish of the draft shows the changes to visitors. A shared file has no page and no draft.
//!
//! The server reads the draft as the whole page that the Studio editor shows: the draft when one
//! exists, else the live page. The owner read of a creation holds the live page. [`PagePlan::between`]
//! compares the two as the Studio does before a publish: parts match by their ID and compare by
//! kind, schema version and payload, not by their place on the page.
//!
//! Each write names a revision that the draft read gave. The server refuses an older revision with
//! 409, so a publish never takes a draft that its caller did not see.

use cdl_core::{ApiClient, Result, Service};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::creations::{self, CoverTone, CreationChange, CreationForm, CreationKind};

const CREATIONS: &str = "creations";
const PAGE_DRAFT: &str = "page-draft";

/// The page as the editor shows it: the draft when one exists, else the live page.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageDraft {
    /// The revision that a publish names.
    pub revision: String,
    /// A draft exists. Without one, the head and the parts are the ones of the live page.
    pub has_draft: bool,
    pub head: PageHead,
    /// The revision that a write of the head names.
    pub head_revision: String,
    #[serde(default)]
    pub parts: Vec<PagePart>,
}

/// The live page, from the owner read of a creation.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LivePage {
    pub form: CreationForm,
    #[serde(flatten)]
    pub head: PageHead,
    #[serde(default)]
    pub parts: Vec<PagePart>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageHead {
    #[serde(default)]
    pub public_display_name: Option<String>,
    pub kind: CreationKind,
    pub cover_tone: CoverTone,
    #[serde(default)]
    pub short_description: String,
}

/// One part of a page. The place of the part (region and position) does not count for a change.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PagePart {
    /// The same in the draft and on the live page.
    pub id: Uuid,
    /// The key of the part type, for example `links`.
    pub kind: String,
    /// The schema version of the payload.
    pub version: i32,
    pub payload: serde_json::Value,
}

/// What a publish of the draft changes on the live page.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PagePlan {
    pub head: Vec<HeadChange>,
    pub parts: Vec<PartChange>,
}

/// A head field of the draft that differs from the live page. The JSON names the field as the
/// server does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "field", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum HeadChange {
    PublicDisplayName { before: Option<String>, after: Option<String> },
    Kind { before: CreationKind, after: CreationKind },
    CoverTone { before: CoverTone, after: CoverTone },
    ShortDescription { before: String, after: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartChange {
    pub id: Uuid,
    /// The key of the part type.
    pub kind: String,
    pub change: PartChangeKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PartChangeKind {
    /// Only the draft has the part.
    Added,
    /// Only the live page has the part.
    Removed,
    /// The kind, the schema version or the payload differs.
    Changed,
}

#[derive(Serialize)]
struct PublishBody<'a> {
    revision: &'a str,
}

impl PagePlan {
    /// The changes from `live` to `draft`. Without a draft, nothing changes.
    pub fn between(live: &LivePage, draft: &PageDraft) -> Self {
        if !draft.has_draft {
            return Self::default();
        }
        let parts = draft
            .parts
            .iter()
            .filter_map(|part| {
                let before = live.parts.iter().find(|candidate| candidate.id == part.id);
                let change = match before {
                    None => PartChangeKind::Added,
                    Some(before) if is_same_part(before, part) => return None,
                    Some(_) => PartChangeKind::Changed,
                };
                Some(PartChange { id: part.id, kind: part.kind.clone(), change })
            })
            .chain(
                live.parts
                    .iter()
                    .filter(|part| draft.parts.iter().all(|candidate| candidate.id != part.id))
                    .map(|part| PartChange {
                        id: part.id,
                        kind: part.kind.clone(),
                        change: PartChangeKind::Removed,
                    }),
            )
            .collect();
        Self { head: head_changes(&live.head, &draft.head), parts }
    }

    pub fn is_empty(&self) -> bool {
        self.head.is_empty() && self.parts.is_empty()
    }
}

fn head_changes(live: &PageHead, draft: &PageHead) -> Vec<HeadChange> {
    let name = |head: &PageHead| {
        head.public_display_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
    };
    let mut changes = Vec::new();
    let (before, after) = (name(live), name(draft));
    if before != after {
        changes.push(HeadChange::PublicDisplayName { before, after });
    }
    if live.kind != draft.kind {
        changes.push(HeadChange::Kind { before: live.kind, after: draft.kind });
    }
    if live.cover_tone != draft.cover_tone {
        changes.push(HeadChange::CoverTone { before: live.cover_tone, after: draft.cover_tone });
    }
    if live.short_description != draft.short_description {
        changes.push(HeadChange::ShortDescription {
            before: live.short_description.clone(),
            after: draft.short_description.clone(),
        });
    }
    changes
}

/// JSON values compare objects by their members, so the order of the keys does not count.
fn is_same_part(first: &PagePart, second: &PagePart) -> bool {
    first.kind == second.kind && first.version == second.version && first.payload == second.payload
}

pub async fn get(api: &ApiClient, creation: Uuid) -> Result<PageDraft> {
    api.get(Service::Content, &[CREATIONS, &creation.to_string(), PAGE_DRAFT]).send_json().await
}

/// The live page from the owner read of the creation.
pub async fn live(api: &ApiClient, creation: Uuid) -> Result<LivePage> {
    api.get(Service::Content, &[CREATIONS, &creation.to_string()]).send_json().await
}

/// Writes the name into the head of the draft. `head_revision` comes from [`get`].
pub async fn rename(
    api: &ApiClient,
    creation: Uuid,
    head_revision: &str,
    name: &str,
) -> Result<()> {
    let patch = creations::change_patch(&[CreationChange::Name(name.to_owned())])?;
    api.patch(Service::Content, &[CREATIONS, &creation.to_string(), PAGE_DRAFT])
        .query("headRevision", head_revision)
        .json_patch(&patch)?
        .send_empty()
        .await
}

/// Makes the draft of `revision` the live page.
pub async fn publish(api: &ApiClient, creation: Uuid, revision: &str) -> Result<()> {
    api.post(Service::Content, &[CREATIONS, &creation.to_string(), PAGE_DRAFT, "publish"])
        .json(&PublishBody { revision })?
        .send_empty()
        .await
}

#[cfg(test)]
#[path = "page_draft_tests.rs"]
mod tests;
