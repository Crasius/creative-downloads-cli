//! `cdl creation rename`, `plan` and `publish`: the name and the page draft of a creation.
//!
//! The head and the parts of a page change only in its private draft, as in the Studio editor, and
//! a publish of the draft shows them to visitors. So `rename` writes the name of a page into the
//! draft, and the name of a shared file, which has no page, into the creation. `plan` shows what a
//! publish changes, and `publish` shows the same plan and then publishes the draft revision that it
//! read. A draft that changed after that read makes the server refuse the publish with 409.

use serde::Serialize;
use uuid::Uuid;

use cdl_api::content::creations::{self, CreationChange, CreationForm};
use cdl_api::content::page_draft::{self, HeadChange, PageDraft, PagePlan, PartChangeKind};
use cdl_core::{CliError, Result};

use crate::context::Context;
use crate::output::Human;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RenamedView {
    id: Uuid,
    name: String,
    /// The name went into the page draft, not to visitors.
    draft: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PlanView {
    creation_id: Uuid,
    /// The draft revision that the plan shows and that a publish names.
    revision: String,
    has_draft: bool,
    pending: bool,
    #[serde(flatten)]
    plan: PagePlan,
    /// Only `cdl creation publish` writes it.
    #[serde(skip_serializing_if = "Option::is_none")]
    published: Option<bool>,
}

pub async fn rename(id: Uuid, name: &str, context: &Context) -> Result<()> {
    let api = context.api();
    let name = creations::validate_name(name)?.to_owned();
    let creation = creations::get(api, id).await?;
    let is_page = creation.form != CreationForm::FileLink;
    if is_page {
        let draft = page_draft::get(api, id).await?;
        page_draft::rename(api, id, &draft.head_revision, &name).await.map_err(|error| {
            draft_moved(error, &format!("run 'cdl creation rename {id}' again"))
        })?;
    } else {
        creations::change(api, id, &[CreationChange::Name(name.clone())]).await?;
    }
    let view = RenamedView { id, name, draft: is_page };
    context.output.emit(&view, |view| {
        Human::Text(if view.draft {
            format!(
                "Saved the name '{}' in the page draft. Visitors see it after \
                 'cdl creation publish {}'.",
                view.name, view.id
            )
        } else {
            format!("Renamed the shared file to '{}'.", view.name)
        })
    })
}

pub async fn plan(id: Uuid, context: &Context) -> Result<()> {
    let (draft, plan) = load(id, context).await?;
    let view = plan_view(id, draft, plan, None);
    context.output.emit(&view, |view| Human::Text(plan_text(&view.plan)))
}

pub async fn publish(id: Uuid, yes: bool, context: &Context) -> Result<()> {
    let (draft, plan) = load(id, context).await?;
    if plan.is_empty() {
        let view = plan_view(id, draft, plan, Some(false));
        return context.output.emit(&view, |view| Human::Text(plan_text(&view.plan)));
    }
    if !yes {
        for line in plan_lines(&plan) {
            context.output.status(line);
        }
        return Err(CliError::Input(format!(
            "the publish shows these changes to visitors; pass --yes to publish them \
             ('cdl creation plan {id}' lists them)"
        )));
    }
    page_draft::publish(context.api(), id, &draft.revision).await.map_err(|error| {
        draft_moved(error, &format!("run 'cdl creation plan {id}' and try again"))
    })?;
    let view = plan_view(id, draft, plan, Some(true));
    context.output.emit(&view, |view| {
        let lines = plan_lines(&view.plan).join("\n");
        Human::Text(format!("{lines}\nPublished the page draft. Visitors see these changes."))
    })
}

/// The draft and what its publish changes. A shared file has no page, so the server has no draft.
async fn load(id: Uuid, context: &Context) -> Result<(PageDraft, PagePlan)> {
    let api = context.api();
    let live = page_draft::live(api, id).await?;
    if live.form == CreationForm::FileLink {
        return Err(CliError::Input(format!(
            "{id} is a shared file; a shared file has no page and no page draft"
        )));
    }
    let draft = page_draft::get(api, id).await?;
    let plan = PagePlan::between(&live, &draft);
    Ok((draft, plan))
}

fn plan_view(id: Uuid, draft: PageDraft, plan: PagePlan, published: Option<bool>) -> PlanView {
    PlanView {
        creation_id: id,
        revision: draft.revision,
        has_draft: draft.has_draft,
        pending: !plan.is_empty(),
        plan,
        published,
    }
}

/// A 409 of a draft write has no problem text, only the current revisions.
fn draft_moved(error: CliError, next_step: &str) -> CliError {
    match error {
        CliError::Api(mut failure) if failure.status == 409 => {
            failure.detail = format!("the page draft changed since cdl read it; {next_step}");
            failure.extensions.clear();
            CliError::Api(failure)
        }
        other => other,
    }
}

fn plan_text(plan: &PagePlan) -> String {
    if plan.is_empty() {
        return "No pending changes.".to_owned();
    }
    plan_lines(plan).join("\n")
}

fn plan_lines(plan: &PagePlan) -> Vec<String> {
    let text = |value: Option<&str>| {
        value.filter(|value| !value.is_empty()).map_or_else(|| "(none)".to_owned(), quoted)
    };
    let head = plan.head.iter().map(|change| match change {
        HeadChange::PublicDisplayName { before, after } => {
            format!("Name: {} -> {}", text(before.as_deref()), text(after.as_deref()))
        }
        HeadChange::Kind { before, after } => format!("Kind: {before} -> {after}"),
        HeadChange::CoverTone { before, after } => format!("Cover tone: {before} -> {after}"),
        HeadChange::ShortDescription { before, after } => {
            format!("Short description: {} -> {}", text(Some(before)), text(Some(after)))
        }
    });
    let parts = plan.parts.iter().map(|part| {
        let change = match part.change {
            PartChangeKind::Added => "added",
            PartChangeKind::Removed => "removed",
            PartChangeKind::Changed => "changed",
        };
        format!("Part {} {}: {change}", part.kind, part.id)
    });
    head.chain(parts).collect()
}

fn quoted(value: &str) -> String {
    format!("'{value}'")
}
