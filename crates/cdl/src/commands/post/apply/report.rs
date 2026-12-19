//! What `cdl post apply` prints: the result of a run, or the plan of `--dry-run`.

use std::path::Path;

use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use cdl_api::creator::community::Community;
use cdl_api::creator::post::{Post, PostStatus, SavePostRequest};
use cdl_core::Result;

use super::super::PostFields;
use super::super::save::{Prepared, changed_body};
use super::{changes, publish_step};
use crate::commands::media::{PlannedFile, Reused};
use crate::context::Context;
use crate::output::{self, Human, or_dash};

/// What a run did to the post.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Action {
    Created,
    Updated,
    Unchanged,
}

/// Where the post stands after the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum State {
    Draft,
    Scheduled,
    Published,
}

/// What a run prints.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Applied {
    action: Action,
    id: Uuid,
    key: String,
    slug: String,
    state: State,
    /// The public address; only for a published post of a profile that names the web app.
    url: Option<String>,
    uploaded: usize,
    reused: usize,
}

impl Applied {
    pub(super) fn new(
        context: &Context,
        community: &Community,
        post: Post,
        action: Action,
        key: &str,
        reused: &Reused,
        prepared: &Prepared,
    ) -> Self {
        let state = match (post.status, post.scheduled_publish_at) {
            (PostStatus::Published, _) => State::Published,
            (_, Some(_)) => State::Scheduled,
            _ => State::Draft,
        };
        let url =
            (state == State::Published).then(|| public_url(context, community, &post)).flatten();
        Self {
            action,
            id: post.id,
            key: key.to_owned(),
            slug: post.slug,
            state,
            url,
            uploaded: prepared.plan.files().len() - reused.len(),
            reused: reused.len(),
        }
    }
}

/// `<web>/creators/<publisher>/c/<community>/posts/<post>`, the address of the reader.
fn public_url(context: &Context, community: &Community, post: &Post) -> Option<String> {
    let mut url = context.profile.profile.web_url.clone()?;
    url.path_segments_mut().ok()?.pop_if_empty().extend([
        "creators",
        &community.publisher_slug,
        "c",
        &community.slug,
        "posts",
        &post.slug,
    ]);
    Some(url.to_string())
}

pub(super) fn emit_applied(context: &Context, applied: &Applied) -> Result<()> {
    context.output.emit(applied, |applied| {
        Human::Fields(vec![
            ("Action", label(applied.action).to_owned()),
            ("ID", applied.id.to_string()),
            ("Key", applied.key.clone()),
            ("Slug", applied.slug.clone()),
            ("State", state_label(applied.state).to_owned()),
            ("Link", or_dash(applied.url.as_deref())),
            ("Uploaded", applied.uploaded.to_string()),
            ("Reused", applied.reused.to_string()),
        ])
    })
}

/// What `--dry-run` prints.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Plan<'a> {
    dry_run: bool,
    /// `create`, `update` or `unchanged`.
    action: &'static str,
    id: Option<Uuid>,
    key: &'a str,
    /// `now`, `again` (a public post with a changed draft), `scheduled` or `no`.
    publish: &'static str,
    uploads: Vec<&'a PlannedFile>,
    reused: Vec<ReusedFile<'a>>,
    /// The converted body, when the run changes it.
    document: Option<Value>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReusedFile<'a> {
    file: &'a Path,
    asset_id: Uuid,
}

/// The plan of a run that would save `planned` (with the reused media IDs in place).
pub(super) fn plan<'a>(
    key: &'a str,
    existing: Option<&Post>,
    prepared: &'a Prepared,
    reused: &Reused,
    planned: &SavePostRequest,
    fields: &PostFields,
) -> Result<Plan<'a>> {
    let mut uploads = Vec::new();
    let mut reused_files = Vec::new();
    for (file, planned_file) in prepared.plan.entries() {
        match reused.get(file) {
            Some(asset_id) => reused_files.push(ReusedFile { file: &planned_file.file, asset_id }),
            None => uploads.push(planned_file),
        }
    }
    let changed = changes(existing, planned) || !uploads.is_empty();
    let action = match existing {
        None => "create",
        Some(_) if changed => "update",
        Some(_) => "unchanged",
    };
    let was_public = existing.is_some_and(|post| post.status == PostStatus::Published);
    let publish = if publish_step(fields.publish, was_public, changed) {
        if was_public { "again" } else { "now" }
    } else if planned.scheduled_publish_at.is_some() && !was_public {
        "scheduled"
    } else {
        "no"
    };
    let document = match existing {
        Some(post) => changed_body(post, planned)?,
        None => Some(cdl_api::creator::rich_text::from_wire(&planned.body)?),
    };
    Ok(Plan {
        dry_run: true,
        action,
        id: existing.map(|post| post.id),
        key,
        publish,
        uploads,
        reused: reused_files,
        document,
    })
}

pub(super) fn emit_plan(context: &Context, plan: &Plan<'_>) -> Result<()> {
    context.output.emit(plan, |plan| {
        let mut lines = vec![
            format!(
                "Action: {}{}",
                plan.action,
                plan.id.map(|id| format!(" {id}")).unwrap_or_default()
            ),
            format!("Key: {}", plan.key),
            format!("Publish: {}", plan.publish),
        ];
        for file in &plan.uploads {
            lines.push(format!(
                "Upload: {} ({}, {})",
                file.file.display(),
                file.format,
                output::bytes(file.bytes)
            ));
        }
        for file in &plan.reused {
            lines.push(format!("Reuse: {} as {}", file.file.display(), file.asset_id));
        }
        if let Some(document) = &plan.document {
            let blocks = document.get("content").and_then(Value::as_array).map_or(0, Vec::len);
            lines.push(format!("Body: {blocks} blocks (-o json shows them)"));
        }
        lines.push("Dry run: nothing was uploaded or saved.".to_owned());
        Human::Text(lines.join("\n"))
    })
}

fn label(action: Action) -> &'static str {
    match action {
        Action::Created => "created",
        Action::Updated => "updated",
        Action::Unchanged => "unchanged",
    }
}

fn state_label(state: State) -> &'static str {
    match state {
        State::Draft => "draft",
        State::Scheduled => "scheduled",
        State::Published => "published",
    }
}
