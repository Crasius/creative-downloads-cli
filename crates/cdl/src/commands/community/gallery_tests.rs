//! The gallery edits of `cdl community gallery`, and the conflict message of a stale edit.

use uuid::Uuid;

use cdl_api::creator::community::CommunityGallery;
use cdl_core::{ApiFailure, CliError};

use super::explain_conflict;
use super::gallery::ImageArg;
use super::gallery_edits::{
    add, create, find, remove, reorder_galleries, reorder_images, set_main,
};

const SHOTS: Uuid = Uuid::from_u128(0x51);
const ART: Uuid = Uuid::from_u128(0xa7);

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn galleries() -> Vec<CommunityGallery> {
    vec![
        CommunityGallery {
            id: SHOTS,
            title: "Screenshots".to_owned(),
            is_main: true,
            image_media_asset_ids: vec![id(1), id(2), id(3)],
            sort_order: 0,
        },
        CommunityGallery {
            id: ART,
            title: "Concept art".to_owned(),
            is_main: false,
            image_media_asset_ids: Vec::new(),
            sort_order: 1,
        },
    ]
}

#[test]
fn a_gallery_is_found_by_id_or_by_title_without_case() {
    let list = galleries();
    assert_eq!(find(&list, &ART.to_string()).unwrap(), 1);
    assert_eq!(find(&list, " screenSHOTS ").unwrap(), 0);
    let missing = find(&list, "Videos").unwrap_err().to_string();
    assert!(missing.contains("\"Screenshots\", \"Concept art\""), "{missing}");
    let mut twins = galleries();
    twins[1].title = "Screenshots".to_owned();
    assert!(find(&twins, "Screenshots").unwrap_err().to_string().contains("by its ID"));
}

#[test]
fn create_appends_and_moves_the_main_flag_when_asked() {
    let mut list = galleries();
    create(&mut list, " Videos ", true, &[id(9)]);
    assert_eq!(list[2].title, "Videos");
    assert_eq!(list[2].id, Uuid::nil(), "the backend assigns the ID");
    let mains: Vec<bool> = list.iter().map(|gallery| gallery.is_main).collect();
    assert_eq!(mains, [false, false, true]);
    let mut empty = Vec::new();
    create(&mut empty, "First", false, &[]);
    assert!(empty[0].is_main, "the first gallery is the main one");
}

#[test]
fn add_inserts_at_the_position_and_skips_images_already_there() {
    let mut list = galleries();
    add(&mut list, 0, &[id(7), id(2)], Some(1)).unwrap();
    assert_eq!(list[0].image_media_asset_ids, [id(1), id(7), id(2), id(3)]);
    add(&mut list, 0, &[id(8)], None).unwrap();
    assert_eq!(list[0].image_media_asset_ids.last(), Some(&id(8)));
    let error = add(&mut list, 1, &[id(8)], Some(1)).unwrap_err().to_string();
    assert!(error.contains("--position can be 0 to 0"), "{error}");
}

#[test]
fn remove_refuses_an_image_that_is_not_in_the_gallery() {
    let mut list = galleries();
    remove(&mut list, 0, &[id(2)]).unwrap();
    assert_eq!(list[0].image_media_asset_ids, [id(1), id(3)]);
    let error = remove(&mut list, 0, &[id(1), id(42)]).unwrap_err().to_string();
    assert!(error.contains(&id(42).to_string()), "{error}");
    assert_eq!(list[0].image_media_asset_ids, [id(1), id(3)], "nothing changes on a refusal");
}

#[test]
fn reorder_needs_every_id_exactly_once() {
    let mut list = galleries();
    reorder_galleries(&mut list, &[ART, SHOTS]).unwrap();
    assert_eq!(list[0].id, ART);
    let missing = reorder_galleries(&mut list, &[ART]).unwrap_err().to_string();
    assert!(missing.contains(&format!("missing: {SHOTS}")), "{missing}");
    reorder_images(&mut list, 0, &[]).unwrap();
    reorder_images(&mut list, 1, &[id(3), id(1), id(2)]).unwrap();
    assert_eq!(list[1].image_media_asset_ids, [id(3), id(1), id(2)]);
    let twice = reorder_images(&mut list, 1, &[id(3), id(3), id(2)]).unwrap_err().to_string();
    assert!(twice.contains("missing"), "{twice}");
}

#[test]
fn set_main_keeps_exactly_one_main_gallery() {
    let mut list = galleries();
    set_main(&mut list, 1);
    let mains: Vec<bool> = list.iter().map(|gallery| gallery.is_main).collect();
    assert_eq!(mains, [false, true]);
}

#[test]
fn an_image_argument_is_an_asset_id_or_a_file() {
    assert_eq!(ImageArg::parse(&id(5).to_string()), ImageArg::Asset(id(5)));
    assert_eq!(ImageArg::parse(&format!("/media/{}", id(5))), ImageArg::Asset(id(5)));
    assert_eq!(ImageArg::parse("shots/a.png"), ImageArg::File("shots/a.png".into()));
}

#[test]
fn a_stale_edit_says_to_run_the_command_again_and_keeps_exit_code_6() {
    for status in [409, 412] {
        let failure = ApiFailure {
            status,
            method: "PATCH".to_owned(),
            path: "/creators/v1/communities/x".to_owned(),
            detail: "Reload".to_owned(),
            reason: None,
            extensions: serde_json::Map::new(),
        };
        let error = explain_conflict(CliError::Api(Box::new(failure)), "community");
        assert_eq!(error.exit_code(), 6);
        assert!(error.to_string().contains("Run the command again"), "{error}");
    }
}
