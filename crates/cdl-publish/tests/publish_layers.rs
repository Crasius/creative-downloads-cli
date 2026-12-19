//! A shared layer beside two downloads against a loopback server: the rows that name their
//! targets by row id, the files of the layer in their own row, and the overrides of the result.

mod support;

use std::sync::Arc;

use cdl_publish::draft::DraftIds;
use cdl_publish::{
    AttachedTo, DepotSpec, DownloadRef, LayerSpec, OverriddenPath, Platform, PublishOptions,
    PublishReport, Silent, publish,
};
use serde_json::{Value, json};
use uuid::Uuid;
use wiremock::MockServer;

use support::{PLAN, VARIANT, bodies, client, mount_plan, mount_template, options, sha};

/// The one layer of the live version, so the new layer has one to continue.
const LIVE_LAYER: Uuid = Uuid::from_u128(0x99);

/// A Windows and a Linux build and one shared folder, every file of its own size.
fn layer_folders() -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("a temporary folder");
    let write = |path: &str, bytes: &[u8]| {
        let path = root.path().join(path);
        std::fs::create_dir_all(path.parent().expect("a parent folder"))
            .expect("the fixture is written");
        std::fs::write(path, bytes).expect("the fixture is written");
    };
    write("windows/game.exe", b"MZ-win");
    write("windows/config.ini", b"w=1");
    write("linux/game", b"ELF-linux");
    write("shared/Config.ini", b"shared=1");
    write("shared/assets/level.pak", b"level-data-0001");
    root
}

/// The two downloads and the layer `Shared:win,LINUX` over [`layer_folders`].
fn layer_options(root: &std::path::Path, state: &std::path::Path) -> PublishOptions {
    let folder = |name: &str| root.join(name).display().to_string();
    let download = |text: String| DepotSpec::parse(&text).expect("a valid --depot spec");
    let layer = LayerSpec::parse(&format!("Shared:win,LINUX={}", folder("shared")))
        .expect("a valid --shared spec");
    PublishOptions {
        variant_id: Some(VARIANT),
        builds: vec![
            download(format!("Windows:windows:x64={}", folder("windows"))),
            download(format!("Linux:linux:x64={}", folder("linux"))),
        ],
        layers: vec![layer],
        ..options(root, state, false)
    }
}

/// The body of the first write of a row.
async fn first_write(server: &MockServer, row: Uuid) -> Value {
    bodies(server, "PUT", &format!("/downloads/{row}")).await.remove(0)
}

#[tokio::test]
async fn publishes_a_shared_layer_into_two_downloads() {
    let server = MockServer::start().await;
    let live = json!([{
        "id": LIVE_LAYER, "displayName": "Assets", "role": "sharedLayer", "attachedTo": null,
        "files": []
    }]);
    mount_template(&server, live).await;
    mount_plan(&server, vec![sha(b"MZ-w")], 4).await;
    let root = layer_folders();
    let state = tempfile::tempdir().unwrap();

    let options = layer_options(root.path(), state.path());
    let report = publish(client(&server), options, Arc::new(Silent)).await.unwrap();

    let ids = DraftIds::new(PLAN);
    for row in [0, 1] {
        let download = first_write(&server, ids.row(row)).await;
        assert_eq!(download["role"], "Download");
        assert_eq!(download["attachedTo"], Value::Null);
    }
    let layer = first_write(&server, ids.row(2)).await;
    assert_eq!(layer["displayName"], "Shared");
    assert_eq!(layer["role"], "SharedLayer");
    assert_eq!(layer["attachedTo"], json!([ids.row(0), ids.row(1)]));
    assert_eq!(layer["platform"], Value::Null);
    // The lone layer continues the lone live layer under its new name.
    assert_eq!(layer["previousDepotId"], json!(LIVE_LAYER));
    assert_eq!(layer["expectedFileCount"], 2);
    assert_eq!(layer["expectedBytes"], 8 + 15);

    let commits = bodies(&server, "POST", "/files").await;
    let layer_paths: Vec<&str> = commits
        .iter()
        .flat_map(|commit| commit["files"].as_array().unwrap())
        .filter(|file| file["downloadId"] == json!(ids.row(2)))
        .map(|file| file["path"].as_str().unwrap())
        .collect();
    assert_eq!(layer_paths, ["Config.ini", "assets/level.pak"]);

    let PublishReport::Published(outcome) = report else { panic!("expected a published version") };
    assert_eq!(outcome.downloads, 2);
    assert_eq!(outcome.files, 5);
    assert_eq!(outcome.carried_over_bytes, 4, "the server holds the chunk 'MZ-w'");
    assert_eq!(outcome.layers.len(), 1);
    assert_eq!(outcome.layers[0].name, "Shared");
    assert_eq!((outcome.layers[0].files, outcome.layers[0].bytes), (2, 8 + 15));
    assert!(
        matches!(&outcome.layers[0].attached_to, AttachedTo::Downloads(list) if list.len() == 2)
    );
    assert_eq!(
        outcome.overridden_paths,
        [OverriddenPath {
            layer: "Shared".to_owned(),
            download: DownloadRef {
                name: "Windows".to_owned(),
                platform: Some(Platform::Windows),
                architecture: Some(cdl_publish::Architecture::X64),
            },
            layer_path: "Config.ini".to_owned(),
            download_path: "config.ini".to_owned(),
        }]
    );
    let json = serde_json::to_value(&outcome).unwrap();
    assert_eq!(
        json["layers"][0]["attachedTo"],
        json!([
            { "name": "Windows", "platform": "Windows", "architecture": "X64" },
            { "name": "Linux", "platform": "Linux", "architecture": "X64" }
        ])
    );
    assert_eq!(json["layers"][0]["previousLayerId"], json!(LIVE_LAYER));
    assert_eq!(json["overriddenPaths"][0]["layer"], "Shared");
    assert_eq!(
        json["overriddenPaths"][0]["download"],
        json!({ "name": "Windows", "platform": "Windows", "architecture": "X64" })
    );
    assert_eq!(json["overriddenPaths"][0]["downloadPath"], "config.ini");
    assert_eq!(json["version"], 4);
}
