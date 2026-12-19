//! The merge rules of `cdl post create` and `cdl post update`, through the parsed options.

use std::collections::HashMap;

use clap::Parser;
use serde_json::{Value, json};
use uuid::Uuid;

use cdl_api::creator::authoring_contract::PostKey;
use cdl_api::creator::post::{Post, PostAccess, PostStatus, SavePostRequest};

use super::PostFields;
use super::draft::{Edits, Inputs, Origin, apply};
use super::resolve::Lookups;
use crate::commands::markdown::MarkdownSource;

fn source(text: &str) -> MarkdownSource {
    MarkdownSource { text: text.to_owned(), base: ".".into(), label: "post.md".to_owned() }
}

fn with_body(source: &MarkdownSource) -> Inputs<'_> {
    Inputs { markdown: Some(source), ..Inputs::default() }
}

#[derive(Debug, Parser)]
struct Options {
    #[command(flatten)]
    fields: PostFields,
}

fn fields(arguments: &[&str]) -> PostFields {
    let mut all = vec!["cdl"];
    all.extend_from_slice(arguments);
    Options::try_parse_from(all).unwrap().fields
}

const CREATION: Uuid = Uuid::from_u128(1);
const VARIANT: Uuid = Uuid::from_u128(2);
const PACKAGE: Uuid = Uuid::from_u128(3);

fn linked_post() -> Post {
    Post {
        id: Uuid::from_u128(10),
        slug: "hello".to_owned(),
        title: "Hello".to_owned(),
        excerpt: Some("Teaser".to_owned()),
        cover_media_asset_id: None,
        status: PostStatus::Draft,
        access: PostAccess::Public,
        body: r#"{"type":"doc","content":[{"type":"paragraph"}]}"#.to_owned(),
        body_schema_version: 1,
        creation_id: Some(CREATION.to_string()),
        variant_id: Some(VARIANT),
        package_id: Some(PACKAGE),
        community_id: Some(Uuid::from_u128(20)),
        is_promoted: false,
        required_tier_ids: Vec::new(),
        tags: Vec::new(),
        comments_enabled: true,
        send_mail: true,
        collection_id: None,
        published_at: None,
        scheduled_publish_at: None,
        modified_at: None,
        publisher_id: Uuid::from_u128(0xf0),
        row_version: 5,
        key: PostKey::default(),
        media_view_grants: HashMap::new(),
    }
}

fn body(request: &SavePostRequest) -> Value {
    serde_json::from_str(&request.body).unwrap()
}

#[test]
fn no_options_change_nothing() {
    let post = linked_post();
    let request =
        apply(&post, Edits::default(), &fields(&[]), &Inputs::default(), Origin::Existing).unwrap();
    assert_eq!(request, SavePostRequest::keeping(&post));
}

#[test]
fn a_new_post_with_a_creation_and_no_file_gets_only_the_card() {
    let mut post = linked_post();
    post.creation_id = None;
    post.variant_id = None;
    post.package_id = None;
    let creation = CREATION.to_string();
    let variant = VARIANT.to_string();
    let options = fields(&["--creation", &creation, "--variant", &variant, "--publish"]);
    let request =
        apply(&post, Edits::default(), &options, &Inputs::default(), Origin::Created).unwrap();
    assert_eq!(request.creation_id.as_deref(), Some(creation.as_str()));
    assert_eq!(request.package_id, None);
    assert_eq!(
        body(&request),
        json!({ "type": "doc", "content": [{ "type": "packageDownload", "attrs": {
            "projectId": creation, "variantId": variant
        } }] })
    );
}

#[test]
fn a_new_variant_keeps_the_creation_and_drops_the_package() {
    let other = Uuid::from_u128(4).to_string();
    let options = fields(&["--variant", &other]);
    let request =
        apply(&linked_post(), Edits::default(), &options, &Inputs::default(), Origin::Existing)
            .unwrap();
    assert_eq!(request.creation_id, Some(CREATION.to_string()));
    assert_eq!(request.variant_id, Some(Uuid::from_u128(4)));
    assert_eq!(request.package_id, None);
    let stored: serde_json::Value = serde_json::from_str(&linked_post().body).unwrap();
    assert_eq!(body(&request), stored, "no file keeps the body");
}

#[test]
fn unlinking_clears_the_binding_and_the_card() {
    let options = fields(&["--unlink-creation", "--stdin"]);
    let request = apply(
        &linked_post(),
        Edits::default(),
        &options,
        &with_body(&source("text")),
        Origin::Existing,
    )
    .unwrap();
    assert_eq!(request.creation_id, None);
    assert_eq!((request.variant_id, request.package_id), (None, None));
    assert_eq!(
        body(&request),
        json!({ "type": "doc", "content": [
            { "type": "paragraph", "content": [{ "type": "text", "text": "text" }] }
        ] })
    );
}

#[test]
fn a_new_body_gets_the_card_of_the_kept_link_unless_refused() {
    let with_card = apply(
        &linked_post(),
        Edits::default(),
        &fields(&[]),
        &with_body(&source("")),
        Origin::Existing,
    )
    .unwrap();
    assert_eq!(body(&with_card)["content"][0]["type"], "packageDownload");
    let options = fields(&["--no-download-card"]);
    let without = apply(
        &linked_post(),
        Edits::default(),
        &options,
        &with_body(&source("")),
        Origin::Existing,
    )
    .unwrap();
    assert_eq!(body(&without), json!({ "type": "doc", "content": [] }));
}

#[test]
fn access_excerpt_and_title_follow_the_options() {
    let options = fields(&["--members-only", "--excerpt", "", "--promote"]);
    let edits = Edits { title: Some("New".to_owned()), community: None };
    let request =
        apply(&linked_post(), edits, &options, &Inputs::default(), Origin::Existing).unwrap();
    assert_eq!(request.access, PostAccess::Members);
    assert_eq!(request.excerpt, None);
    assert_eq!(request.title, "New");
    assert!(request.is_promoted);
}

#[test]
fn conflicting_switches_are_refused() {
    let both = Options::try_parse_from(["cdl", "--members-only", "--public"]);
    assert!(both.is_err());
    let unlink = Options::try_parse_from([
        "cdl",
        "--unlink-creation",
        "--variant",
        "00000000-0000-0000-0000-000000000004",
    ]);
    assert!(unlink.is_err());
}

#[test]
fn body_images_and_the_cover_file_use_the_uploaded_ids() {
    let cover = Uuid::from_u128(0xc0);
    let markdown = source("![Shot](shots/a.png \"First\")");
    let inputs = Inputs {
        markdown: Some(&markdown),
        media: [("shots/a.png".to_owned(), Uuid::from_u128(0xa).to_string())].into(),
        cover: Some(cover),
        ..Inputs::default()
    };
    let options = fields(&["--file", "post.md", "--cover-file", "cover.png", "--no-download-card"]);
    let request =
        apply(&linked_post(), Edits::default(), &options, &inputs, Origin::Existing).unwrap();
    assert_eq!(request.cover_media_asset_id, Some(cover));
    assert_eq!(
        body(&request),
        json!({ "type": "doc", "content": [{ "type": "figure", "attrs": {
            "mediaAssetId": "00000000-0000-0000-0000-00000000000a", "alt": "Shot", "caption": "First"
        } }] })
    );
}

#[test]
fn a_body_error_names_the_file_and_the_line() {
    let markdown = source("text\n\n# Title ![a](a.png)");
    let error = apply(
        &linked_post(),
        Edits::default(),
        &fields(&[]),
        &with_body(&markdown),
        Origin::Existing,
    )
    .unwrap_err();
    assert_eq!(error.exit_code(), 2);
    assert!(error.to_string().starts_with("post.md: line 3: an image cannot be part"), "{error}");
}

#[test]
fn the_cover_options_exclude_each_other() {
    let id = Uuid::from_u128(1).to_string();
    for both in
        [["--cover", &id, "--cover-file", "c.png"], ["--no-cover", "", "--cover-file", "c.png"]]
    {
        let arguments: Vec<&str> =
            std::iter::once("cdl").chain(both).filter(|a| !a.is_empty()).collect();
        assert!(Options::try_parse_from(arguments).is_err(), "{both:?}");
    }
}

#[test]
fn an_over_long_title_is_refused_before_the_call() {
    let edits = Edits { title: Some("x".repeat(257)), community: None };
    let error = apply(&linked_post(), edits, &fields(&[]), &Inputs::default(), Origin::Existing)
        .unwrap_err();
    assert_eq!(error.exit_code(), 2);
}

#[test]
fn the_new_save_fields_follow_the_options_and_keep_their_value_without_one() {
    let mut post = linked_post();
    post.tags = vec!["old".to_owned()];
    post.send_mail = false;
    let kept =
        apply(&post, Edits::default(), &fields(&[]), &Inputs::default(), Origin::Existing).unwrap();
    assert_eq!(
        (kept.tags.clone(), kept.send_mail, kept.comments_enabled),
        (post.tags.clone(), false, true)
    );
    let options = fields(&[
        "--tag",
        " release ",
        "--tag",
        "windows",
        "--tag",
        "Release",
        "--schedule",
        "2030-01-02T03:04:05.250+01:00",
        "--mail",
        "--no-comments",
        "--key",
        "release-1.4.0",
    ]);
    let request =
        apply(&post, Edits::default(), &options, &Inputs::default(), Origin::Existing).unwrap();
    assert_eq!(request.tags, ["release", "windows"]);
    assert_eq!(request.scheduled_publish_at.unwrap().unix_timestamp(), 1_893_549_845);
    assert!(request.send_mail && !request.comments_enabled);
    assert_eq!(request.key.value.as_deref(), Some("release-1.4.0"));
    let cleared = apply(
        &post,
        Edits::default(),
        &fields(&["--no-tags"]),
        &Inputs::default(),
        Origin::Existing,
    )
    .unwrap();
    assert_eq!(cleared.tags, Vec::<String>::new());
}

#[test]
fn tiers_need_a_members_only_post_that_requires_every_paywall_tier() {
    let lookups = Lookups { tier_ids: Some(vec!["101".to_owned()]), ..Lookups::default() };
    let inputs = Inputs { lookups: Some(&lookups), ..Inputs::default() };
    let public = apply(&linked_post(), Edits::default(), &fields(&[]), &inputs, Origin::Existing);
    assert!(public.unwrap_err().to_string().starts_with("only a members-only post requires tiers"));
    let members = fields(&["--members-only"]);
    let request =
        apply(&linked_post(), Edits::default(), &members, &inputs, Origin::Existing).unwrap();
    assert_eq!(request.required_tier_ids, ["101"]);
    let mut post = linked_post();
    post.body =
        r#"{"type":"doc","content":[{"type":"paywall","attrs":{"tierIds":["102"]}}]}"#.to_owned();
    let error = apply(&post, Edits::default(), &members, &inputs, Origin::Existing).unwrap_err();
    assert!(
        error.to_string().contains("the tier ID 102, which the post does not require"),
        "{error}"
    );
}
