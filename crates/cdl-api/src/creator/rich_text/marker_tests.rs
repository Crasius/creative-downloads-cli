//! The marker attributes of post bodies: paywall tiers, the download card of the publish result,
//! the needs scan and the schema check of a JSON body.

use serde_json::{Value, json};
use uuid::Uuid;

use super::rich_text_tests::{blocks, card, card_node};
use super::schema_check::assert_schema_valid;
use super::{
    DownloadCard, MarkerNeeds, MediaIds, PostBlocks, Tier, check_post_body, document_to_markdown,
    markdown_to_post_body, marker_needs, paywall_tier_ids,
};

fn tiers() -> Vec<Tier> {
    vec![
        Tier { id: "101".to_owned(), title: "Builder".to_owned() },
        Tier { id: "102".to_owned(), title: "Studio".to_owned() },
    ]
}

fn convert(source: &str, blocks: PostBlocks<'_>) -> cdl_core::Result<Value> {
    markdown_to_post_body(source, blocks, &MediaIds::new())
}

#[test]
fn a_paywall_names_its_tiers_by_title_in_any_case_or_by_id() {
    let tiers = tiers();
    let with_tiers = PostBlocks { tiers: &tiers, ..PostBlocks::default() };
    let document = convert(
        "free\n\n<!-- paywall tiers=\"builder, 102\" -->\n\npaid\n\n<!-- paywall -->\n\nall",
        with_tiers,
    )
    .unwrap();
    let content = document["content"].as_array().unwrap();
    assert_eq!(content[1], json!({ "type": "paywall", "attrs": { "tierIds": ["101", "102"] } }));
    assert_eq!(content[3], json!({ "type": "paywall" }));
    assert_eq!(paywall_tier_ids(&document), ["101", "102"]);
    assert_schema_valid(&document, true);
    let exported = document_to_markdown(&document);
    assert!(exported.contains("<!-- paywall tiers=\"101, 102\" -->"), "{exported}");
    assert_eq!(convert(&exported, with_tiers).unwrap(), document, "{exported}");
}

#[test]
fn an_unknown_tier_is_a_usage_error_that_lists_the_tiers() {
    let tiers = tiers();
    let error = convert(
        "<!-- paywall tiers=\"Gold\" -->",
        PostBlocks { tiers: &tiers, ..PostBlocks::default() },
    )
    .unwrap_err();
    assert_eq!(error.exit_code(), 2);
    assert_eq!(
        error.to_string(),
        "line 1: the paywall names the tier \"Gold\", which is unknown; the tiers of the \
         community are: Builder, Studio"
    );
}

#[test]
fn package_last_places_the_card_of_the_publish_result() {
    let latest = DownloadCard {
        creation: Uuid::from_u128(1),
        variant: Some(Uuid::from_u128(2)),
        package: Some(Uuid::from_u128(3)),
    };
    let both = PostBlocks { card: Some(card()), latest: Some(latest), tiers: &[] };
    let document = convert("<!-- download package=\"last\" -->\n\nnotes", both).unwrap();
    let content = document["content"].as_array().unwrap();
    assert_eq!(content.len(), 2, "no linked card at the end: the body places a card");
    assert_eq!(content[0]["attrs"]["packageId"], "00000000-0000-0000-0000-000000000003");
    let linked = convert("<!-- download -->", both).unwrap();
    assert_eq!(linked["content"][0], card_node());
    let error = convert("<!-- download package=\"last\" -->", blocks(None)).unwrap_err();
    assert!(error.to_string().contains("needs the result file of `cdl publish`"), "{error}");
}

#[test]
fn a_marker_with_a_wrong_attribute_is_a_usage_error() {
    let cases = [
        "<!-- paywall tier=\"Builder\" -->",
        "<!-- paywall tiers=Builder -->",
        "<!-- paywall tiers=\"\" -->",
        "<!-- paywall tiers=\"Builder -->",
        "<!-- download package=\"first\" -->",
        "<!-- download creation=\"x\" -->",
    ];
    for source in cases {
        let error = convert(source, blocks(Some(card()))).expect_err(source);
        assert_eq!(error.exit_code(), 2, "{source}");
        assert!(error.to_string().starts_with("line 1: "), "{source}: {error}");
    }
}

#[test]
fn the_needs_scan_finds_tiers_and_the_publish_result() {
    let none =
        marker_needs("<!-- paywall -->\n\n<!-- download -->\n\n`<!-- paywall tiers=\"a\" -->`");
    assert_eq!(none, MarkerNeeds::default());
    let both =
        marker_needs("<!-- paywall tiers=\"a\" -->\n\ntext\n\n<!-- download package=\"last\" -->");
    assert_eq!(both, MarkerNeeds { tiers: true, latest_package: true });
}

#[test]
fn a_json_body_passes_the_schema_check_of_the_server_rules() {
    let valid = json!({ "type": "doc", "content": [
        { "type": "paragraph", "content": [{ "type": "text", "text": "Hi", "marks": [{ "type": "bold" }] }] },
        { "type": "paywall", "attrs": { "tierIds": ["101"] } },
        { "type": "gallery", "attrs": { "mediaAssetIds": [Uuid::from_u128(1)], "alts": [""], "layout": "hero" } },
        { "type": "specSheet", "attrs": { "rows": [] } },
    ] });
    check_post_body(&valid).unwrap();
    let invalid = [
        (json!({ "type": "paragraph" }), "root"),
        (
            json!({ "type": "doc", "content": [{ "type": "table" }] }),
            "content[0]: the node type \"table\"",
        ),
        (
            json!({ "type": "doc", "content": [{ "type": "blockquote", "content": [{ "type": "paywall" }] }] }),
            "content[0].content[0]: a paywall block is allowed only at the top level",
        ),
        (
            json!({ "type": "doc", "content": [{ "type": "heading", "attrs": { "level": 4 } }] }),
            "heading level",
        ),
        (
            json!({ "type": "doc", "content": [{ "type": "figure", "attrs": { "mediaAssetId": "x" } }] }),
            "GUID",
        ),
        (
            json!({ "type": "doc", "content": [{ "type": "paywall", "attrs": { "tierIds": "101" } }] }),
            "tierIds",
        ),
        (
            json!({ "type": "doc", "content": [{ "type": "paragraph", "content": [
                { "type": "text", "text": "x", "marks": [{ "type": "code" }, { "type": "bold" }] }
            ] }] }),
            "the code mark excludes",
        ),
    ];
    for (document, expected) in invalid {
        let error = check_post_body(&document).unwrap_err();
        assert_eq!(error.exit_code(), 2);
        assert!(error.to_string().contains(expected), "{error} should name {expected}");
    }
}
