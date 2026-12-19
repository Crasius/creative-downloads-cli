use std::path::PathBuf;
use std::sync::Arc;

use cdl_core::DepotRole;
use uuid::Uuid;

use super::*;
use crate::identity::sha256;
use crate::platform::{Architecture, DepotKind, DepotSpec, Platform};
use crate::scan::SourceFile;
use crate::wire::{TemplateDepot, TemplateFile};

mod layers;

const CHUNK: u64 = 4;

fn file(path: &str, size: u64) -> SourceFile {
    SourceFile { path: path.to_owned(), absolute: PathBuf::from(path), size, is_executable: false }
}

fn build(name: &str, platform: Option<Platform>, files: Vec<SourceFile>) -> ScannedBuild {
    let architecture = platform.filter(|p| p.takes_architecture()).map(|_| Architecture::X64);
    let spec = DepotSpec {
        name: name.to_owned(),
        source: PathBuf::from(name),
        kind: DepotKind::Download { platform, architecture },
    };
    ScannedBuild { spec, files, single_file: false }
}

fn previous(id: u128, name: &str, platform: Option<Platform>, role: DepotRole) -> TemplateDepot {
    TemplateDepot {
        id: Uuid::from_u128(id),
        display_name: name.to_owned(),
        platform,
        architecture: platform.filter(|p| p.takes_architecture()).map(|_| Architecture::X64),
        files: Vec::new(),
        role,
    }
}

/// Digests of a file whose every chunk holds `seed`.
fn digests_of(seed: &str, size: u64) -> Arc<[ChunkDigest]> {
    crate::identity::chunk_bounds(size, CHUNK).map(|_| sha256(seed.as_bytes())).collect()
}

/// The digests of every file of `builds` that is not empty, each file with bytes of its own.
fn distinct_digests(builds: &[ScannedBuild]) -> Digests {
    let mut digests = Digests::new();
    for (build_index, build) in builds.iter().enumerate() {
        for (file_index, file) in build.files.iter().enumerate().filter(|(_, f)| f.size > 0) {
            let seed = format!("{}/{}", build.spec.name, file.path);
            digests.insert(
                FileRef { build: build_index, file: file_index },
                digests_of(&seed, file.size),
            );
        }
    }
    digests
}

fn template(depots: Vec<TemplateDepot>) -> PackageTemplate {
    PackageTemplate {
        depots,
        chunk_size: CHUNK,
        depot_cap: 12,
        layer_cap: 12,
        file_row_cap: 50_000,
        download_selection: "several".to_owned(),
    }
}

fn inputs<'a>(template: &'a PackageTemplate, digests: &'a Digests) -> DraftInputs<'a> {
    DraftInputs {
        variant_id: Uuid::nil(),
        template,
        chunk_size: CHUNK,
        digests,
        notes_document: None,
    }
}

#[test]
fn groups_identical_bytes_into_one_content_and_keeps_every_file() {
    let builds = [
        build("Windows", Some(Platform::Windows), vec![file("shared.pak", 10), file("win.exe", 5)]),
        build(
            "Linux",
            Some(Platform::Linux),
            vec![file("data/shared.pak", 10), file("empty.txt", 0)],
        ),
    ];
    let mut digests = distinct_digests(&builds);
    digests.insert(FileRef { build: 1, file: 0 }, digests_of("Windows/shared.pak", 10));
    let template = template(Vec::new());
    let draft = Draft::build(&builds, inputs(&template, &digests)).unwrap();

    assert_eq!(draft.contents.len(), 2);
    assert_eq!(draft.contents[0].files, [0, 2]);
    let files: Vec<_> = draft.files.iter().map(|file| (file.row, file.content)).collect();
    assert_eq!(files, [(0, Some(0)), (0, Some(1)), (1, Some(0)), (1, None)]);
    assert_eq!(draft.deduplicated_bytes, 10);
    assert_eq!(draft.total_bytes, 25);
    assert_eq!(
        (draft.rows[0].file_count, draft.rows[0].bytes, draft.rows[0].largest_file_bytes),
        (2, 15, 10)
    );
    assert_eq!(draft.open.download_selection, "several", "the new version keeps the selection");
    assert!(draft.open.publish_on_completion);
}

#[test]
fn keeps_equal_sizes_with_different_bytes_apart() {
    let builds = [build("Build", None, vec![file("a", 8), file("b", 8)])];
    let digests = distinct_digests(&builds);
    let template = template(Vec::new());
    let draft = Draft::build(&builds, inputs(&template, &digests)).unwrap();
    assert_eq!(draft.contents.len(), 2);
    assert_eq!(draft.deduplicated_bytes, 0);
}

#[test]
fn counts_the_bytes_that_a_file_of_the_live_version_holds() {
    let builds = [build("Game", None, vec![file("bin/game", 12), file("new.txt", 3)])];
    let digests = distinct_digests(&builds);
    let integrity = integrity_hash(&digests[&FileRef { build: 0, file: 0 }], 12, CHUNK);
    let mut live = previous(7, "Game", None, DepotRole::Download);
    live.files = vec![TemplateFile {
        path: "elsewhere/game".to_owned(),
        size: 12,
        chunk_integrity_sha256: Some(integrity),
    }];
    let template = template(vec![live]);
    let draft = Draft::build(&builds, inputs(&template, &digests)).unwrap();
    assert_eq!(draft.kept_bytes, 12);
    assert_eq!(draft.rows[0].previous_depot_id, Some(Uuid::from_u128(7)));
}

#[test]
fn links_previous_downloads_by_name_then_platform() {
    let template = template(vec![
        previous(1, "Old Windows name", Some(Platform::Windows), DepotRole::Download),
        previous(2, "Soundtrack", None, DepotRole::Download),
    ]);
    let builds = [
        build("Soundtrack", None, vec![file("a", 1)]),
        build("Windows", Some(Platform::Windows), vec![file("b", 2)]),
        build("Linux", Some(Platform::Linux), vec![file("c", 3)]),
    ];
    let links = links::link_previous(&builds, &template);
    assert_eq!(links, [Some(Uuid::from_u128(2)), Some(Uuid::from_u128(1)), None]);
}

#[test]
fn links_a_lone_renamed_download() {
    let template = template(vec![previous(9, "Old", None, DepotRole::Download)]);
    let builds = [build("New", None, vec![file("a", 1)])];
    assert_eq!(links::link_previous(&builds, &template), [Some(Uuid::from_u128(9))]);
}

#[test]
fn refuses_a_draft_above_the_file_cap() {
    let mut template = template(Vec::new());
    template.file_row_cap = 1;
    let builds = [build("Build", None, vec![file("a", 1), file("b", 2)])];
    let digests = distinct_digests(&builds);
    assert!(Draft::build(&builds, inputs(&template, &digests)).is_err());
}

#[test]
fn fingerprints_equal_drafts_equally_and_a_changed_file_otherwise() {
    let builds = [build("Build", None, vec![file("a", 1)])];
    let digests = distinct_digests(&builds);
    let template = template(Vec::new());
    let first = Draft::build(&builds, inputs(&template, &digests)).unwrap();
    let second = Draft::build(&builds, inputs(&template, &digests)).unwrap();
    assert_eq!(first.fingerprint().unwrap(), second.fingerprint().unwrap());

    let mut changed = Digests::new();
    changed.insert(FileRef { build: 0, file: 0 }, digests_of("other bytes", 1));
    let third = Draft::build(&builds, inputs(&template, &changed)).unwrap();
    assert_ne!(first.fingerprint().unwrap(), third.fingerprint().unwrap());
}

#[test]
fn derives_stable_ids_that_differ_by_plan_kind_and_index() {
    let ids = DraftIds::new(Uuid::from_u128(1));
    assert_eq!(ids.row(0), DraftIds::new(Uuid::from_u128(1)).row(0));
    assert_ne!(ids.row(0), ids.row(1));
    assert_ne!(ids.row(0), ids.file(0));
    assert_ne!(ids.row(0), DraftIds::new(Uuid::from_u128(2)).row(0));
    assert_eq!(ids.file(3).get_version_num(), 8);
}

#[test]
fn writes_the_row_shape_the_server_reads() {
    let mut single = build("Album", None, vec![file("album.flac", 3)]);
    single.single_file = true;
    let builds =
        [build("Game", Some(Platform::Linux), vec![file("run", 3), file("empty", 0)]), single];
    let digests = distinct_digests(&builds);
    let template = template(Vec::new());
    let draft = Draft::build(&builds, inputs(&template, &digests)).unwrap();
    let ids = DraftIds::new(Uuid::from_u128(5));
    let sender = Uuid::from_u128(6);

    let folder = serde_json::to_value(draft.row_request(0, ids, sender, false)).unwrap();
    assert_eq!(folder["kind"], "Folder");
    assert_eq!(folder["position"], 0);
    assert_eq!(folder["platform"], "Linux");
    assert_eq!(folder["architecture"], "X64");
    assert_eq!(folder["displayName"], "Game");
    assert_eq!(folder["role"], "Download");
    assert!(folder.as_object().unwrap().contains_key("attachedTo"));
    assert_eq!(folder["attachedTo"], serde_json::Value::Null);
    assert_eq!(folder["fileName"], serde_json::Value::Null);
    assert_eq!(folder["senderId"], serde_json::json!(sender));
    assert_eq!(
        (folder["expectedFileCount"].as_u64(), folder["expectedBytes"].as_u64()),
        (Some(2), Some(3))
    );
    assert_eq!(folder["largestFileBytes"], 3);
    assert_eq!(folder["sealed"], false);

    let file_row = serde_json::to_value(draft.row_request(1, ids, sender, true)).unwrap();
    assert_eq!(file_row["kind"], "Files");
    assert_eq!(file_row["fileName"], "album.flac");
    assert_eq!(file_row["sealed"], true);
}
