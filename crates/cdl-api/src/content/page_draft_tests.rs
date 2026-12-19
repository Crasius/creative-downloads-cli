use super::*;

const LINKS: &str = "00000000-0000-0000-0000-00000000000a";
const BODY: &str = "00000000-0000-0000-0000-00000000000b";
const GALLERY: &str = "00000000-0000-0000-0000-00000000000c";

/// The live page as the owner read of a creation sends it.
fn live_json() -> serde_json::Value {
    serde_json::json!({
        "id": "00000000-0000-0000-0000-000000000001",
        "publicDisplayName": "Forest Pack",
        "kind": "print3D",
        "coverTone": "teal",
        "shortDescription": "Trees for every season",
        "parts": [
            { "id": LINKS, "kind": "links", "region": "side", "position": 0, "version": 1,
              "payload": { "items": [{ "label": "Site", "url": "https://example.com" }] },
              "revision": null },
            { "id": BODY, "kind": "body", "region": "main", "position": 0, "version": 2,
              "payload": { "document": "{\"type\":\"doc\"}" }, "revision": null }
        ],
        "assets": {},
        "hasPageDraft": true,
        "pagePublishedAt": "2026-12-01T10:00:00+00:00",
        "form": "page",
        "isViewableByVisitors": true
    })
}

/// A page draft as the page draft read sends it, with the head and parts of the live page.
fn draft_json() -> serde_json::Value {
    let live = live_json();
    serde_json::json!({
        "revision": "r-7",
        "hasDraft": true,
        "savedAt": "2026-12-17T09:00:00+00:00",
        "head": {
            "publicDisplayName": live["publicDisplayName"],
            "kind": live["kind"],
            "coverTone": live["coverTone"],
            "shortDescription": live["shortDescription"]
        },
        "headRevision": "h-3",
        "parts": live["parts"],
        "assets": {}
    })
}

fn plan(live: serde_json::Value, draft: serde_json::Value) -> PagePlan {
    let live: LivePage = serde_json::from_value(live).unwrap();
    let draft: PageDraft = serde_json::from_value(draft).unwrap();
    PagePlan::between(&live, &draft)
}

#[test]
fn a_draft_like_the_live_page_has_no_changes() {
    let mut draft = draft_json();
    // The place of a part, its revision and the order of payload keys do not count.
    draft["parts"][0]["region"] = serde_json::json!("main");
    draft["parts"][0]["position"] = serde_json::json!(3);
    draft["parts"][0]["revision"] = serde_json::json!("p-1");
    draft["parts"][0]["payload"]["items"][0] =
        serde_json::json!({ "url": "https://example.com", "label": "Site" });
    draft["head"]["publicDisplayName"] = serde_json::json!(" Forest Pack ");

    assert!(plan(live_json(), draft).is_empty());
}

#[test]
fn without_a_draft_nothing_changes() {
    let mut draft = draft_json();
    draft["hasDraft"] = serde_json::json!(false);
    draft["head"]["kind"] = serde_json::json!("game");

    assert!(plan(live_json(), draft).is_empty());
}

#[test]
fn lists_the_head_fields_that_differ_with_before_and_after() {
    let mut draft = draft_json();
    draft["head"]["publicDisplayName"] = serde_json::json!("Forest Pack II");
    draft["head"]["kind"] = serde_json::json!("game");
    draft["head"]["coverTone"] = serde_json::json!("plum");
    draft["head"]["shortDescription"] = serde_json::json!("");

    assert_eq!(
        plan(live_json(), draft).head,
        vec![
            HeadChange::PublicDisplayName {
                before: Some("Forest Pack".to_owned()),
                after: Some("Forest Pack II".to_owned()),
            },
            HeadChange::Kind { before: CreationKind::Print3D, after: CreationKind::Game },
            HeadChange::CoverTone { before: CoverTone::Teal, after: CoverTone::Plum },
            HeadChange::ShortDescription {
                before: "Trees for every season".to_owned(),
                after: String::new(),
            },
        ]
    );
}

#[test]
fn lists_added_changed_and_removed_parts_by_id() {
    let mut draft = draft_json();
    draft["parts"] = serde_json::json!([
        { "id": LINKS, "kind": "links", "region": "side", "position": 0, "version": 1,
          "payload": { "items": [] }, "revision": "p-1" },
        { "id": GALLERY, "kind": "gallery", "region": "showcase", "position": 0, "version": 1,
          "payload": { "items": [] }, "revision": "p-2" }
    ]);

    let changes: Vec<(String, PartChangeKind)> = plan(live_json(), draft)
        .parts
        .into_iter()
        .map(|part| (format!("{} {}", part.kind, part.id), part.change))
        .collect();
    assert_eq!(
        changes,
        vec![
            (format!("links {LINKS}"), PartChangeKind::Changed),
            (format!("gallery {GALLERY}"), PartChangeKind::Added),
            (format!("body {BODY}"), PartChangeKind::Removed),
        ]
    );
}

#[test]
fn writes_the_plan_with_the_field_names_of_the_server() {
    let mut draft = draft_json();
    draft["head"]["kind"] = serde_json::json!("game");

    assert_eq!(
        serde_json::to_value(plan(live_json(), draft)).unwrap(),
        serde_json::json!({
            "head": [{ "field": "kind", "before": "print3D", "after": "game" }],
            "parts": []
        })
    );
}
