//! [`assert_schema_valid`]: every conversion test checks the documents it produces with the schema
//! check of `schema.rs`, and that the converter writes the media attributes the reader expects
//! (an `alt` and a `caption` on a figure, a `caption` on a video, `alts` on a gallery).

use serde_json::Value;

pub(super) fn assert_schema_valid(document: &Value, post: bool) {
    if let Err(problem) = super::schema::validate(document, post) {
        panic!("{problem}\n{document:#}");
    }
    assert_media_attributes(document);
}

fn assert_media_attributes(node: &Value) {
    let attrs = &node["attrs"];
    match node["type"].as_str() {
        Some("figure") => assert!(attrs["alt"].is_string() && attrs["caption"].is_string()),
        Some("video") => assert!(attrs["caption"].is_string()),
        Some("gallery") => assert!(attrs["alts"].is_array()),
        _ => {}
    }
    for child in node["content"].as_array().into_iter().flatten() {
        assert_media_attributes(child);
    }
}
