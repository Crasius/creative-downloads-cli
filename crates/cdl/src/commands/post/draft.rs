//! The merge of the command line options into a full draft save. Kept apart from the network
//! calls so the merge rules (what a new link drops, when a download card appears, which tiers a
//! paywall can name) are plain functions.

use uuid::Uuid;

use cdl_api::creator::authoring_contract::{PostKey, check_key};
use cdl_api::creator::check_length;
use cdl_api::creator::post::{
    EXCERPT_MAX_LENGTH, Post, PostAccess, SavePostRequest, TITLE_MAX_LENGTH,
};
use cdl_api::creator::rich_text::{self, DownloadCard, MediaIds, PostBlocks};
use cdl_core::{CliError, Result};

use super::PostFields;
use super::resolve::Lookups;
use crate::commands::markdown::MarkdownSource;

/// What a create or an update starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Origin {
    Created,
    Existing,
}

/// The fields that only `update` can change.
#[derive(Debug, Clone, Default)]
pub(super) struct Edits {
    pub(super) title: Option<String>,
    pub(super) community: Option<Uuid>,
}

/// What the command read, looked up and uploaded before the merge.
#[derive(Debug, Default)]
pub(super) struct Inputs<'a> {
    /// The new body, when `--file` or `--stdin` gave one.
    pub(super) markdown: Option<&'a MarkdownSource>,
    /// The new body as a checked rich-text document, from `--body-json`.
    pub(super) body_json: Option<&'a str>,
    /// The asset IDs of the body images.
    pub(super) media: MediaIds,
    /// The asset ID of `--cover-file`.
    pub(super) cover: Option<Uuid>,
    /// The tiers, the collection and the publish result that the options named.
    pub(super) lookups: Option<&'a Lookups>,
}

/// The save that the options ask for, starting from the loaded post.
pub(super) fn apply(
    post: &Post,
    edits: Edits,
    fields: &PostFields,
    inputs: &Inputs<'_>,
    origin: Origin,
) -> Result<SavePostRequest> {
    let mut request = SavePostRequest::keeping(post);
    if let Some(title) = edits.title {
        check_length("title", &title, TITLE_MAX_LENGTH)?;
        // The server trims the title, so a rerun compares with what it stores.
        title.trim().clone_into(&mut request.title);
    }
    if let Some(community) = edits.community {
        request.community_id = Some(community);
    }
    if let Some(key) = &fields.key {
        check_key(key)?;
        request.key = PostKey::new(Some(key.clone()));
    }
    if let Some(excerpt) = &fields.excerpt {
        check_length("excerpt", excerpt, EXCERPT_MAX_LENGTH)?;
        request.excerpt = (!excerpt.is_empty()).then(|| excerpt.clone());
    }
    if fields.members_only {
        request.access = PostAccess::Members;
    } else if fields.public {
        request.access = PostAccess::Public;
    }
    apply_binding(&mut request, fields);
    apply_settings(&mut request, fields, inputs);
    if let Some(cover) = fields.cover.or(inputs.cover) {
        request.cover_media_asset_id = Some(cover);
    } else if fields.no_cover {
        request.cover_media_asset_id = None;
    }
    apply_body(&mut request, fields, inputs, origin)?;
    check_tiers(&request)?;
    Ok(request)
}

/// The switches and lists that replace a value of the post when they are given.
fn apply_settings(request: &mut SavePostRequest, fields: &PostFields, inputs: &Inputs<'_>) {
    if fields.promote {
        request.is_promoted = true;
    } else if fields.no_promote {
        request.is_promoted = false;
    }
    if !fields.tags.is_empty() {
        request.tags = normalized_tags(&fields.tags);
    } else if fields.no_tags {
        request.tags.clear();
    }
    if let Some(tier_ids) = inputs.lookups.and_then(|lookups| lookups.tier_ids.as_ref()) {
        request.required_tier_ids.clone_from(tier_ids);
    } else if fields.no_tiers {
        request.required_tier_ids.clear();
    }
    if let Some(time) = fields.schedule {
        request.scheduled_publish_at = Some(time);
    } else if fields.no_schedule {
        request.scheduled_publish_at = None;
    }
    if fields.mail {
        request.send_mail = true;
    } else if fields.no_mail {
        request.send_mail = false;
    }
    if fields.comments {
        request.comments_enabled = true;
    } else if fields.no_comments {
        request.comments_enabled = false;
    }
    if let Some(collection) = inputs.lookups.and_then(|lookups| lookups.collection) {
        request.collection_id = Some(collection);
    } else if fields.no_collection {
        request.collection_id = None;
    }
}

fn apply_body(
    request: &mut SavePostRequest,
    fields: &PostFields,
    inputs: &Inputs<'_>,
    origin: Origin,
) -> Result<()> {
    if let Some(body) = inputs.body_json {
        body.clone_into(&mut request.body);
        return Ok(());
    }
    let card = if fields.no_download_card { None } else { download_card(request) };
    let blocks = PostBlocks {
        card,
        latest: inputs.lookups.and_then(|lookups| lookups.latest),
        tiers: inputs.lookups.map_or(&[], |lookups| lookups.tiers.as_slice()),
    };
    if let Some(source) = inputs.markdown {
        let body = rich_text::markdown_to_post_body(&source.text, blocks, &inputs.media)
            .map_err(|error| source.locate(error))?;
        request.body = rich_text::to_wire(&body);
    } else if origin == Origin::Created && card.is_some() {
        // A new post with a linked creation and no body file still gets its download card.
        let body = rich_text::markdown_to_post_body("", blocks, &inputs.media)?;
        request.body = rich_text::to_wire(&body);
    }
    Ok(())
}

/// The tier rules of the backend, checked before any upload: only a members-only post requires
/// tiers, and a paywall line names only tiers that the post requires (any, when it requires none).
fn check_tiers(request: &SavePostRequest) -> Result<()> {
    let requires_tiers = !request.required_tier_ids.is_empty();
    if requires_tiers && request.access != PostAccess::Members {
        return Err(CliError::Input(
            "only a members-only post requires tiers; add --members-only (access: members), or \
             drop the tiers with --no-tiers"
                .to_owned(),
        ));
    }
    if !requires_tiers {
        return Ok(());
    }
    let document = rich_text::from_wire(&request.body)?;
    let outside: Vec<&str> = rich_text::paywall_tier_ids(&document)
        .into_iter()
        .filter(|tier| !request.required_tier_ids.iter().any(|required| required == tier))
        .collect();
    if outside.is_empty() {
        return Ok(());
    }
    Err(CliError::Input(format!(
        "a paywall line names the tier ID {}, which the post does not require; add it to the \
         tiers of the post",
        outside.join(", ")
    )))
}

/// The tags as the server stores them: trimmed, and the first spelling of a tag that repeats in
/// another case. A rerun then compares with what the server holds.
fn normalized_tags(tags: &[String]) -> Vec<String> {
    let mut kept: Vec<String> = Vec::with_capacity(tags.len());
    for tag in tags.iter().map(|tag| tag.trim()) {
        if !kept.iter().any(|known| known.to_lowercase() == tag.to_lowercase()) {
            kept.push(tag.to_owned());
        }
    }
    kept
}

/// A new creation drops the old variant and package; a new variant drops the old package.
fn apply_binding(request: &mut SavePostRequest, fields: &PostFields) {
    if fields.unlink_creation {
        request.creation_id = None;
        request.variant_id = None;
        request.package_id = None;
        return;
    }
    if let Some(creation) = fields.creation {
        request.creation_id = Some(creation.to_string());
        request.variant_id = fields.variant;
        request.package_id = fields.package;
    } else if let Some(variant) = fields.variant {
        request.variant_id = Some(variant);
        request.package_id = fields.package;
    } else if let Some(package) = fields.package {
        request.package_id = Some(package);
    }
}

fn download_card(request: &SavePostRequest) -> Option<DownloadCard> {
    let creation = Uuid::parse_str(request.creation_id.as_deref()?).ok()?;
    Some(DownloadCard { creation, variant: request.variant_id, package: request.package_id })
}
