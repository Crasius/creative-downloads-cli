//! The whole publish against a loopback server with a 4-byte chunk size: the draft, the rows, the
//! negotiation, chunk PUTs with one refused grant, the commits with their receipts, the seal and
//! the hand-off. Also the refusals: a version that waits for Publish, a plan limit, and a page
//! draft that fails the publish rules.

mod support;

use std::sync::Arc;

use cdl_core::CliError;
use cdl_publish::draft::DraftIds;
use cdl_publish::{PublishReport, PublishState, RunningPlan, Silent, publish};
use serde_json::{Value, json};
use uuid::Uuid;
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

use support::{
    PACKAGE, PLAN, VARIANT, bodies, client, creation_route, mount_plan, mount_template, options,
    plan_route, sha,
};

/// A plan of another publish that runs on the variant.
const OTHER_PLAN: Uuid = Uuid::from_u128(0x44);

/// `hello world` cuts into three chunks of its own, the two copies of `abcdef` share two chunks,
/// `xy` and `z` share one packed chunk, and `empty` has no chunk.
fn build_folder() -> tempfile::TempDir {
    let folder = tempfile::tempdir().expect("a temporary folder");
    let write = |name: &str, bytes: &[u8]| {
        let path = folder.path().join(name);
        std::fs::create_dir_all(path.parent().expect("a parent folder")).expect("a folder");
        std::fs::write(path, bytes).expect("the fixture is written");
    };
    write("a.txt", b"hello world");
    write("copy1.bin", b"abcdef");
    write("dir/copy2.bin", b"abcdef");
    write("empty", b"");
    write("t1.bin", b"xy");
    write("t2.bin", b"z");
    folder
}

fn problem(status: u16, body: &Value) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_raw(body.to_string(), "application/problem+json")
}

/// The first PUT meets an expired grant, so the tool asks for a fresh one. The first progress
/// read meets the hand-off at work, so the tool waits and reads no drafts (none are mounted).
async fn mount_first_answers(server: &MockServer) {
    Mock::given(method("PUT"))
        .and(path_regex("^/gate/"))
        .respond_with(ResponseTemplate::new(403))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{}/progress", plan_route())))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "planId": PLAN, "handoffState": "HandingOff", "failedFiles": [],
            "rows": [{
                "downloadId": DraftIds::new(PLAN).row(0), "sealed": true,
                "expectedFileCount": 6, "readyFiles": 6
            }]
        })))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(server)
        .await;
}

#[tokio::test]
async fn publishes_a_build_end_to_end() {
    let server = MockServer::start().await;
    mount_template(&server, json!([])).await;
    mount_first_answers(&server).await;
    mount_plan(&server, vec![sha(b"rld")], 3).await;
    let build = build_folder();
    let state = tempfile::tempdir().unwrap();

    let report =
        publish(client(&server), options(build.path(), state.path(), false), Arc::new(Silent))
            .await
            .unwrap();

    let PublishReport::Published(outcome) = report else { panic!("expected a published version") };
    assert_eq!(outcome.state, PublishState::HandedOff);
    assert_eq!((outcome.package_id, outcome.version), (Some(PACKAGE), Some(3)));
    assert_eq!(outcome.files, 6);
    assert_eq!(outcome.total_bytes, 26);
    assert_eq!(outcome.uploaded_bytes, 4 + 4 + 4 + 2 + 3);
    assert_eq!(outcome.carried_over_bytes, 3, "the server holds the chunk 'rld'");
    assert_eq!(outcome.deduplicated_bytes, 6);

    let open = &bodies(&server, "POST", "/package-plans").await[0];
    assert_eq!(open["variantId"], json!(VARIANT));
    assert_eq!(open["publishOnCompletion"], true);
    assert_eq!(open["downloadSelection"], "one");

    assert_rows_and_seal(&server).await;
    assert_commits(&server).await;

    let requests = server.received_requests().await.unwrap();
    let puts: Vec<_> =
        requests.iter().filter(|request| request.url.path().starts_with("/gate/")).collect();
    assert_eq!(puts.len(), 5 + 1, "five chunks plus one PUT again after the refused grant");
    assert!(puts.iter().all(|put| put.headers.get("upload-grant").is_some()));
    assert_eq!(std::fs::read_dir(state.path()).unwrap().count(), 0, "the record is removed");
}

/// The first write of the row names its totals; the seal repeats it as an update only.
async fn assert_rows_and_seal(server: &MockServer) {
    let row = DraftIds::new(PLAN).row(0);
    let rows = bodies(server, "PUT", &format!("/downloads/{row}")).await;
    assert_eq!(rows.len(), 2, "the first write and the seal");
    assert_eq!(rows[0]["sealed"], false);
    assert_eq!(rows[0]["kind"], "Folder");
    assert_eq!(rows[0]["role"], "Download");
    assert_eq!(rows[0]["expectedFileCount"], 6);
    assert_eq!(rows[0]["expectedBytes"], 26);
    assert_eq!(rows[0]["largestFileBytes"], 11);
    assert_eq!(rows[1]["sealed"], true);
    let requests = server.received_requests().await.expect("the server records requests");
    let if_match: Vec<Option<&str>> = requests
        .iter()
        .filter(|request| request.url.path().ends_with(&format!("/downloads/{row}")))
        .map(|request| request.headers.get("if-match").and_then(|value| value.to_str().ok()))
        .collect();
    assert_eq!(if_match, [None, Some("*")], "the seal is an update only");
}

/// The empty file commits alone first. The wave names every chunk, and each sent chunk has its
/// receipt.
async fn assert_commits(server: &MockServer) {
    let commits = bodies(server, "POST", &format!("{}/files", plan_route())).await;
    assert_eq!(commits.len(), 2);
    assert_eq!(commits[0]["files"][0]["path"], "empty");
    assert_eq!(commits[0]["files"][0]["extents"], json!([]));
    let files = commits[1]["files"].as_array().expect("a JSON list");
    let paths: Vec<&str> =
        files.iter().map(|file| file["path"].as_str().expect("a JSON text")).collect();
    assert_eq!(paths, ["a.txt", "copy1.bin", "dir/copy2.bin", "t1.bin", "t2.bin"]);
    let chunks_of_a: Vec<&str> = files[0]["extents"]
        .as_array()
        .expect("a JSON list")
        .iter()
        .map(|extent| extent["chunkSha256"].as_str().expect("a JSON text"))
        .collect();
    assert_eq!(chunks_of_a, [sha(b"hell"), sha(b"o wo"), sha(b"rld")]);
    assert_eq!(files[1]["extents"], files[2]["extents"], "equal bytes share their chunks");
    assert_eq!(
        files[4]["extents"],
        json!([{
            "chunkSha256": sha(b"xyz"), "chunkOffset": 2, "length": 1, "sliceSha256": sha(b"z")
        }])
    );
    let mut receipts: Vec<&str> = commits[1]["receipts"]
        .as_array()
        .expect("a JSON list")
        .iter()
        .map(|receipt| receipt["chunkSha256"].as_str().expect("a JSON text"))
        .collect();
    receipts.sort_unstable();
    let mut sent = [sha(b"hell"), sha(b"o wo"), sha(b"abcd"), sha(b"ef"), sha(b"xyz")];
    sent.sort_unstable();
    assert_eq!(receipts, sent, "every sent chunk has its receipt, the known one none");
}

#[tokio::test]
async fn keeps_a_version_that_waits_for_publish_and_says_so() {
    let server = MockServer::start().await;
    mount_template(&server, json!([])).await;
    Mock::given(method("POST"))
        .and(path(format!("{}/package-plans", creation_route())))
        .respond_with(problem(
            409,
            &json!({
                "title": "A plan is running", "status": 409,
                "detail": "Another upload runs on this variant.",
                "packagePlanFailureReason": "already-running", "packagePlanId": OTHER_PLAN
            }),
        ))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{}/drafts", creation_route())))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "variantId": VARIANT, "version": 4, "planId": OTHER_PLAN, "state": "uploaded",
            "publishOnCompletion": false, "nothingChanged": false
        }])))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{}/package-plans/{OTHER_PLAN}/cancel", creation_route())))
        .respond_with(ResponseTemplate::new(204))
        .expect(0)
        .mount(&server)
        .await;
    let build = build_folder();
    let state = tempfile::tempdir().unwrap();
    let options = cdl_publish::PublishOptions {
        running_plan: RunningPlan::Cancel,
        ..options(build.path(), state.path(), false)
    };

    let error = publish(client(&server), options, Arc::new(Silent)).await.unwrap_err();

    assert_eq!(error.exit_code(), 6);
    let CliError::Api(failure) = error else { panic!("expected an API refusal") };
    assert_eq!(failure.reason.as_deref(), Some("already-running"));
    assert!(
        failure.detail.starts_with("Version 4 of this variant waits for Publish."),
        "{}",
        failure.detail
    );
}

#[tokio::test]
async fn names_the_file_that_a_plan_limit_refuses_and_cancels_the_plan() {
    let server = MockServer::start().await;
    mount_template(&server, json!([])).await;
    Mock::given(method("POST"))
        .and(path(format!("{}/package-plans", creation_route())))
        .respond_with(
            ResponseTemplate::new(201).set_body_json(json!({ "planId": PLAN, "chunkSize": 4 })),
        )
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path_regex(format!("^{}/downloads/", plan_route())))
        .respond_with(problem(
            402,
            &json!({
                "title": "File exceeds your plan limit", "status": 402,
                "detail": "This file is larger than your current plan allows.",
                "planLimitReason": "max-file-size", "limitBytes": 8, "fileSizeBytes": 11
            }),
        ))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{}/cancel", plan_route())))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let build = build_folder();
    let state = tempfile::tempdir().unwrap();

    let error =
        publish(client(&server), options(build.path(), state.path(), false), Arc::new(Silent))
            .await
            .unwrap_err();

    assert_eq!(error.exit_code(), 7);
    let text = error.to_string();
    assert!(
        text.contains("'a.txt' in 'Game' has 11 bytes, and your plan takes files of up to 8 bytes"),
        "{text}"
    );
    assert!(text.ends_with("[max-file-size]"), "{text}");
    assert!(bodies(&server, "POST", "/chunks").await.is_empty(), "no byte moves");
    assert_eq!(std::fs::read_dir(state.path()).unwrap().count(), 0, "the record is removed");
}

#[tokio::test]
async fn cancels_a_draft_with_the_files_of_the_live_version() {
    let server = MockServer::start().await;
    mount_template(&server, json!([])).await;
    let row = DraftIds::new(PLAN).row(0);
    Mock::given(method("GET"))
        .and(path(format!("{}/progress", plan_route())))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "planId": PLAN, "handoffState": "Collecting", "failedFiles": [],
            "rows": [{ "downloadId": row, "sealed": true, "expectedFileCount": 6, "readyFiles": 6 }]
        })))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{}/drafts", creation_route())))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "variantId": VARIANT, "version": 4, "planId": PLAN, "state": "uploaded",
            "publishOnCompletion": false, "nothingChanged": true
        }])))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{}/cancel", plan_route())))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    mount_plan(&server, Vec::new(), 3).await;
    let build = build_folder();
    let state = tempfile::tempdir().unwrap();

    let report =
        publish(client(&server), options(build.path(), state.path(), false), Arc::new(Silent))
            .await
            .unwrap();

    let PublishReport::Published(outcome) = report else { panic!("expected a result") };
    assert_eq!(outcome.state, PublishState::Unchanged);
    assert_eq!((outcome.package_id, outcome.version), (Some(PACKAGE), Some(3)));
    let json = serde_json::to_value(&outcome).unwrap();
    assert_eq!(json["state"], "unchanged");
}

#[tokio::test]
async fn refuses_a_version_whose_page_draft_fails_the_publish_rules() {
    let server = MockServer::start().await;
    mount_template(&server, json!([])).await;
    let row = DraftIds::new(PLAN).row(0);
    Mock::given(method("GET"))
        .and(path(format!("{}/progress", plan_route())))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "planId": PLAN, "handoffState": "Collecting", "failedFiles": [],
            "rows": [{ "downloadId": row, "sealed": true, "expectedFileCount": 6, "readyFiles": 6 }]
        })))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{}/drafts", creation_route())))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "variantId": VARIANT, "version": 4, "planId": PLAN, "state": "uploaded",
            "publishOnCompletion": false, "nothingChanged": false, "pageNotReady": true
        }])))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{}/cancel", plan_route())))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    mount_plan(&server, Vec::new(), 3).await;
    let build = build_folder();
    let state = tempfile::tempdir().unwrap();

    let error =
        publish(client(&server), options(build.path(), state.path(), false), Arc::new(Silent))
            .await
            .unwrap_err();

    assert_eq!(error.exit_code(), 6);
    let CliError::Api(failure) = error else { panic!("expected an API refusal") };
    assert_eq!(failure.reason.as_deref(), Some("page-not-ready"));
    assert!(failure.detail.starts_with("The page has changes that fail the publish rules"));
    assert_eq!(std::fs::read_dir(state.path()).unwrap().count(), 0, "the record is removed");
}

#[tokio::test]
async fn a_dry_run_writes_nothing() {
    let server = MockServer::start().await;
    mount_template(&server, json!([])).await;
    let build = build_folder();
    let state = tempfile::tempdir().unwrap();

    let report =
        publish(client(&server), options(build.path(), state.path(), true), Arc::new(Silent))
            .await
            .unwrap();

    let PublishReport::DryRun(draft) = report else { panic!("expected a dry run") };
    assert_eq!(draft.contents, 4);
    assert_eq!(draft.upload_bytes, 11 + 6 + 2 + 1);
    assert_eq!(draft.deduplicated_bytes, 6);
    let requests = server.received_requests().await.unwrap();
    assert!(requests.iter().all(|request| request.method.as_str() == "GET"));
}
