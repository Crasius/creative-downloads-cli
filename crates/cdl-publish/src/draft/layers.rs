//! Shared layers in the draft: the layer files that a download overrides, and the path conflict
//! that the server refuses.
//!
//! Paths compare in the fold the server compares them in, NFC and then lowercase
//! (`scan::path_rules::fold`). The server reports no list of overridden paths, so this list serves
//! the dry run and the result of a publish. The conflict check fails a publish before any hash;
//! the server checks the same rule again at the seal of a row (`layer-path-conflict`).

use std::collections::HashMap;

use cdl_core::{CliError, Result};

use crate::platform::Attachment;
use crate::scan::ScannedBuild;
use crate::scan::path_rules::fold;

/// A layer file that a download it goes into also holds, compared case-insensitively after NFC.
/// The file of the download wins; the two paths can differ in case. The indexes are build
/// indexes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverriddenLayerPath {
    pub layer_index: usize,
    pub download_index: usize,
    pub layer_path: String,
    pub download_path: String,
}

fn attached_downloads(builds: &[ScannedBuild], attachment: &Attachment) -> Vec<usize> {
    match attachment {
        Attachment::EveryDownload => builds
            .iter()
            .enumerate()
            .filter(|(_, build)| build.spec.attachment().is_none())
            .map(|(index, _)| index)
            .collect(),
        Attachment::Downloads(indexes) => indexes.clone(),
    }
}

/// The layer files that a download they go into also holds, in the server's order: download
/// index, layer index, then layer path by UTF-16 code unit. Refuses two layers
/// that hold one folded path and go into the same download (`layer-path-conflict`).
pub fn overridden_paths(builds: &[ScannedBuild]) -> Result<Vec<OverriddenLayerPath>> {
    let folded: Vec<Vec<String>> = builds
        .iter()
        .map(|build| build.files.iter().map(|file| fold(&file.path)).collect())
        .collect();
    let by_fold: Vec<HashMap<&str, &str>> = builds
        .iter()
        .zip(&folded)
        .map(|(build, folds)| {
            folds
                .iter()
                .map(String::as_str)
                .zip(build.files.iter().map(|f| f.path.as_str()))
                .collect()
        })
        .collect();
    // The first layer that brings each folded path into a download.
    let mut owners: HashMap<(usize, &str), (usize, &str)> = HashMap::new();
    let mut overridden = Vec::new();
    for (layer_index, layer) in builds.iter().enumerate() {
        let Some(attachment) = layer.spec.attachment() else {
            continue;
        };
        for download_index in attached_downloads(builds, attachment) {
            let download_paths = by_fold.get(download_index);
            for (file, key) in layer.files.iter().zip(&folded[layer_index]) {
                let entry = (layer_index, file.path.as_str());
                if let Some(first) = owners.insert((download_index, key.as_str()), entry) {
                    return Err(conflict(builds, first, entry, download_index));
                }
                if let Some(download_path) =
                    download_paths.and_then(|paths| paths.get(key.as_str()))
                {
                    overridden.push(OverriddenLayerPath {
                        layer_index,
                        download_index,
                        layer_path: file.path.clone(),
                        download_path: (*download_path).to_owned(),
                    });
                }
            }
        }
    }
    overridden.sort_by(|left, right| {
        (left.download_index, left.layer_index)
            .cmp(&(right.download_index, right.layer_index))
            .then_with(|| left.layer_path.encode_utf16().cmp(right.layer_path.encode_utf16()))
    });
    Ok(overridden)
}

fn conflict(
    builds: &[ScannedBuild],
    (first_layer, first_path): (usize, &str),
    (second_layer, second_path): (usize, &str),
    download: usize,
) -> CliError {
    let name = |index: usize| builds.get(index).map_or("", |build| build.spec.name.as_str());
    let download = builds.get(download).map(|build| build.spec.label()).unwrap_or_default();
    CliError::Input(format!(
        "the shared layers '{}' ('{first_path}') and '{}' ('{second_path}') put the same file into \
         the download '{download}'; keep the file in one layer",
        name(first_layer),
        name(second_layer),
    ))
}
