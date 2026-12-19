//! The media commands end to end: the parsed command line runs against a loopback gateway, and
//! the tests read the requests that reached it. They check the order (every upload before the
//! save), the wire shapes (multipart field `file`, JSON Patch with `If-Match`, the body nodes) and
//! that a refused input sends nothing.

use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

use clap::Parser as _;
use serde_json::{Value, json};
use uuid::Uuid;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use cdl_core::Result;

use crate::cli::{Cli, Command};
use crate::context::Context;

mod pages;
mod post;

pub(super) const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDRpng-bytes";
pub(super) const GIF: &[u8] = b"GIF89a\x01\0\x01\0\x80\0gif-bytes";
pub(super) const MP4: &[u8] = b"\0\0\0\x18ftypisom\0\0\x02\0isomavc1mp4-bytes";
pub(super) const POST: &str = "00000000-0000-0000-0000-00000000000a";
pub(super) const COMMUNITY: &str = "00000000-0000-0000-0000-00000000000c";
pub(super) const PUBLISHER: &str = "00000000-0000-0000-0000-0000000000f0";

/// Answers each upload with the next asset ID: ...0001, ...0002 and so on.
struct NumberedAssets(AtomicU32);

impl Respond for NumberedAssets {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let number = self.0.fetch_add(1, Ordering::SeqCst) + 1;
        ResponseTemplate::new(200).set_body_json(json!({ "assetId": asset(number) }))
    }
}

pub(super) fn asset(number: u32) -> String {
    Uuid::from_u128(u128::from(number)).to_string()
}

pub(super) async fn gateway() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/content/v1/media"))
        .respond_with(NumberedAssets(AtomicU32::new(0)))
        .mount(&server)
        .await;
    server
}

pub(super) async fn run(server: &MockServer, arguments: &[&str]) -> Result<()> {
    let cli = Cli::try_parse_from(std::iter::once("cdl").chain(arguments.iter().copied()))
        .unwrap_or_else(|error| panic!("{error}"));
    let context = Context::for_gateway(&server.uri());
    match cli.command {
        Command::Media(command) => super::media::run(command, &context).await,
        Command::Post(command) => super::post::run(command, &context).await,
        Command::Community(command) => super::community::run(command, &context).await,
        Command::Publisher(command) => super::publisher::run(command, &context).await,
        other => panic!("not a media command: {other:?}"),
    }
}

pub(super) fn write(folder: &Path, name: &str, bytes: &[u8]) -> String {
    let file = folder.join(name);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, bytes).unwrap();
    file.display().to_string()
}

/// The requests that reached the gateway, as `METHOD /path`.
pub(super) async fn calls(server: &MockServer) -> Vec<String> {
    let requests = server.received_requests().await.unwrap();
    requests.iter().map(|request| format!("{} {}", request.method, request.url.path())).collect()
}

pub(super) async fn request_body(server: &MockServer, call: &str) -> Value {
    let requests = server.received_requests().await.unwrap();
    let request = requests
        .iter()
        .find(|request| format!("{} {}", request.method, request.url.path()) == call)
        .unwrap_or_else(|| panic!("no {call}"));
    serde_json::from_slice(&request.body).unwrap()
}

pub(super) fn post_json(row_version: u32, body: &str) -> Value {
    json!({
        "id": POST, "slug": "devlog", "title": "Devlog", "status": "Draft", "access": "Public",
        "body": body, "bodySchemaVersion": 1, "communityId": COMMUNITY, "isPromoted": false,
        "publisherId": PUBLISHER, "rowVersion": row_version
    })
}

pub(super) fn community_json(row_version: u32) -> Value {
    json!({
        "id": COMMUNITY, "slug": "keep", "title": "Lantern Keep", "about": "",
        "thumbnailMediaAssetId": asset(90), "coverMediaAssetId": null,
        "galleries": [{ "id": asset(70), "title": "Screenshots", "isMain": true,
                        "imageMediaAssetIds": [asset(71), asset(72)], "sortOrder": 0 }],
        "sortOrder": 0, "creationIds": [], "createdAt": "2026-10-01T12:00:00Z",
        "publisherSlug": "me", "publisherId": PUBLISHER, "rowVersion": row_version
    })
}

/// `GET communities/{id}`, which a command reads for the publisher that holds the uploads.
pub(super) async fn mount_community_read(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path(format!("/creators/v1/communities/{COMMUNITY}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(community_json(5)))
        .mount(server)
        .await;
}

/// The `publisherId` form field of each upload that reached the gateway, in order.
pub(super) async fn upload_publishers(server: &MockServer) -> Vec<Option<String>> {
    let requests = server.received_requests().await.unwrap();
    requests
        .iter()
        .filter(|request| request.url.path() == "/content/v1/media")
        .map(|request| {
            let body = String::from_utf8_lossy(&request.body);
            let (_, after) = body.split_once("name=\"publisherId\"\r\n\r\n")?;
            after.split_once("\r\n").map(|(value, _)| value.to_owned())
        })
        .collect()
}

pub(super) async fn mount_post_create(server: &MockServer) {
    mount_community_read(server).await;
    Mock::given(method("POST"))
        .and(path("/creators/v1/posts"))
        .respond_with(ResponseTemplate::new(200).set_body_json(post_json(1, "")))
        .mount(server)
        .await;
    Mock::given(method("PUT"))
        .and(path(format!("/creators/v1/posts/{POST}")))
        .and(header("if-match", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(post_json(2, "")))
        .mount(server)
        .await;
}
