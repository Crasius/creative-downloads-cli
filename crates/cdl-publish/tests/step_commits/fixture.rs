//! The large file of the step commit tests, and the server parts that hold, log or refuse its
//! requests.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cdl_publish::draft::DraftIds;
use cdl_publish::transfer::front::STEP_COMMIT_EXTENTS;
use cdl_publish::{Progress, Stage};
use serde_json::{Value, json};
use tokio::sync::Notify;
use wiremock::matchers::{header, method, path, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use crate::support::{PLAN, plan_route, sha};

/// `big.bin` has 147 bytes: 36 chunks of 4 bytes and a tail chunk of 3.
pub const SIZE: u8 = 147;
pub const CHUNKS: usize = 37;

/// How long the server holds the PUT of one chunk in a run that waits for it.
pub const HOLD: Duration = Duration::from_secs(2);

/// How long the server holds the PUT of one chunk in a run that ends before it.
pub const LONG_HOLD: Duration = Duration::from_secs(30);

/// Every 4-byte chunk of `big.bin` differs from the others.
fn big_bytes() -> Vec<u8> {
    (0..SIZE).collect()
}

pub fn big_build() -> tempfile::TempDir {
    let folder = tempfile::tempdir().expect("a temporary folder");
    std::fs::write(folder.path().join("big.bin"), big_bytes()).expect("the fixture is written");
    folder
}

/// The digest of each chunk of `big.bin`, in file order.
pub fn chunks() -> Vec<String> {
    big_bytes().chunks(4).map(sha).collect()
}

pub fn commits_route() -> String {
    format!("{}/files", plan_route())
}

/// The route of the file states of the one row of the build.
pub fn file_states_route() -> String {
    format!("{}/downloads/{}/files", plan_route(), DraftIds::new(PLAN).row(0))
}

/// Answers the PUT of one chunk after `delay`, and notes when it arrived.
struct HeldPut {
    receipt: String,
    delay: Duration,
    arrived: Arc<Mutex<Option<Instant>>>,
}

impl Respond for HeldPut {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        *self.arrived.lock().expect("an unpoisoned lock") = Some(Instant::now());
        ResponseTemplate::new(200)
            .set_body_json(json!({ "receipt": self.receipt }))
            .set_delay(self.delay)
    }
}

/// Holds the PUT of the chunk with this digest for `delay`. Answers when the PUT arrived.
pub async fn hold_put(
    server: &MockServer,
    digest: &str,
    delay: Duration,
) -> Arc<Mutex<Option<Instant>>> {
    let arrived = Arc::new(Mutex::new(None));
    Mock::given(method("PUT"))
        .and(path_regex("^/gate/"))
        .and(header("upload-grant", format!("grant-{digest}")))
        .respond_with(HeldPut {
            receipt: format!("receipt-grant-{digest}"),
            delay,
            arrived: Arc::clone(&arrived),
        })
        .with_priority(1)
        .mount(server)
        .await;
    arrived
}

/// When each commit request arrived; `first` wakes at the first one.
#[derive(Clone, Default)]
pub struct Commits {
    pub arrivals: Arc<Mutex<Vec<Instant>>>,
    pub first: Arc<Notify>,
}

/// Answers each committed file with one state, as `failed` with `ChunkMissing`.
struct CommitLog {
    state: &'static str,
    commits: Commits,
}

impl Respond for CommitLog {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        self.commits.arrivals.lock().expect("an unpoisoned lock").push(Instant::now());
        self.commits.first.notify_one();
        let body: Value = serde_json::from_slice(&request.body).expect("a JSON body");
        let failure = (self.state == "failed").then_some("ChunkMissing");
        let files: Vec<Value> = body["files"]
            .as_array()
            .expect("a file list")
            .iter()
            .map(|file| {
                json!({ "fileId": file["fileId"], "state": self.state, "failureReason": failure })
            })
            .collect();
        ResponseTemplate::new(200).set_body_json(json!({ "files": files }))
    }
}

pub async fn log_commits(server: &MockServer, state: &'static str) -> Commits {
    let commits = Commits::default();
    Mock::given(method("POST"))
        .and(path(commits_route()))
        .respond_with(CommitLog { state, commits: commits.clone() })
        .with_priority(1)
        .mount(server)
        .await;
    commits
}

/// The plan that the record names collects, its row is open, and the server holds `held`
/// extents of `big.bin`.
pub async fn mount_continued_plan(server: &MockServer, held: usize) {
    let ids = DraftIds::new(PLAN);
    Mock::given(method("GET"))
        .and(path(format!("{}/progress", plan_route())))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "planId": PLAN, "handoffState": "Collecting", "failedFiles": [],
            "rows": [{
                "downloadId": ids.row(0), "sealed": false, "expectedFileCount": 1, "readyFiles": 0
            }]
        })))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(file_states_route()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "files": [{
                "fileId": ids.file(0), "size": SIZE, "state": "committed", "extentCount": held
            }],
            "next": null
        })))
        .mount(server)
        .await;
}

/// The grants of the chunk PUTs, in the order they arrived.
pub async fn put_grants(server: &MockServer) -> Vec<String> {
    let requests = server.received_requests().await.expect("the server records requests");
    requests
        .iter()
        .filter(|request| request.url.path().starts_with("/gate/"))
        .filter_map(|request| request.headers.get("upload-grant")?.to_str().ok())
        .map(str::to_owned)
        .collect()
}

pub fn digests_of(list: &Value) -> Vec<&str> {
    list.as_array()
        .expect("a JSON list")
        .iter()
        .map(|item| item["chunkSha256"].as_str().expect("a JSON text"))
        .collect()
}

/// The commits of `big.bin` go from `from` to its last extent: each first ordinal is the end of
/// the commit before, no extent repeats, each step holds at least 16 extents, and each commit
/// carries the receipts of exactly the chunks it names.
pub fn assert_follow_each_other(commits: &[Value], from: usize) {
    let chunks = chunks();
    let mut next = from;
    for (index, commit) in commits.iter().enumerate() {
        let files = commit["files"].as_array().expect("a file list");
        assert_eq!(files.len(), 1, "commit {index} names big.bin alone");
        assert_eq!(files[0]["firstOrdinal"], json!(next), "commit {index} goes on at {next}");
        let extents = digests_of(&files[0]["extents"]);
        let end = next + extents.len();
        assert_eq!(extents, &chunks[next..end], "commit {index}");
        let is_last = index + 1 == commits.len();
        assert!(is_last || extents.len() >= STEP_COMMIT_EXTENTS, "commit {index} is too short");
        let mut receipts = digests_of(&commit["receipts"]);
        receipts.sort_unstable();
        let mut named = extents;
        named.sort_unstable();
        assert_eq!(receipts, named, "commit {index} carries the receipt of each chunk it names");
        next = end;
    }
    assert_eq!(next, CHUNKS, "the commits end at the last extent");
}

/// Keeps the status lines of a publish.
#[derive(Debug, Default)]
pub struct StatusLines(Mutex<Vec<String>>);

impl StatusLines {
    pub fn lines(&self) -> Vec<String> {
        self.0.lock().expect("an unpoisoned lock").clone()
    }
}

impl Progress for StatusLines {
    fn start(&self, _stage: Stage, _total_bytes: u64) {}
    fn advance(&self, _bytes: u64) {}
    fn finish(&self) {}
    fn status(&self, message: &str) {
        self.0.lock().expect("an unpoisoned lock").push(message.to_owned());
    }
}
