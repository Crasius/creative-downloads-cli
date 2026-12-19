//! What every publish test against a loopback server shares: the ids, the client, the options and
//! a server that speaks the upload contract with a chunk size of 4 bytes.

use std::path::Path;
use std::sync::Arc;

use cdl_core::{AccessTokenSource, ApiClient, Result, Secret};
use cdl_publish::{DepotSpec, PublishOptions, RunningPlan, Wait};
use serde_json::{Value, json};
use uuid::Uuid;
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

pub const CREATION: Uuid = Uuid::from_u128(0x11);
pub const VARIANT: Uuid = Uuid::from_u128(0x22);
pub const PLAN: Uuid = Uuid::from_u128(0x33);
pub const PACKAGE: Uuid = Uuid::from_u128(0x88);

struct FixedToken;

#[async_trait::async_trait]
impl AccessTokenSource for FixedToken {
    async fn access_token(&self) -> Result<Secret> {
        Ok(Secret::new("token"))
    }
}

pub fn client(server: &MockServer) -> ApiClient {
    let base = url::Url::parse(&server.uri()).expect("the mock server has a valid URL");
    ApiClient::new(
        base,
        cdl_core::http::build_http_client().expect("an HTTP client"),
        Arc::new(FixedToken),
    )
}

/// One untagged build named `Game`, waiting for the version.
pub fn options(build: &Path, state_dir: &Path, dry_run: bool) -> PublishOptions {
    PublishOptions {
        creation_id: CREATION,
        variant_id: None,
        builds: vec![
            DepotSpec::untagged(build.to_path_buf(), Some("Game".to_owned()))
                .expect("a valid name"),
        ],
        layers: Vec::new(),
        notes_document: None,
        parallel: 4,
        dry_run,
        wait: Wait::ForPackage,
        running_plan: RunningPlan::Keep,
        state_dir: state_dir.to_path_buf(),
    }
}

pub fn creation_route() -> String {
    format!("/content/v1/creations/{CREATION}")
}

pub fn plan_route() -> String {
    format!("{}/package-plans/{PLAN}", creation_route())
}

/// The lowercase hex SHA-256 of the bytes, as the wire names a chunk.
pub fn sha(bytes: &[u8]) -> String {
    hex::encode(cdl_publish::identity::sha256(bytes))
}

/// Mounts the variants and a template with a chunk size of 4 bytes and the given live depots.
pub async fn mount_template(server: &MockServer, depots: Value) {
    Mock::given(method("GET"))
        .and(path(format!("{}/variants", creation_route())))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!([{ "id": VARIANT, "isDefault": true }])),
        )
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{}/packages/template", creation_route())))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "depots": depots, "chunkSize": 4, "depotCap": 12, "layerCap": 12,
            "fileRowCap": 50000, "downloadSelection": "one"
        })))
        .mount(server)
        .await;
}

/// Mounts the open of the draft, the rows, the negotiation, the commit, the gate, a plan that the
/// server hands off at once, and `version` as the live version of the variant afterwards. The
/// server holds no file; it holds the chunks in `known`.
pub async fn mount_plan(server: &MockServer, known: Vec<String>, version: u32) {
    Mock::given(method("POST"))
        .and(path(format!("{}/package-plans", creation_route())))
        .respond_with(
            ResponseTemplate::new(201)
                .set_body_json(json!({ "planId": PLAN, "chunkSize": 4, "version": version })),
        )
        .mount(server)
        .await;
    Mock::given(method("PUT"))
        .and(path_regex(format!("^{}/downloads/[0-9a-f-]+$", plan_route())))
        .respond_with(ResponseTemplate::new(204))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{}/chunks", plan_route())))
        .respond_with(Negotiator { known, gate: server.uri() })
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{}/files", plan_route())))
        .respond_with(Committer)
        .mount(server)
        .await;
    Mock::given(method("PUT"))
        .and(path_regex("^/gate/[ab]/chunk$"))
        .respond_with(Gate)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{}/progress", plan_route())))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "planId": PLAN, "handoffState": "HandedOff", "rows": [], "failedFiles": []
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{}/progress", creation_route())))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "creationId": CREATION,
            "variants": [{ "variantId": VARIANT, "package": { "id": PACKAGE, "version": version } }]
        })))
        .mount(server)
        .await;
}

/// The JSON bodies of the requests with this method whose path ends with `suffix`, in order.
pub async fn bodies(server: &MockServer, verb: &str, suffix: &str) -> Vec<Value> {
    let requests = server.received_requests().await.expect("the server records requests");
    requests
        .iter()
        .filter(|request| request.method.as_str() == verb && request.url.path().ends_with(suffix))
        .map(|request| serde_json::from_slice(&request.body).expect("a JSON body"))
        .collect()
}

/// No file is held. A chunk in `known` is known; every other one gets the grant `grant-<sha>`
/// and the two addresses of the gate.
struct Negotiator {
    known: Vec<String>,
    gate: String,
}

impl Respond for Negotiator {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).expect("a JSON body");
        let files: Vec<Value> = body["files"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|_| json!({ "extents": null }))
            .collect();
        let chunks: Vec<Value> = body["chunks"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|chunk| {
                let sha = chunk["sha256"].as_str().expect("a digest");
                if self.known.iter().any(|known| known == sha) {
                    json!({ "sha256": sha, "answer": "known" })
                } else {
                    json!({ "sha256": sha, "answer": "put", "putGrant": format!("grant-{sha}") })
                }
            })
            .collect();
        let urls = [format!("{}/gate/a/chunk", self.gate), format!("{}/gate/b/chunk", self.gate)];
        ResponseTemplate::new(200)
            .set_body_json(json!({ "chunks": chunks, "files": files, "uploadUrls": urls }))
    }
}

/// Answers every committed file as committed.
struct Committer;

impl Respond for Committer {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).expect("a JSON body");
        let files: Vec<Value> = body["files"]
            .as_array()
            .expect("a file list")
            .iter()
            .map(|file| json!({ "fileId": file["fileId"], "state": "committed" }))
            .collect();
        ResponseTemplate::new(200).set_body_json(json!({ "files": files }))
    }
}

/// Stores a chunk and signs the receipt `receipt-<grant>`.
struct Gate;

impl Respond for Gate {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let grant = request
            .headers
            .get("upload-grant")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        ResponseTemplate::new(200).set_body_json(json!({ "receipt": format!("receipt-{grant}") }))
    }
}
