//! The publish protocol of the Content service, as far as `cdl publish` walks it: the package
//! template, the draft and its rows, and the plan progress until the hand-off. The negotiation,
//! the upload gate and the file commits are in `upload`.
//!
//! The server keeps one plan. When every row is sealed and holds all its files, the first progress
//! read answers `HandingOff` and the second one `HandedOff`: the recording then shows the wait
//! line of the tool and the new version.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::{Value, json};
use time::OffsetDateTime;
use uuid::Uuid;
use wiremock::Request;

use crate::catalog::PREVIOUS_BUILD;
use crate::fixture::{CHANGED_SINCE_PREVIOUS, CHUNK_SIZE, Mode, PreviousFile};
use crate::gateway::{Answer, Problem, problem, read_body, reply};

const PLAN: Uuid = Uuid::from_u128(0xd70e_4b92_1a6c_4f38_b5e0_3c9f_82a1_6d4b);
/// The package and the build that the recording publishes.
pub const NEW_PACKAGE: Uuid = Uuid::from_u128(0x4c1f_a83e_7b20_4e95_9d6a_f2b8_05c7_e31a);
pub const NEW_BUILD: Uuid = Uuid::from_u128(0x9e64_0d1b_c52a_4387_a1f9_6b3e_d0c8_472f);
pub const NEW_VERSION: u32 = 4;

#[derive(Debug, Default)]
pub struct PublishState {
    plan: Option<Plan>,
    published: Option<Published>,
}

#[derive(Debug)]
pub struct Plan {
    variant: Uuid,
    notes: Option<String>,
    rows: BTreeMap<Uuid, Row>,
    reads: u32,
}

/// One row of the draft and the files that the tool committed to it.
#[derive(Debug)]
struct Row {
    position: usize,
    display_name: String,
    expected_file_count: usize,
    expected_bytes: u64,
    sealed: bool,
    committed: BTreeSet<Uuid>,
    committed_bytes: u64,
}

/// The package that the recording published.
#[derive(Debug, Clone)]
pub struct Published {
    pub variant: Uuid,
    pub build_name: String,
    pub size: u64,
    pub at: OffsetDateTime,
    pub notes: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenRequest {
    variant_id: Uuid,
    notes_document: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RowRequest {
    position: usize,
    display_name: String,
    expected_file_count: usize,
    expected_bytes: u64,
    sealed: bool,
}

impl Plan {
    /// Records one committed file. A repeated commit of a file changes nothing.
    pub fn commit(&mut self, download: Uuid, file: Uuid, size: u64) -> Result<(), Problem> {
        let row = self
            .rows
            .get_mut(&download)
            .ok_or_else(|| problem(409, "The draft has no download with this ID."))?;
        if row.committed.insert(file) {
            row.committed_bytes += size;
        }
        Ok(())
    }

    fn is_complete(&self) -> bool {
        !self.rows.is_empty()
            && self
                .rows
                .values()
                .all(|row| row.sealed && row.committed.len() >= row.expected_file_count)
    }
}

impl PublishState {
    /// The package that the recording published, once the plan is handed off.
    pub fn published(&self) -> Option<&Published> {
        self.published.as_ref()
    }

    pub fn plan(&self, id: &str) -> Option<&Plan> {
        self.plan.as_ref().filter(|_| id == PLAN.to_string())
    }

    pub fn plan_mut(&mut self, id: &str) -> Result<&mut Plan, Problem> {
        self.plan
            .as_mut()
            .filter(|_| id == PLAN.to_string())
            .ok_or_else(|| problem(404, "The plan does not exist."))
    }

    /// `POST creations/{id}/package-plans`.
    pub fn open(&mut self, request: &Request) -> Answer {
        let opened: OpenRequest = read_body(request)?;
        self.plan = Some(Plan {
            variant: opened.variant_id,
            notes: opened.notes_document,
            rows: BTreeMap::new(),
            reads: 0,
        });
        self.published = None;
        reply(201, &json!({ "planId": PLAN, "chunkSize": CHUNK_SIZE, "version": NEW_VERSION }))
    }

    /// `PUT creations/{id}/package-plans/{plan}/downloads/{download}`: creates, replaces or seals
    /// a row.
    pub fn write_row(&mut self, plan: &str, download: &str, request: &Request) -> Answer {
        let written: RowRequest = read_body(request)?;
        let download = Uuid::parse_str(download)
            .map_err(|_| problem(400, "The download ID is not a UUID."))?;
        let current = self.plan_mut(plan)?;
        let row = current.rows.entry(download).or_insert_with(|| Row {
            position: written.position,
            display_name: String::new(),
            expected_file_count: 0,
            expected_bytes: 0,
            sealed: false,
            committed: BTreeSet::new(),
            committed_bytes: 0,
        });
        row.position = written.position;
        row.display_name = written.display_name;
        row.expected_file_count = written.expected_file_count;
        row.expected_bytes = written.expected_bytes;
        row.sealed = written.sealed;
        Ok(wiremock::ResponseTemplate::new(204))
    }

    /// `GET creations/{id}/package-plans/{plan}/progress`.
    pub fn progress(&mut self, plan: &str) -> Answer {
        let current = self.plan_mut(plan)?;
        let complete = current.is_complete();
        if complete {
            current.reads += 1;
        }
        let handed_off = complete && current.reads > 1;
        let rows: Vec<Value> = current
            .rows
            .iter()
            .map(|(id, row)| {
                json!({
                    "downloadId": id,
                    "sealed": row.sealed,
                    "expectedFileCount": row.expected_file_count,
                    "expectedBytes": row.expected_bytes,
                    "committedFiles": row.committed.len(),
                    "committedBytes": row.committed_bytes,
                    "readyFiles": row.committed.len(),
                    "readyBytes": row.committed_bytes,
                    "failedFiles": 0,
                })
            })
            .collect();
        let state = match (complete, handed_off) {
            (_, true) => "HandedOff",
            (true, false) => "HandingOff",
            (false, false) => "Collecting",
        };
        if handed_off && self.published.is_none() {
            self.published = self.plan.as_ref().map(published);
        }
        reply(
            200,
            &json!({ "planId": PLAN, "handoffState": state, "rows": rows, "failedFiles": [] }),
        )
    }

    /// `GET creations/{id}/progress`: the live version of the variant that the recording
    /// published.
    pub fn creation_progress(&self) -> Answer {
        let variants: Vec<Value> = self
            .published
            .iter()
            .map(|published| {
                json!({
                    "variantId": published.variant,
                    "planState": "None",
                    "package": { "id": NEW_PACKAGE, "version": NEW_VERSION },
                })
            })
            .collect();
        reply(200, &json!({ "creationId": crate::catalog::LANTERN_KEEP, "variants": variants }))
    }

    /// `POST creations/{id}/package-plans/{plan}/cancel`.
    pub fn cancel(&mut self) {
        self.plan = None;
    }
}

/// The version that a handed-off plan made: named after its first download.
fn published(plan: &Plan) -> Published {
    Published {
        variant: plan.variant,
        build_name: plan
            .rows
            .values()
            .min_by_key(|row| row.position)
            .map_or_else(|| "build".to_owned(), |row| row.display_name.clone()),
        size: plan.rows.values().map(|row| row.expected_bytes).sum(),
        at: OffsetDateTime::now_utc(),
        notes: plan.notes.clone(),
    }
}

/// `GET creations/{id}/packages/template`: version 3 with its files.
pub fn template(previous: &[PreviousFile]) -> Answer {
    let unchanged = previous.iter().map(|file| {
        json!({
            "path": file.path,
            "size": file.size,
            "chunkIntegritySha256": file.integrity,
            "isExecutable": file.mode == Mode::Executable,
            "canCarryOver": true,
        })
    });
    let changed = CHANGED_SINCE_PREVIOUS.iter().map(|file| {
        json!({
            "path": file.path,
            "size": file.size,
            "chunkIntegritySha256": hex::encode(cdl_publish::identity::sha256(file.path.as_bytes())),
            "isExecutable": file.mode == Mode::Executable,
            "canCarryOver": true,
        })
    });
    let files: Vec<Value> = unchanged.chain(changed).collect();
    reply(
        200,
        &json!({
            "depots": [{
                "id": PREVIOUS_BUILD,
                "displayName": "build",
                "platform": null,
                "architecture": null,
                "role": "Download",
                "files": files,
            }],
            "chunkSize": CHUNK_SIZE,
            "depotCap": 12,
            "layerCap": 12,
            "fileRowCap": 50_000,
            "downloadSelection": "one",
        }),
    )
}
