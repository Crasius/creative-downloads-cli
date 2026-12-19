use super::*;

#[test]
fn parses_name_platform_and_architecture() {
    let spec = DepotSpec::parse("Game:windows:x64=C:\\build\\win").unwrap();
    assert_eq!(spec.name, "Game");
    assert_eq!(spec.platform(), Some(Platform::Windows));
    assert_eq!(spec.architecture(), Some(Architecture::X64));
    assert_eq!(spec.source, PathBuf::from("C:\\build\\win"));
    assert_eq!(spec.role(), DepotRole::Download);
}

#[test]
fn keeps_tags_optional() {
    let spec = DepotSpec::parse("Soundtrack=./flac").unwrap();
    assert_eq!(spec.platform(), None);
    assert_eq!(spec.architecture(), None);
    let mac = DepotSpec::parse("Game:macOS=./mac").unwrap();
    assert_eq!(mac.platform(), Some(Platform::Mac));
}

#[test]
fn refuses_an_architecture_where_the_server_does() {
    assert!(DepotSpec::parse("Game:mac:arm64=./mac").is_err());
    assert!(DepotSpec::parse("Game:android:arm64=./apk").is_err());
    assert!(DepotSpec::parse("Game:linux:arm64=./linux").is_ok());
}

#[test]
fn refuses_malformed_specs() {
    assert!(DepotSpec::parse("./folder").is_err());
    assert!(DepotSpec::parse("Game=").is_err());
    assert!(DepotSpec::parse("=./folder").is_err());
    assert!(DepotSpec::parse("Game:beos=./folder").is_err());
    assert!(DepotSpec::parse("Game:linux:x64:extra=./folder").is_err());
}

#[test]
fn reads_server_tokens_in_any_case() {
    let platform: Platform = serde_json::from_str("\"windows\"").unwrap();
    assert_eq!(platform, Platform::Windows);
    let unknown: Platform = serde_json::from_str("\"ios\"").unwrap();
    assert_eq!(unknown, Platform::Unknown);
    let architecture: Architecture = serde_json::from_str("\"arm64\"").unwrap();
    assert_eq!(architecture, Architecture::Arm64);
    assert_eq!(serde_json::to_string(&Platform::Mac).unwrap(), "\"Mac\"");
}

#[test]
fn parses_a_layer_with_and_without_targets() {
    let every = LayerSpec::parse("Shared=C:\\build\\shared").unwrap();
    assert_eq!(every.name, "Shared");
    assert_eq!(every.targets, Vec::<String>::new());
    assert_eq!(every.source, PathBuf::from("C:\\build\\shared"));

    let chosen = LayerSpec::parse("Shared: windows , Game Linux =./shared").unwrap();
    assert_eq!(chosen.name, "Shared");
    assert_eq!(chosen.targets, ["windows", "Game Linux"]);
}

#[test]
fn refuses_malformed_layer_specs() {
    for text in [
        "./shared",
        "Shared=",
        "=./shared",
        ":windows=./shared",
        "Shared:=./shared",
        "Shared:windows,,linux=./shared",
        "Shared:windows,=./shared",
        "Shared:windows:x64=./shared",
    ] {
        assert!(LayerSpec::parse(text).is_err(), "{text:?} should be refused");
    }
}

fn downloads() -> Vec<DepotSpec> {
    vec![
        DepotSpec::parse("Game:windows:x64=./win").unwrap(),
        DepotSpec::parse("Game:linux:x64=./linux").unwrap(),
        DepotSpec::parse("Soundtrack=./flac").unwrap(),
    ]
}

fn attachments(layers: &[&str]) -> Result<Vec<Option<Attachment>>, String> {
    let layers = layers.iter().map(|text| LayerSpec::parse(text).unwrap()).collect();
    Ok(depots(downloads(), layers)?.into_iter().map(|depot| depot.attachment().cloned()).collect())
}

#[test]
fn resolves_layer_targets_by_download_name_and_by_platform() {
    let resolved = attachments(&[
        "Every=./a",
        "Win=./b:c",
        "Named:soundtrack=./c",
        "Both:GAME=./d",
        "Mixed:linux,win,Soundtrack,linux=./e",
    ])
    .unwrap();
    assert_eq!(
        resolved,
        [
            None,
            None,
            None,
            Some(Attachment::EveryDownload),
            Some(Attachment::EveryDownload),
            Some(Attachment::Downloads(vec![2])),
            Some(Attachment::Downloads(vec![0, 1])),
            Some(Attachment::Downloads(vec![0, 1, 2])),
        ]
    );
}

#[test]
fn puts_the_layers_after_the_downloads_without_platform() {
    let layers = vec![LayerSpec::parse("Shared:windows=./shared").unwrap()];
    let depots = depots(downloads(), layers).unwrap();
    let layer = depots.last().unwrap();
    assert_eq!(depots.len(), 4);
    assert_eq!(layer.name, "Shared");
    assert_eq!((layer.platform(), layer.architecture()), (None, None));
    assert_eq!(layer.role(), DepotRole::SharedLayer);
    assert_eq!(layer.source, PathBuf::from("./shared"));
}

#[test]
fn refuses_a_target_that_matches_no_download() {
    assert!(attachments(&["Shared:mac=./shared"]).is_err());
    assert!(attachments(&["Shared:Demo=./shared"]).is_err());
}

#[test]
fn refuses_a_target_that_is_a_name_and_a_platform_of_other_downloads() {
    let mut downloads = downloads();
    downloads.push(DepotSpec::parse("Windows=./installer").unwrap());
    let layer = LayerSpec::parse("Shared:windows=./shared").unwrap();
    assert!(depots(downloads, vec![layer]).is_err());

    // The name and the platform select the same download: no doubt what the target means.
    let same = vec![DepotSpec::parse("Linux:linux=./linux").unwrap()];
    let layer = LayerSpec::parse("Shared:linux=./shared").unwrap();
    let resolved = depots(same, vec![layer]).unwrap();
    assert_eq!(resolved[1].attachment(), Some(&Attachment::Downloads(vec![0])));
}

#[test]
fn refuses_layers_without_a_download() {
    let layer = LayerSpec::parse("Shared=./shared").unwrap();
    assert!(depots(Vec::new(), vec![layer]).is_err());
    assert_eq!(depots(Vec::new(), Vec::new()).unwrap(), []);
}

#[test]
fn labels_a_download_with_its_tags_and_a_layer_with_its_name() {
    let depots = depots(downloads(), vec![LayerSpec::parse("Shared=./shared").unwrap()]).unwrap();
    let labels: Vec<String> = depots.iter().map(DepotSpec::label).collect();
    assert_eq!(labels, ["Game [Windows x64]", "Game [Linux x64]", "Soundtrack", "Shared"]);
    assert_eq!(tagged_name("Game", Some(Platform::Mac), None), "Game [macOS]");
}
