//! The write path of `create`, `update` and `apply`: read and check the body and the media files,
//! convert with placeholder IDs, and after the uploads save the draft (and publish it when asked).

use std::collections::HashMap;
use std::path::Path;

use uuid::Uuid;

use cdl_api::content::media::MediaKind;
use cdl_api::creator::authoring_contract::{PostKey, explain_key_conflict};
use cdl_api::creator::post::{self, Post, PostAccess, PostStatus, SavePostRequest};
use cdl_api::creator::rich_text::{self, MarkerNeeds};
use cdl_core::{CliError, Result};

use super::PostFields;
use super::draft::{self, Edits, Inputs, Origin};
use super::resolve::Lookups;
use crate::commands::markdown::{self, MarkdownSource};
use crate::commands::media::{self, FileRef, MarkdownImages, MediaPlan, Uploaded};
use crate::context::Context;

/// The body source and the media files of a save, checked before any upload.
#[derive(Debug)]
pub(super) struct Prepared {
    markdown: Option<MarkdownSource>,
    /// The checked `--body-json` document as a JSON string.
    body_json: Option<String>,
    images: MarkdownImages,
    pub(super) cover: Option<FileRef>,
    pub(super) plan: MediaPlan,
}

impl Prepared {
    /// Reads the body of `--file`, `--stdin` or `--body-json` and checks every media file.
    pub(super) async fn read(fields: &PostFields) -> Result<Self> {
        let markdown = markdown::read(fields.file.as_deref(), fields.stdin).await?;
        Self::with_markdown(markdown, fields).await
    }

    /// Checks `markdown` and the media files of `fields`; fails on the first bad input with all
    /// of it.
    pub(super) async fn with_markdown(
        markdown: Option<MarkdownSource>,
        fields: &PostFields,
    ) -> Result<Self> {
        let body_json = match &fields.body_json {
            Some(path) => Some(read_body_json(path).await?),
            None => None,
        };
        let mut plan = MediaPlan::default();
        let images = match &markdown {
            Some(source) => plan.add_markdown(&source.text, &source.base, &source.label).await,
            None => MarkdownImages::default(),
        };
        let cover = match &fields.cover_file {
            Some(path) => {
                plan.add_file(path, "--cover-file".to_owned(), Some(MediaKind::Image)).await
            }
            None => None,
        };
        plan.check()?;
        Ok(Self { markdown, body_json, images, cover, plan })
    }

    /// What the markers of the Markdown body need from the server or the publish result.
    pub(super) fn needs(&self) -> MarkerNeeds {
        self.markdown
            .as_ref()
            .map(|source| rich_text::marker_needs(&source.text))
            .unwrap_or_default()
    }

    /// The save that the options ask for, with the asset IDs of `uploaded`.
    pub(super) fn merge(
        &self,
        start: &Start<'_>,
        post: &Post,
        uploaded: &Uploaded,
    ) -> Result<SavePostRequest> {
        let inputs = Inputs {
            markdown: self.markdown.as_ref(),
            body_json: self.body_json.as_deref(),
            media: self.images.media_ids(uploaded),
            cover: self.cover.map(|cover| uploaded.id(cover)),
            lookups: Some(start.lookups),
        };
        draft::apply(post, start.edits.clone(), start.fields, &inputs, start.origin)
    }

    /// The merge with placeholder IDs: it converts the body before anything is uploaded.
    pub(super) fn check(&self, start: &Start<'_>, post: &Post) -> Result<SavePostRequest> {
        self.merge(start, post, &Uploaded::Planned)
    }

    /// The `--dry-run` report; the body only when the command changes it.
    pub(super) fn report(
        &self,
        context: &Context,
        post: &Post,
        planned: &SavePostRequest,
    ) -> Result<()> {
        let document = changed_body(post, planned)?;
        media::dry_run::report(context, &self.plan, document.as_ref())
    }
}

/// The new body of `planned`, when it differs from the body of `post`.
pub(super) fn changed_body(
    post: &Post,
    planned: &SavePostRequest,
) -> Result<Option<serde_json::Value>> {
    let changes_body = planned.body != SavePostRequest::keeping(post).body;
    if changes_body { Ok(Some(rich_text::from_wire(&planned.body)?)) } else { Ok(None) }
}

/// The options of one save and what they resolved to.
pub(super) struct Start<'a> {
    pub(super) edits: Edits,
    pub(super) fields: &'a PostFields,
    pub(super) origin: Origin,
    pub(super) lookups: &'a Lookups,
}

/// The post after a save, and whether the save changed it.
pub(super) struct Saved {
    pub(super) post: Post,
    pub(super) changed: bool,
}

impl Start<'_> {
    /// Saves the draft when the options change it.
    pub(super) async fn save(
        &self,
        context: &Context,
        post: Post,
        prepared: &Prepared,
        uploaded: &Uploaded,
    ) -> Result<Saved> {
        let request = prepared.merge(self, &post, uploaded)?;
        if request == SavePostRequest::keeping(&post) {
            return Ok(Saved { post, changed: false });
        }
        let saved = post::save(context.api(), post.id, &request, post.row_version)
            .await
            .map_err(|error| explain_key_conflict(error, request.key.value.as_deref()))?;
        context.output.status(format!("Saved the draft {}.", saved.id));
        Ok(Saved { post: saved, changed: true })
    }

    /// Saves the draft when the options change it, then publishes it when `--publish` asks.
    pub(super) async fn run(
        &self,
        context: &Context,
        post: Post,
        prepared: &Prepared,
        uploaded: &Uploaded,
    ) -> Result<Post> {
        let mut current = self.save(context, post, prepared, uploaded).await?.post;
        if self.fields.publish {
            current = post::publish(context.api(), current.id).await?;
            context.output.status(format!("Published the post {}.", current.id));
        }
        Ok(current)
    }
}

/// Creates the draft with the title, the community and the key of the save, then runs `start`.
pub(super) async fn create_and_save(
    context: &Context,
    title: &str,
    community: Uuid,
    start: &Start<'_>,
    prepared: &Prepared,
    uploaded: &Uploaded,
) -> Result<Post> {
    let key = PostKey::new(start.fields.key.clone());
    let created = post::create(context.api(), title, Some(community), &key)
        .await
        .map_err(|error| explain_key_conflict(error, key.value.as_deref()))?;
    context.output.status(format!("Created the draft {}.", created.id));
    start.run(context, created, prepared, uploaded).await
}

/// Reads and checks a rich-text JSON body; returns it as the JSON string of the `body` field.
async fn read_body_json(path: &Path) -> Result<String> {
    let text = tokio::fs::read_to_string(path).await.map_err(|error| {
        CliError::Input(format!("cannot read the body {}: {error}", path.display()))
    })?;
    let document: serde_json::Value = serde_json::from_str(&text).map_err(|error| {
        CliError::Input(format!("the body {} is not JSON: {error}", path.display()))
    })?;
    rich_text::check_post_body(&document).map_err(|error| match error {
        CliError::Input(message) => CliError::Input(format!("{}: {message}", path.display())),
        other => other,
    })?;
    Ok(rich_text::to_wire(&document))
}

/// A stand-in for the draft that `create` makes, for the check before the create call.
pub(super) fn blank_post(title: &str, community: Uuid) -> Post {
    Post {
        id: Uuid::nil(),
        slug: String::new(),
        title: title.to_owned(),
        excerpt: None,
        cover_media_asset_id: None,
        status: PostStatus::Draft,
        access: PostAccess::Public,
        body: String::new(),
        body_schema_version: rich_text::SCHEMA_VERSION,
        creation_id: None,
        variant_id: None,
        package_id: None,
        community_id: Some(community),
        is_promoted: false,
        required_tier_ids: Vec::new(),
        tags: Vec::new(),
        comments_enabled: true,
        send_mail: true,
        collection_id: None,
        published_at: None,
        scheduled_publish_at: None,
        modified_at: None,
        publisher_id: Uuid::nil(),
        row_version: 0,
        key: PostKey::default(),
        media_view_grants: HashMap::new(),
    }
}
