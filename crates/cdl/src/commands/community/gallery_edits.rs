//! The gallery edits behind `cdl community gallery`: plain functions over the gallery list, so
//! their rules (one main gallery, positions, which IDs a reorder needs) are testable without a
//! server.

use uuid::Uuid;

use cdl_api::creator::community::CommunityGallery;
use cdl_core::{CliError, Result};

/// The index of the gallery with this ID or title.
pub(super) fn find(galleries: &[CommunityGallery], key: &str) -> Result<usize> {
    if let Ok(id) = Uuid::parse_str(key)
        && let Some(index) = galleries.iter().position(|gallery| gallery.id == id)
    {
        return Ok(index);
    }
    let matches: Vec<usize> = (0..galleries.len())
        .filter(|index| {
            galleries
                .get(*index)
                .is_some_and(|gallery| gallery.title.trim().eq_ignore_ascii_case(key.trim()))
        })
        .collect();
    match matches.as_slice() {
        [index] => Ok(*index),
        [] => {
            let titles: Vec<String> =
                galleries.iter().map(|gallery| format!("\"{}\"", gallery.title)).collect();
            let known =
                if titles.is_empty() { "it has none".to_owned() } else { titles.join(", ") };
            Err(CliError::Input(format!(
                "the community has no gallery {key}; its galleries are: {known}"
            )))
        }
        _ => Err(CliError::Input(format!(
            "{} galleries are called \"{key}\"; name the gallery by its ID (see `cdl community \
             gallery list`)",
            matches.len()
        ))),
    }
}

pub(super) fn create(galleries: &mut Vec<CommunityGallery>, title: &str, main: bool, ids: &[Uuid]) {
    if main {
        for gallery in galleries.iter_mut() {
            gallery.is_main = false;
        }
    }
    galleries.push(CommunityGallery {
        // The backend gives a gallery with the nil ID an ID of its own.
        id: Uuid::nil(),
        title: title.trim().to_owned(),
        // The first gallery is the main one, as in the Studio.
        is_main: main || galleries.is_empty(),
        image_media_asset_ids: ids.to_vec(),
        sort_order: 0,
    });
}

pub(super) fn add(
    galleries: &mut [CommunityGallery],
    index: usize,
    ids: &[Uuid],
    position: Option<usize>,
) -> Result<()> {
    let gallery = gallery_at(galleries, index)?;
    let length = gallery.image_media_asset_ids.len();
    let at = position.unwrap_or(length);
    if at > length {
        return Err(CliError::Input(format!(
            "the gallery \"{}\" has {length} images; --position can be 0 to {length}",
            gallery.title
        )));
    }
    let tail = gallery.image_media_asset_ids.split_off(at);
    gallery.image_media_asset_ids.extend(ids.iter().filter(|id| !tail.contains(id)));
    let mut seen = std::collections::HashSet::new();
    gallery.image_media_asset_ids.retain(|id| seen.insert(*id));
    gallery.image_media_asset_ids.extend(tail);
    Ok(())
}

pub(super) fn remove(galleries: &mut [CommunityGallery], index: usize, ids: &[Uuid]) -> Result<()> {
    let gallery = gallery_at(galleries, index)?;
    let missing: Vec<String> = ids
        .iter()
        .filter(|id| !gallery.image_media_asset_ids.contains(id))
        .map(Uuid::to_string)
        .collect();
    if !missing.is_empty() {
        return Err(CliError::Input(format!(
            "the gallery \"{}\" does not hold {}; nothing was changed",
            gallery.title,
            missing.join(", ")
        )));
    }
    gallery.image_media_asset_ids.retain(|id| !ids.contains(id));
    Ok(())
}

pub(super) fn reorder_galleries(galleries: &mut [CommunityGallery], ids: &[Uuid]) -> Result<()> {
    let current: Vec<Uuid> = galleries.iter().map(|gallery| gallery.id).collect();
    check_permutation(&current, ids, "gallery")?;
    galleries.sort_by_key(|gallery| ids.iter().position(|id| *id == gallery.id));
    Ok(())
}

pub(super) fn reorder_images(
    galleries: &mut [CommunityGallery],
    index: usize,
    ids: &[Uuid],
) -> Result<()> {
    let gallery = gallery_at(galleries, index)?;
    check_permutation(&gallery.image_media_asset_ids, ids, "image")?;
    gallery.image_media_asset_ids = ids.to_vec();
    Ok(())
}

pub(super) fn set_main(galleries: &mut [CommunityGallery], index: usize) {
    for (position, gallery) in galleries.iter_mut().enumerate() {
        gallery.is_main = position == index;
    }
}

pub(super) fn renumber(galleries: &mut [CommunityGallery]) {
    for (position, gallery) in (0_i32..).zip(galleries.iter_mut()) {
        gallery.sort_order = position;
    }
}

fn gallery_at(galleries: &mut [CommunityGallery], index: usize) -> Result<&mut CommunityGallery> {
    galleries
        .get_mut(index)
        .ok_or_else(|| CliError::Input(format!("there is no gallery at position {index}")))
}

/// A reorder names every current ID once and nothing else.
fn check_permutation(current: &[Uuid], given: &[Uuid], what: &str) -> Result<()> {
    let mut sorted_current = current.to_vec();
    let mut sorted_given = given.to_vec();
    sorted_current.sort_unstable();
    sorted_given.sort_unstable();
    if sorted_current == sorted_given {
        return Ok(());
    }
    let missing: Vec<String> =
        current.iter().filter(|id| !given.contains(id)).map(Uuid::to_string).collect();
    let unknown: Vec<String> =
        given.iter().filter(|id| !current.contains(id)).map(Uuid::to_string).collect();
    let mut parts = vec![format!("a reorder names every {what} ID exactly once")];
    if !missing.is_empty() {
        parts.push(format!("missing: {}", missing.join(", ")));
    }
    if !unknown.is_empty() {
        parts.push(format!("unknown: {}", unknown.join(", ")));
    }
    if missing.is_empty() && unknown.is_empty() {
        parts.push("an ID is given twice".to_owned());
    }
    Err(CliError::Input(parts.join("; ")))
}
