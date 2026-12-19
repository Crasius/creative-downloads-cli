//! Shared layers in the draft: role, attachment, previous links, path conflicts and the
//! overridden paths of a dry run.

use super::*;
use crate::report::{AttachedTo, DownloadRef, DryRunReport, OverriddenPath};

fn layer(name: &str, attachment: Attachment, files: Vec<SourceFile>) -> ScannedBuild {
    let spec = DepotSpec {
        name: name.to_owned(),
        source: PathBuf::from(name),
        kind: DepotKind::Layer(attachment),
    };
    ScannedBuild { spec, files, single_file: false }
}

#[test]
fn links_a_layer_only_to_a_previous_layer() {
    // A renamed layer continues the lone previous layer; the download keeps its own link.
    let renamed = template(vec![
        previous(1, "Game", None, DepotRole::Download),
        previous(2, "Assets", None, DepotRole::SharedLayer),
    ]);
    let builds = [
        build("Game", None, vec![file("a", 1)]),
        layer("Data", Attachment::EveryDownload, vec![file("b", 2)]),
    ];
    let links = links::link_previous(&builds, &renamed);
    assert_eq!(links, [Some(Uuid::from_u128(1)), Some(Uuid::from_u128(2))]);

    // The names point across the roles: each depot still links within its own role, through the
    // lone rule, and a depot of an unknown role never links.
    let swapped = template(vec![
        previous(3, "Shared", None, DepotRole::Download),
        previous(4, "Game", None, DepotRole::SharedLayer),
        previous(5, "Mystery", None, DepotRole::Unknown),
    ]);
    let builds = [
        build("Game", None, vec![file("a", 1)]),
        layer("Shared", Attachment::EveryDownload, vec![file("b", 2)]),
    ];
    let links = links::link_previous(&builds, &swapped);
    assert_eq!(links, [Some(Uuid::from_u128(3)), Some(Uuid::from_u128(4))]);

    // A download never continues a previous layer, even as the only depot on both sides.
    let only_layer = template(vec![previous(6, "Game", None, DepotRole::SharedLayer)]);
    let builds = [build("Game", None, vec![file("a", 1)])];
    assert_eq!(links::link_previous(&builds, &only_layer), [None]);
}

#[test]
fn links_layers_by_name_before_the_lone_rule() {
    let template = template(vec![
        previous(1, "Game", None, DepotRole::Download),
        previous(2, "Assets", None, DepotRole::SharedLayer),
        previous(3, "Docs", None, DepotRole::SharedLayer),
    ]);
    let builds = [
        build("Game", None, vec![file("a", 1)]),
        layer("Docs", Attachment::EveryDownload, vec![file("b", 2)]),
        layer("Media", Attachment::EveryDownload, vec![file("c", 3)]),
    ];
    let links = links::link_previous(&builds, &template);
    assert_eq!(links, [Some(Uuid::from_u128(1)), Some(Uuid::from_u128(3)), None]);
}

#[test]
fn writes_layer_rows_for_every_download_and_for_chosen_downloads() {
    let builds = [
        build("Windows", Some(Platform::Windows), vec![file("game.exe", 5)]),
        build("Linux", Some(Platform::Linux), vec![file("game", 6)]),
        layer("Assets", Attachment::EveryDownload, vec![file("data/level.pak", 7)]),
        layer("Mods", Attachment::Downloads(vec![1]), vec![file("mods/readme.txt", 8)]),
    ];
    let template = template(Vec::new());
    let draft = Draft::build(&builds, inputs(&template, &distinct_digests(&builds))).unwrap();
    let ids = DraftIds::new(Uuid::from_u128(1));
    let row =
        |index| serde_json::to_value(draft.row_request(index, ids, Uuid::nil(), false)).unwrap();

    let roles: Vec<_> = (0..4).map(|index| row(index)["role"].clone()).collect();
    assert_eq!(roles, ["Download", "Download", "SharedLayer", "SharedLayer"]);
    assert_eq!(row(1)["attachedTo"], serde_json::Value::Null);
    assert_eq!(row(2)["attachedTo"], serde_json::Value::Null);
    assert_eq!(row(2)["platform"], serde_json::Value::Null);
    assert_eq!(row(3)["attachedTo"], serde_json::json!([ids.row(1)]));
    assert_eq!(draft.files[2].row, 2);
    assert_eq!(draft.files[3].path, "mods/readme.txt");
}

#[test]
fn counts_only_the_downloads_against_the_depot_cap() {
    let downloads = |count: usize| -> Vec<DepotSpec> {
        (1..=count).map(|at| build(&format!("Build {at}"), None, Vec::new()).spec).collect()
    };
    let template = template(Vec::new());
    let mut specs = downloads(12);
    specs.push(layer("Assets", Attachment::EveryDownload, Vec::new()).spec);
    specs.push(layer("Docs", Attachment::Downloads(vec![0]), Vec::new()).spec);
    check_depot_caps(&specs, &template).unwrap();

    let error = check_depot_caps(&downloads(13), &template).unwrap_err();
    assert_eq!(error.to_string(), "13 downloads exceed the limit of 12 per version");
}

#[test]
fn counts_the_shared_layers_against_the_layer_cap_of_the_template() {
    let mut wire = serde_json::json!({
        "depots": [], "chunkSize": 4, "depotCap": 12, "layerCap": 2, "fileRowCap": 10,
        "downloadSelection": "one"
    });
    let template: PackageTemplate = serde_json::from_value(wire.clone()).unwrap();
    let specs = |layers: usize| -> Vec<DepotSpec> {
        let mut specs = vec![build("Game", None, Vec::new()).spec];
        for at in 1..=layers {
            specs.push(layer(&format!("Layer {at}"), Attachment::EveryDownload, Vec::new()).spec);
        }
        specs
    };
    check_depot_caps(&specs(2), &template).unwrap();

    let error = check_depot_caps(&specs(3), &template).unwrap_err();
    assert_eq!(error.to_string(), "3 shared layers exceed the limit of 2 per version");

    // The check compares the cap literally. A default of 0 would refuse every layer.
    wire.as_object_mut().unwrap().remove("layerCap");
    let error = serde_json::from_value::<PackageTemplate>(wire).unwrap_err();
    assert!(error.to_string().contains("missing field `layerCap`"), "{error}");
}

#[test]
fn shares_one_content_between_a_layer_and_a_download() {
    let builds = [
        build("Game", None, vec![file("intro.mp4", 10)]),
        layer("Shared", Attachment::EveryDownload, vec![file("media/intro.mp4", 10)]),
    ];
    let mut digests = Digests::new();
    digests.insert(FileRef { build: 0, file: 0 }, digests_of("intro", 10));
    digests.insert(FileRef { build: 1, file: 0 }, digests_of("intro", 10));
    let template = template(Vec::new());
    let draft = Draft::build(&builds, inputs(&template, &digests)).unwrap();
    assert_eq!(draft.contents.len(), 1);
    assert_eq!(draft.deduplicated_bytes, 10);
}

#[test]
fn refuses_two_layers_with_one_path_in_one_download() {
    let builds = [
        build("Windows", Some(Platform::Windows), vec![file("game.exe", 1)]),
        build("Linux", Some(Platform::Linux), vec![file("game", 2)]),
        layer("Assets", Attachment::EveryDownload, vec![file("Data/Level.pak", 3)]),
        layer("Patch", Attachment::Downloads(vec![1]), vec![file("data/level.PAK", 4)]),
    ];
    let error = overridden_paths(&builds).unwrap_err().to_string();
    assert!(error.contains("'Assets'") && error.contains("'Patch'"), "{error}");
    assert!(error.contains("the download 'Linux [Linux x64]'"), "{error}");

    // The same path in two layers that never meet in one download is fine.
    let apart = [
        build("Windows", Some(Platform::Windows), vec![file("game.exe", 1)]),
        build("Linux", Some(Platform::Linux), vec![file("game", 2)]),
        layer("Assets", Attachment::Downloads(vec![0]), vec![file("Data/Level.pak", 3)]),
        layer("Patch", Attachment::Downloads(vec![1]), vec![file("data/level.PAK", 4)]),
    ];
    assert_eq!(overridden_paths(&apart).unwrap(), []);
}

#[test]
fn reports_the_layer_paths_a_download_overrides_in_a_dry_run() {
    let builds = [
        build("Windows", Some(Platform::Windows), vec![file("config.ini", 1), file("game.exe", 2)]),
        // The download holds the NFC form of "café.txt", the layer below the NFD form.
        build("Linux", Some(Platform::Linux), vec![file("caf\u{e9}.txt", 7), file("game", 3)]),
        build("Manual", None, vec![file("manual.pdf", 8)]),
        layer("Shared", Attachment::EveryDownload, vec![file("Config.ini", 4), file("a.pak", 5)]),
        layer("Docs", Attachment::Downloads(vec![1, 2]), vec![file("cafe\u{301}.txt", 6)]),
    ];
    let overridden = overridden_paths(&builds).unwrap();
    assert_eq!(
        overridden,
        [
            OverriddenLayerPath {
                layer_index: 3,
                download_index: 0,
                layer_path: "Config.ini".to_owned(),
                download_path: "config.ini".to_owned(),
            },
            OverriddenLayerPath {
                layer_index: 4,
                download_index: 1,
                layer_path: "cafe\u{301}.txt".to_owned(),
                download_path: "caf\u{e9}.txt".to_owned(),
            },
        ]
    );

    let template = template(Vec::new());
    let draft = Draft::build(&builds, inputs(&template, &distinct_digests(&builds))).unwrap();
    let report = DryRunReport::new(&draft, &overridden);
    assert_eq!(report.downloads.len(), 3);
    assert_eq!(report.layers.len(), 2);
    assert_eq!(report.layers[0].name, "Shared");
    assert_eq!((report.layers[0].files, report.layers[0].bytes), (2, 9));
    assert_eq!(report.layers[0].attached_to, AttachedTo::EveryDownload);
    assert_eq!(
        report.layers[1].attached_to,
        AttachedTo::Downloads(vec![
            DownloadRef {
                name: "Linux".to_owned(),
                platform: Some(Platform::Linux),
                architecture: Some(Architecture::X64),
            },
            DownloadRef { name: "Manual".to_owned(), platform: None, architecture: None },
        ])
    );
    assert_eq!(
        report.overridden_paths[0],
        OverriddenPath {
            layer: "Shared".to_owned(),
            download: DownloadRef {
                name: "Windows".to_owned(),
                platform: Some(Platform::Windows),
                architecture: Some(Architecture::X64),
            },
            layer_path: "Config.ini".to_owned(),
            download_path: "config.ini".to_owned(),
        }
    );
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["layers"][0]["attachedTo"], "every");
    // The tags serialize as in `downloads`, so a download is found again by name and tags.
    assert_eq!(json["downloads"][1]["platform"], "Linux");
    assert_eq!(
        json["layers"][1]["attachedTo"],
        serde_json::json!([
            { "name": "Linux", "platform": "Linux", "architecture": "X64" },
            { "name": "Manual", "platform": null, "architecture": null }
        ])
    );
    assert_eq!(json["layers"][1]["previousLayerId"], serde_json::Value::Null);
    assert_eq!(json["overriddenPaths"][1]["download"]["name"], "Linux");
    assert_eq!(json["overriddenPaths"][1]["layerPath"], "cafe\u{301}.txt");
}

#[test]
fn sorts_the_overridden_paths_as_the_server_does_and_keeps_same_named_downloads_apart() {
    // Every file gets a size of its own.
    let mut size = 0;
    let mut paths = |names: &[&str]| {
        let mut files = Vec::new();
        for name in names {
            size += 1;
            files.push(file(name, size));
        }
        files
    };
    let builds = [
        build("Game", Some(Platform::Windows), paths(&["b.txt", "c.txt", "\u{1F600}", "\u{FF21}"])),
        build("Game", Some(Platform::Linux), paths(&["b.txt"])),
        build("Game", None, paths(&["B.TXT"])),
        // Generated layer by layer and in file order; the server sorts by download, layer and
        // UTF-16 path, where U+1F600 (a surrogate pair) comes before U+FF21.
        layer("Assets", Attachment::EveryDownload, paths(&["\u{FF21}", "b.txt", "\u{1F600}"])),
        layer("Patch", Attachment::Downloads(vec![0]), paths(&["c.txt"])),
    ];
    let row =
        |layer_index, download_index, layer_path: &str, download_path: &str| OverriddenLayerPath {
            layer_index,
            download_index,
            layer_path: layer_path.to_owned(),
            download_path: download_path.to_owned(),
        };
    let overridden = overridden_paths(&builds).unwrap();
    assert_eq!(
        overridden,
        [
            row(3, 0, "b.txt", "b.txt"),
            row(3, 0, "\u{1F600}", "\u{1F600}"),
            row(3, 0, "\u{FF21}", "\u{FF21}"),
            row(4, 0, "c.txt", "c.txt"),
            row(3, 1, "b.txt", "b.txt"),
            row(3, 2, "b.txt", "B.TXT"),
        ]
    );

    let template = template(Vec::new());
    let draft = Draft::build(&builds, inputs(&template, &distinct_digests(&builds))).unwrap();
    let json = serde_json::to_value(DryRunReport::new(&draft, &overridden)).unwrap();
    let downloads: Vec<_> = (3..6).map(|at| &json["overriddenPaths"][at]["download"]).collect();
    assert_eq!(
        downloads,
        [
            &serde_json::json!({ "name": "Game", "platform": "Windows", "architecture": "X64" }),
            &serde_json::json!({ "name": "Game", "platform": "Linux", "architecture": "X64" }),
            &serde_json::json!({ "name": "Game", "platform": null, "architecture": null }),
        ]
    );
}

#[test]
fn reads_the_role_of_the_template() {
    let template: PackageTemplate = serde_json::from_value(serde_json::json!({
        "depots": [
            { "id": Uuid::from_u128(1), "displayName": "Game", "files": [] },
            {
                "id": Uuid::from_u128(2), "displayName": "Assets", "role": "sharedLayer",
                "attachedTo": [Uuid::from_u128(1)], "files": []
            },
            { "id": Uuid::from_u128(3), "displayName": "Docs", "role": "sharedLayer", "attachedTo": null }
        ],
        "chunkSize": 4, "depotCap": 12, "layerCap": 12, "fileRowCap": 10, "downloadSelection": "one"
    }))
    .unwrap();
    let roles: Vec<_> = template.depots.iter().map(|depot| depot.role).collect();
    assert_eq!(roles, [DepotRole::Download, DepotRole::SharedLayer, DepotRole::SharedLayer]);
}
