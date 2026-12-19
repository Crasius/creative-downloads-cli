//! The step commits of one large file against a loopback server with a 4-byte chunk size: the
//! front part commits while the later chunks send, the commits of the file follow each other
//! without a repeat, a lost answer sends the same request again, a failed step ends the file, a
//! later run continues at the extent count of the server, and a file that changed between two
//! runs never continues the plan. `failed_continuation` holds the file that the server fails
//! after a step.

#[path = "../support/mod.rs"]
mod support;

mod failed_continuation;
mod fixture;

use std::sync::Arc;

use cdl_publish::transfer::front::STEP_COMMIT_EXTENTS;
use cdl_publish::{PublishOptions, PublishReport, RunningPlan, Silent, publish};
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use fixture::{
    CHUNKS, HOLD, LONG_HOLD, SIZE, assert_follow_each_other, big_build, chunks, commits_route,
    digests_of, hold_put, log_commits, mount_continued_plan, put_grants,
};
use support::{bodies, client, mount_plan, mount_template, options, plan_route, sha};

#[tokio::test]
async fn commits_the_front_part_before_the_put_of_the_last_chunk_ends() {
    let server = MockServer::start().await;
    mount_template(&server, json!([])).await;
    let held = hold_put(&server, &chunks()[CHUNKS - 1], HOLD).await;
    let commits = log_commits(&server, "committed").await;
    mount_plan(&server, Vec::new(), 3).await;
    let build = big_build();
    let state = tempfile::tempdir().unwrap();

    let report =
        publish(client(&server), options(build.path(), state.path(), false), Arc::new(Silent))
            .await
            .unwrap();

    assert!(matches!(report, PublishReport::Published(_)));
    let requests = bodies(&server, "POST", &commits_route()).await;
    assert!(requests.len() >= 2, "a step commit and the commit of the rest");
    assert_follow_each_other(&requests, 0);
    let step_at = commits.arrivals.lock().unwrap()[0];
    let last_put_at = held.lock().unwrap().expect("the last chunk was sent");
    assert!(step_at < last_put_at + HOLD, "the step commit leaves before the last PUT ends");
}

#[tokio::test]
async fn sends_a_step_commit_with_the_same_ordinals_again_when_its_answer_is_lost() {
    let server = MockServer::start().await;
    mount_template(&server, json!([])).await;
    hold_put(&server, &chunks()[CHUNKS - 1], HOLD).await;
    Mock::given(method("POST"))
        .and(path(commits_route()))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    mount_plan(&server, Vec::new(), 3).await;
    let build = big_build();
    let state = tempfile::tempdir().unwrap();

    publish(client(&server), options(build.path(), state.path(), false), Arc::new(Silent))
        .await
        .unwrap();

    let requests = bodies(&server, "POST", &commits_route()).await;
    assert!(requests.len() >= 3, "the lost step, its second send and the rest");
    assert_eq!(requests[0], requests[1], "the second send repeats files, ordinals and receipts");
    assert_eq!(requests[0]["files"][0]["firstOrdinal"], 0);
    assert_follow_each_other(&requests[1..], 0);
}

#[tokio::test]
async fn a_failed_step_commit_ends_the_file_and_cancels_the_plan() {
    let server = MockServer::start().await;
    mount_template(&server, json!([])).await;
    let chunks = chunks();
    // One chunk at a time: the step leaves once chunk 15 is at the gate, while chunk 16 sends.
    hold_put(&server, &chunks[STEP_COMMIT_EXTENTS], LONG_HOLD).await;
    log_commits(&server, "failed").await;
    Mock::given(method("POST"))
        .and(path(format!("{}/cancel", plan_route())))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    mount_plan(&server, Vec::new(), 3).await;
    let build = big_build();
    let state = tempfile::tempdir().unwrap();
    let options = PublishOptions { parallel: 1, ..options(build.path(), state.path(), false) };

    let error = publish(client(&server), options, Arc::new(Silent)).await.unwrap_err();

    assert!(error.to_string().contains("'big.bin' (ChunkMissing)"), "{error}");
    let requests = bodies(&server, "POST", &commits_route()).await;
    assert_eq!(requests.len(), 1, "no commit follows the failed step");
    assert_eq!(requests[0]["files"][0]["firstOrdinal"], 0);
    assert_eq!(digests_of(&requests[0]["files"][0]["extents"]), &chunks[..STEP_COMMIT_EXTENTS]);
    let later: Vec<String> =
        chunks[STEP_COMMIT_EXTENTS + 1..].iter().map(|digest| format!("grant-{digest}")).collect();
    let grants = put_grants(&server).await;
    assert!(grants.iter().all(|grant| !later.contains(grant)), "no PUT starts after the failure");
    assert_eq!(std::fs::read_dir(state.path()).unwrap().count(), 0, "the record is removed");
}

#[tokio::test]
async fn a_later_run_continues_a_partly_committed_file_at_the_extent_count_of_the_server() {
    let server = MockServer::start().await;
    let chunks = chunks();
    let build = big_build();
    let state = tempfile::tempdir().unwrap();

    // The first run ends as a killed CI job does: after its step commit, while the last chunk
    // still sends.
    mount_template(&server, json!([])).await;
    hold_put(&server, &chunks[CHUNKS - 1], LONG_HOLD).await;
    let commits = log_commits(&server, "committed").await;
    mount_plan(&server, Vec::new(), 3).await;
    let first_run =
        publish(client(&server), options(build.path(), state.path(), false), Arc::new(Silent));
    tokio::select! {
        ended = first_run => panic!("the first run ended early (ok: {})", ended.is_ok()),
        () = commits.first.notified() => {}
    }
    assert_eq!(std::fs::read_dir(state.path()).unwrap().count(), 1, "the record precedes the step");
    let step = bodies(&server, "POST", &commits_route()).await.remove(0);
    assert_eq!(step["files"][0]["firstOrdinal"], 0);
    let held = digests_of(&step["files"][0]["extents"]).len();
    assert!(held >= STEP_COMMIT_EXTENTS, "a step of {held} extents");

    server.reset().await;
    mount_template(&server, json!([])).await;
    mount_continued_plan(&server, held).await;
    mount_plan(&server, chunks[..held].to_vec(), 3).await;

    let report =
        publish(client(&server), options(build.path(), state.path(), false), Arc::new(Silent))
            .await
            .unwrap();

    let PublishReport::Published(outcome) = report else { panic!("expected a published version") };
    assert!(outcome.resumed);
    assert!(bodies(&server, "POST", "/package-plans").await.is_empty(), "no new draft");
    assert_follow_each_other(&bodies(&server, "POST", &commits_route()).await, held);
    let grants = put_grants(&server).await;
    let sends_held =
        chunks[..held].iter().any(|digest| grants.contains(&format!("grant-{digest}")));
    assert!(!sends_held, "the chunks of the committed part send no byte");
}

#[tokio::test]
async fn a_file_that_changed_after_a_step_commit_never_continues_the_plan() {
    let server = MockServer::start().await;
    let build = big_build();
    let state = tempfile::tempdir().unwrap();
    mount_template(&server, json!([])).await;
    hold_put(&server, &chunks()[CHUNKS - 1], LONG_HOLD).await;
    let commits = log_commits(&server, "committed").await;
    mount_plan(&server, Vec::new(), 3).await;
    let first_run =
        publish(client(&server), options(build.path(), state.path(), false), Arc::new(Silent));
    tokio::select! {
        ended = first_run => panic!("the first run ended early (ok: {})", ended.is_ok()),
        () = commits.first.notified() => {}
    }
    // The same size with other bytes, so only the digests tell the change.
    let changed: Vec<u8> = (0..SIZE).rev().collect();
    std::fs::write(build.path().join("big.bin"), &changed).unwrap();
    server.reset().await;
    mount_template(&server, json!([])).await;
    mount_continued_plan(&server, STEP_COMMIT_EXTENTS).await;
    mount_plan(&server, Vec::new(), 3).await;

    let refused =
        publish(client(&server), options(build.path(), state.path(), false), Arc::new(Silent))
            .await
            .unwrap_err();

    assert!(refused.to_string().contains("--cancel-running"), "{refused}");
    assert_eq!(refused.exit_code(), 2);
    assert!(bodies(&server, "POST", &commits_route()).await.is_empty(), "the plan does not go on");

    mount_continued_plan(&server, STEP_COMMIT_EXTENTS).await;
    Mock::given(method("POST"))
        .and(path(format!("{}/cancel", plan_route())))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let options = PublishOptions {
        running_plan: RunningPlan::Cancel,
        ..options(build.path(), state.path(), false)
    };

    publish(client(&server), options, Arc::new(Silent)).await.unwrap();

    assert_eq!(bodies(&server, "POST", "/package-plans").await.len(), 1, "a new plan opens");
    let first = bodies(&server, "POST", &commits_route()).await.remove(0);
    assert_eq!(first["files"][0]["firstOrdinal"], 0);
    assert_eq!(digests_of(&first["files"][0]["extents"])[0], sha(&changed[..4]));
}
