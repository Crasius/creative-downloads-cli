//! The server fails `big.bin` after its step commits, so it refuses the rest of the file as an
//! invalid extent. Only that file drops out, the rest of the request goes again, and the repair
//! sends the file again from its start. Any other invalid extent stops the publish.

use std::sync::Arc;

use cdl_publish::draft::DraftIds;
use cdl_publish::{PublishOptions, PublishReport, Silent, Wait, publish};
use serde_json::{Value, json};
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::fixture::{
    CHUNKS, HOLD, SIZE, StatusLines, big_build, chunks, commits_route, digests_of,
    file_states_route, hold_put,
};
use crate::support::{PLAN, bodies, client, mount_plan, mount_template, options, plan_route, sha};

/// A file beside `big.bin` that goes into a shared chunk, so only the commit at the end of the
/// wave names it.
const SMALL: &[u8] = b"abc";

fn two_files() -> tempfile::TempDir {
    let folder = big_build();
    std::fs::write(folder.path().join("small.txt"), SMALL).expect("the fixture is written");
    folder
}

fn names(request: &Value, file_path: &str) -> bool {
    request["files"].as_array().expect("a file list").iter().any(|file| file["path"] == file_path)
}

/// The server refuses the first commit that names `small.txt` (the end of the wave, with the
/// rest of `big.bin`) as an invalid extent, and its file states hold `big.bin` in `big_state`.
async fn mount_refused_rest(server: &MockServer, big_state: &str) {
    let problem = json!({
        "title": "Invalid file extent",
        "status": 400,
        "detail": "File names a chunk part that does not continue its parts.",
        "packagePlanFailureReason": "invalid-extent"
    });
    Mock::given(method("POST"))
        .and(path(commits_route()))
        .and(body_string_contains("small.txt"))
        .respond_with(
            ResponseTemplate::new(400)
                .set_body_raw(problem.to_string().into_bytes(), "application/problem+json"),
        )
        .up_to_n_times(1)
        .with_priority(1)
        .mount(server)
        .await;
    let failure = (big_state == "failed").then_some("FileChanged");
    Mock::given(method("GET"))
        .and(path(file_states_route()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "files": [{
                "fileId": DraftIds::new(PLAN).file(0), "path": "big.bin", "size": SIZE,
                "state": big_state, "extentCount": 16, "failureReason": failure
            }],
            "next": null
        })))
        .mount(server)
        .await;
}

/// The first read of the plan names `big.bin` as failed; the reads after it find no failure.
async fn mount_failed_big(server: &MockServer) {
    let ids = DraftIds::new(PLAN);
    Mock::given(method("GET"))
        .and(path(format!("{}/progress", plan_route())))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "planId": PLAN, "handoffState": "Collecting",
            "rows": [{
                "downloadId": ids.row(0), "sealed": true, "expectedFileCount": 2, "readyFiles": 1
            }],
            "failedFiles": [{
                "fileId": ids.file(0), "path": "big.bin", "failureReason": "FileChanged"
            }]
        })))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(server)
        .await;
}

/// Publishes `big.bin` and `small.txt` while the server fails `big.bin` after its steps.
/// Answers the commit requests and the status lines.
async fn publish_with_failed_big(wait: Wait) -> (Vec<Value>, Vec<String>) {
    let server = MockServer::start().await;
    mount_template(&server, json!([])).await;
    hold_put(&server, &chunks()[CHUNKS - 1], HOLD).await;
    mount_refused_rest(&server, "failed").await;
    mount_failed_big(&server).await;
    mount_plan(&server, Vec::new(), 3).await;
    let build = two_files();
    let state = tempfile::tempdir().expect("a temporary folder");
    let lines = Arc::new(StatusLines::default());
    let options = PublishOptions { wait, ..options(build.path(), state.path(), false) };

    let report = publish(client(&server), options, Arc::<StatusLines>::clone(&lines))
        .await
        .expect("the publish ends");

    assert!(matches!(report, PublishReport::Published(_)));
    (bodies(&server, "POST", &commits_route()).await, lines.lines())
}

/// The refused request names `small.txt` and a continuation of `big.bin`. The next request
/// names `small.txt` alone, with its receipt only. The next commit of `big.bin` starts at 0.
fn assert_dropped_and_sent_again(requests: &[Value], lines: &[String]) {
    let refused = requests
        .iter()
        .position(|request| names(request, "small.txt"))
        .expect("the commit at the end of the wave");
    let files = requests[refused]["files"].as_array().expect("a file list");
    let rest = files.iter().find(|file| file["path"] == "big.bin").expect("the rest of big.bin");
    assert_eq!(rest["fileId"], json!(DraftIds::new(PLAN).file(0)));
    let first_ordinal = rest["firstOrdinal"].as_u64().expect("an ordinal");
    assert!(first_ordinal > 0, "the rest continues big.bin");
    let resent = &requests[refused + 1];
    assert_eq!(resent["files"].as_array().expect("a file list").len(), 1, "{resent}");
    assert_eq!(resent["files"][0]["path"], "small.txt");
    assert_eq!(digests_of(&resent["receipts"]), [sha(SMALL)]);
    let repair = requests[refused + 2..]
        .iter()
        .find(|request| names(request, "big.bin"))
        .expect("big.bin is sent again");
    assert_eq!(repair["files"][0]["firstOrdinal"], 0);
    assert_eq!(digests_of(&repair["files"][0]["extents"])[0], chunks()[0]);
    let said = lines.iter().any(|line| line.contains("'big.bin' (FileChanged)"));
    assert!(said, "a status line names the file and the reason of the server: {lines:?}");
}

#[tokio::test]
async fn drops_a_file_that_the_server_failed_after_a_step_and_the_watch_sends_it_again() {
    let (requests, lines) = publish_with_failed_big(Wait::ForPackage).await;

    assert_dropped_and_sent_again(&requests, &lines);
}

#[tokio::test]
async fn a_run_that_does_not_wait_sends_the_dropped_file_again_before_it_returns() {
    let (requests, lines) = publish_with_failed_big(Wait::ForUploads).await;

    assert_dropped_and_sent_again(&requests, &lines);
}

#[tokio::test]
async fn another_invalid_extent_stops_the_publish_with_exit_code_7() {
    let server = MockServer::start().await;
    mount_template(&server, json!([])).await;
    hold_put(&server, &chunks()[CHUNKS - 1], HOLD).await;
    mount_refused_rest(&server, "committed").await;
    Mock::given(method("POST"))
        .and(path(format!("{}/cancel", plan_route())))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    mount_plan(&server, Vec::new(), 3).await;
    let build = two_files();
    let state = tempfile::tempdir().unwrap();

    let error =
        publish(client(&server), options(build.path(), state.path(), false), Arc::new(Silent))
            .await
            .unwrap_err();

    assert_eq!(error.exit_code(), 7, "{error}");
    assert!(error.to_string().contains("invalid-extent"), "{error}");
    let requests = bodies(&server, "POST", &commits_route()).await;
    let last = requests.last().expect("a commit");
    let is_refused_rest = names(last, "small.txt") && names(last, "big.bin");
    assert!(is_refused_rest, "no commit follows the refusal");
    let received = server.received_requests().await.unwrap();
    let read_states = received.iter().any(|request| request.url.path() == file_states_route());
    assert!(read_states, "the refusal reads the file states of the row");
}
