//! The Content API calls of the publish flow, on the gateway client of `cdl-core`.
//!
//! GET and PUT calls retry inside `cdl-core`. The POST calls here that do the same work twice
//! without harm (a negotiation, a file commit, a cancel) are marked idempotent, so they retry there
//! too. The open of a draft runs once, because a second open would only meet the first plan.

use std::collections::HashMap;

use cdl_core::{ApiClient, ApiFailure, CliError, Result, Service};
use uuid::Uuid;

use crate::wire::{
    CommittedFile, CreationProgress, DownloadRowRequest, FileCommitRequest, FileCommitResponse,
    FileState, FileStatesPage, NegotiationRequest, NegotiationResponse, OpenDraftRequest,
    OpenDraftResponse, PackageTemplate, PlanProgress, PutReceipt, VariantSummary, VersionDraft,
};

/// The `If-Match` value that makes a row write an update only.
const EXISTING_ROW: &str = "*";

/// The problem reason of a refusal while the page is not ready.
const PAGE_NOT_READY: &str = "page-not-ready";

/// The largest page of file states the server returns.
const FILE_STATES_PAGE: &str = "1000";

/// The publish calls of one creation.
#[derive(Debug, Clone)]
pub struct PlanApi {
    client: ApiClient,
    creation: String,
}

impl PlanApi {
    pub fn new(client: ApiClient, creation_id: Uuid) -> Self {
        Self { client, creation: creation_id.to_string() }
    }

    /// The plain HTTP client for the upload gate (no bearer token).
    pub fn raw_http(&self) -> &reqwest::Client {
        self.client.raw_http()
    }

    pub async fn variants(&self) -> Result<Vec<VariantSummary>> {
        self.client
            .get(Service::Content, &["creations", &self.creation, "variants"])
            .send_json()
            .await
    }

    pub async fn template(&self, variant_id: Uuid) -> Result<PackageTemplate> {
        self.client
            .get(Service::Content, &["creations", &self.creation, "packages", "template"])
            .query("variantId", variant_id.to_string())
            .send_json()
            .await
    }

    pub async fn open_draft(&self, request: &OpenDraftRequest) -> Result<OpenDraftResponse> {
        self.client
            .post(Service::Content, &["creations", &self.creation, "package-plans"])
            .json(request)?
            .send_json()
            .await
    }

    /// Creates or replaces a row. `existing` makes the write an update only: the server answers
    /// 409 `unknown-download` when the row is gone.
    pub async fn write_row(
        &self,
        plan_id: Uuid,
        download_id: Uuid,
        row: &DownloadRowRequest,
        existing: bool,
    ) -> Result<()> {
        let plan = plan_id.to_string();
        let download = download_id.to_string();
        let request = self
            .client
            .put(
                Service::Content,
                &["creations", &self.creation, "package-plans", &plan, "downloads", &download],
            )
            .json(row)?;
        let request = if existing { request.if_match(EXISTING_ROW) } else { request };
        request.send_empty().await
    }

    pub async fn negotiate(
        &self,
        plan_id: Uuid,
        request: &NegotiationRequest,
    ) -> Result<NegotiationResponse> {
        let plan = plan_id.to_string();
        self.client
            .post(
                Service::Content,
                &["creations", &self.creation, "package-plans", &plan, "chunks"],
            )
            .idempotent()
            .json(request)?
            .send_json()
            .await
    }

    pub async fn commit(
        &self,
        plan_id: Uuid,
        files: &[CommittedFile],
        receipts: &[PutReceipt],
    ) -> Result<FileCommitResponse> {
        let plan = plan_id.to_string();
        self.client
            .post(Service::Content, &["creations", &self.creation, "package-plans", &plan, "files"])
            .idempotent()
            .json(&FileCommitRequest { files, receipts })?
            .send_json()
            .await
    }

    /// Every page of the file states of a row, by file id.
    pub async fn file_states(
        &self,
        plan_id: Uuid,
        download_id: Uuid,
    ) -> Result<HashMap<Uuid, FileState>> {
        let mut states = HashMap::new();
        let mut after = None;
        loop {
            let page = self.file_states_page(plan_id, download_id, after).await?;
            states.extend(page.files.into_iter().map(|file| (file.file_id, file)));
            match page.next {
                Some(next) => after = Some(next),
                None => return Ok(states),
            }
        }
    }

    /// One page of the file states of a row; `after` is the `next` value of the page before.
    async fn file_states_page(
        &self,
        plan_id: Uuid,
        download_id: Uuid,
        after: Option<Uuid>,
    ) -> Result<FileStatesPage> {
        let plan = plan_id.to_string();
        let download = download_id.to_string();
        self.client
            .get(
                Service::Content,
                &[
                    "creations",
                    &self.creation,
                    "package-plans",
                    &plan,
                    "downloads",
                    &download,
                    "files",
                ],
            )
            .query("limit", FILE_STATES_PAGE)
            .query_opt("after", after.map(|id| id.to_string()))
            .send_json()
            .await
    }

    pub async fn progress(&self, plan_id: Uuid) -> Result<PlanProgress> {
        let plan = plan_id.to_string();
        self.client
            .get(
                Service::Content,
                &["creations", &self.creation, "package-plans", &plan, "progress"],
            )
            .send_json()
            .await
    }

    pub async fn cancel(&self, plan_id: Uuid) -> Result<()> {
        let plan = plan_id.to_string();
        self.client
            .post(
                Service::Content,
                &["creations", &self.creation, "package-plans", &plan, "cancel"],
            )
            .idempotent()
            .send_empty()
            .await
    }

    /// The versions of the creation that are not live yet, at most one for each variant.
    pub async fn drafts(&self) -> Result<Vec<VersionDraft>> {
        self.client
            .get(Service::Content, &["creations", &self.creation, "drafts"])
            .send_json()
            .await
    }

    /// The refusal of a version whose page draft fails the publish rules. It is the same refusal
    /// as the 409 `page-not-ready` of a plan open: exit code 6.
    pub fn page_not_ready(&self) -> CliError {
        CliError::Api(Box::new(ApiFailure {
            status: 409,
            method: "GET".to_owned(),
            path: format!("creations/{}/drafts", self.creation),
            detail: "The page has changes that fail the publish rules (for example an image \
                     without alt text). Fix them in the page editor, then publish again."
                .to_owned(),
            reason: Some(PAGE_NOT_READY.to_owned()),
            extensions: serde_json::Map::new(),
        }))
    }

    /// The plan and the live version of each variant.
    pub async fn creation_progress(&self) -> Result<CreationProgress> {
        self.client
            .get(Service::Content, &["creations", &self.creation, "progress"])
            .send_json()
            .await
    }
}
