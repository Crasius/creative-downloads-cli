//! Images, galleries, videos and embeds: the Markdown forms of `media.rs`, the refusals with
//! their line, and the round trip through the export, also for blocks that the web editor made.

use serde_json::{Value, json};
use uuid::Uuid;

use super::schema_check::assert_schema_valid;
use super::{
    MediaIds, MediaReference, PostBlocks, document_to_markdown, markdown_to_document,
    markdown_to_post_body, media_references,
};
use crate::content::media::MediaKind;

const CAT: &str = "00000000-0000-0000-0000-0000000000ca";
const DOG: &str = "00000000-0000-0000-0000-0000000000d0";
const STUDIO: &str = "00000000-0000-0000-0000-00000000005d";
const CLIP: &str = "00000000-0000-0000-0000-0000000000c1";

fn media() -> MediaIds {
    MediaIds::from([
        ("img/cat.png".to_owned(), CAT.to_owned()),
        ("../dog.gif".to_owned(), DOG.to_owned()),
        ("clips/boss.mp4".to_owned(), CLIP.to_owned()),
    ])
}

fn convert(markdown: &str) -> Value {
    let document = markdown_to_document(markdown, &media())
        .unwrap_or_else(|error| panic!("{markdown}: {error}"));
    assert_schema_valid(&document, false);
    document
}

fn content(markdown: &str) -> Value {
    convert(markdown)["content"].clone()
}

fn refusal(markdown: &str) -> String {
    let error = markdown_to_document(markdown, &media()).expect_err(markdown);
    assert_eq!(error.exit_code(), 2, "{markdown} is an input error");
    error.to_string()
}

fn figure(id: &str, alt: &str, caption: &str) -> Value {
    json!({ "type": "figure", "attrs": { "mediaAssetId": id, "alt": alt, "caption": caption } })
}

fn video(id: &str, caption: &str) -> Value {
    json!({ "type": "video", "attrs": { "mediaAssetId": id, "caption": caption } })
}

fn paragraph(text: &str) -> Value {
    json!({ "type": "paragraph", "content": [{ "type": "text", "text": text }] })
}

#[test]
fn an_image_on_its_own_line_is_a_figure_with_alt_and_caption() {
    assert_eq!(
        content("![A *cat*](img/cat.png \"Our cat\")"),
        json!([figure(CAT, "A cat", "Our cat")])
    );
    let uploaded = format!("![](/media/{STUDIO})");
    assert_eq!(content(&uploaded), json!([figure(STUDIO, "", "")]));
}

#[test]
fn an_image_inside_text_is_lifted_out_in_source_order() {
    assert_eq!(
        content("Before ![a](img/cat.png) after\nmore ![b](../dog.gif)"),
        json!([
            paragraph("Before"),
            figure(CAT, "a", ""),
            paragraph("after more"),
            figure(DOG, "b", ""),
        ])
    );
}

#[test]
fn an_image_in_a_list_item_stays_in_the_item() {
    assert_eq!(
        content("- ![a](img/cat.png)\n- text"),
        json!([{ "type": "bulletList", "content": [
            { "type": "listItem", "content": [{ "type": "paragraph" }, figure(CAT, "a", "")] },
            { "type": "listItem", "content": [paragraph("text")] },
        ] }])
    );
}

#[test]
fn images_on_neighbouring_lines_are_one_gallery() {
    let markdown = format!("![a](img/cat.png)\n![](/media/{STUDIO})  \n![c](../dog.gif)");
    assert_eq!(
        content(&markdown),
        json!([{ "type": "gallery", "attrs": {
            "mediaAssetIds": [CAT, STUDIO, DOG], "alts": ["a", "", "c"]
        } }])
    );
    let separate = content("![a](img/cat.png)\n\n![b](../dog.gif)");
    assert_eq!(separate, json!([figure(CAT, "a", ""), figure(DOG, "b", "")]));
}

#[test]
fn a_gallery_image_with_a_caption_is_refused_with_its_line() {
    let message = refusal("text\n\n![a](img/cat.png \"cap\")\n![b](../dog.gif)");
    assert!(message.starts_with("line 3:"), "{message}");
    assert!(message.contains("blank line"), "{message}");
}

#[test]
fn a_bare_web_address_is_an_embed_and_the_marker_adds_a_title() {
    assert_eq!(
        content(
            "https://youtu.be/xyz\n\n<!-- embed https://example.com/a \"A \\\"quoted\\\" title\" -->"
        ),
        json!([
            { "type": "embed", "attrs": { "url": "https://youtu.be/xyz" } },
            { "type": "embed", "attrs": {
                "url": "https://example.com/a", "title": "A \"quoted\" title"
            } },
        ])
    );
    assert_eq!(content("see https://youtu.be/xyz"), json!([paragraph("see https://youtu.be/xyz")]));
    assert_eq!(content("https\\://youtu.be/xyz"), json!([paragraph("https://youtu.be/xyz")]));
    assert_eq!(content("- https://youtu.be/xyz")[0]["type"], "bulletList");
}

#[test]
fn a_video_comment_is_a_video_block_with_an_optional_caption() {
    let markdown = format!(
        "<!-- video clips/boss.mp4 \"The \\\"boss\\\" fight\" -->\n\n<!-- video /media/{STUDIO} -->\n\n\
         - item\n\n  <!-- video clips/boss.mp4 -->"
    );
    let blocks = content(&markdown);
    assert_eq!(blocks[0], video(CLIP, "The \"boss\" fight"));
    assert_eq!(blocks[1], video(STUDIO, ""));
    assert_eq!(blocks[2]["content"][0]["content"][1], video(CLIP, ""));
}

#[test]
fn misplaced_and_foreign_images_are_refused_with_their_line() {
    let cases = [
        ("# Title ![a](img/cat.png)", "line 1: an image cannot be part of a heading"),
        ("a\n\n[![a](img/cat.png)](https://x.test)", "line 3: an image inside a link"),
        ("a\nb\n![a](https://cdn.test/a.png)", "line 3: the image https://cdn.test/a.png"),
        ("![a](unknown.png)", "line 1: the image unknown.png has no uploaded file"),
        ("<!-- embed javascript:alert(1) -->", "line 1: an embed needs an http or https"),
        ("<!-- embed https://x.test title -->", "line 1: the title of an embed goes in"),
        ("text <!-- embed https://x.test -->", "line 1: an embed or video comment must stand"),
        ("text <!-- video clips/boss.mp4 -->", "line 1: an embed or video comment must stand"),
        ("<!-- video other.mp4 -->", "line 1: the video other.mp4 has no uploaded file"),
        ("<!-- video clips/boss.mp4 caption -->", "line 1: the caption of a video goes in"),
        ("<!-- video -->", "line 1: a video needs a file"),
    ];
    for (markdown, expected) in cases {
        let message = refusal(markdown);
        assert!(message.contains(expected), "{markdown}: {message}");
    }
}

#[test]
fn media_references_list_the_local_files_with_their_lines_and_kinds() {
    let source = format!(
        "intro\n\n![a](img/cat.png)\n![b](/media/{STUDIO})\n\ntext ![c](<C:\\shots\\c d.png>)\n\n\
         <!-- video clips/boss.mp4 \"Boss\" -->\n\n<!-- video /media/{STUDIO} -->"
    );
    let reference = |destination: &str, line, kind| MediaReference {
        destination: destination.to_owned(),
        line,
        kind,
    };
    assert_eq!(
        media_references(&source).unwrap(),
        vec![
            reference("img/cat.png", 3, MediaKind::Image),
            reference("C:\\shots\\c d.png", 6, MediaKind::Image),
            reference("clips/boss.mp4", 8, MediaKind::Video),
        ]
    );
    let error = media_references(
        "![a](http://x.test/a.png)\n\n![b](data:image/png;base64,AA)\n\n![]()\n\n\
         <!-- video https://x.test/a.mp4 -->\n\n<!-- video a.mp4 caption -->",
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("line 1: the image http://x.test/a.png"), "{error}");
    assert!(error.contains("line 3: the image data:"), "{error}");
    assert!(error.contains("line 5: the image has no address"), "{error}");
    assert!(error.contains("line 7: the video https://x.test/a.mp4"), "{error}");
    assert!(error.contains("line 9: the caption of a video"), "{error}");
}

#[test]
fn post_bodies_take_media_next_to_the_post_blocks() {
    let document = markdown_to_post_body(
        "![a](img/cat.png)\n\n<!-- paywall -->\n\nhttps://x.test",
        PostBlocks::default(),
        &media(),
    )
    .unwrap();
    assert_schema_valid(&document, true);
    let kinds: Vec<&str> = document["content"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["type"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["figure", "paywall", "embed"]);
}

/// A body as the web editor saves it: every media block with its full attributes.
fn studio_body() -> Value {
    json!({ "type": "doc", "content": [
        paragraph("Intro"),
        figure(STUDIO, "A [tricky] *alt*", "Caption with \"quotes\" and \\"),
        figure(CAT, "", ""),
        { "type": "gallery", "attrs": { "mediaAssetIds": [CAT, DOG, STUDIO], "alts": ["one", "", "three"] } },
        { "type": "embed", "attrs": { "url": "https://youtu.be/xyz" } },
        { "type": "embed", "attrs": { "url": "https://example.com/v", "title": "Trailer -- final" } },
        video(CLIP, "A \"tricky\" caption"),
        video(STUDIO, ""),
        paragraph("https://plain.test/link"),
        { "type": "bulletList", "content": [
            { "type": "listItem", "content": [paragraph("item"), figure(DOG, "nested", "")] },
        ] },
    ] })
}

#[test]
fn the_export_converts_back_to_the_same_media_blocks() {
    let body = studio_body();
    let exported = document_to_markdown(&body);
    assert!(exported.contains(&format!("![one](/media/{CAT})\n![](/media/{DOG})")), "{exported}");
    let caption = format!("<!-- video /media/{CLIP} \"A \\\"tricky\\\" caption\" -->");
    assert!(exported.contains(&caption), "{exported}");
    assert!(exported.contains(&format!("<!-- video /media/{STUDIO} -->")), "{exported}");
    let again = markdown_to_post_body(&exported, PostBlocks::default(), &MediaIds::new())
        .unwrap_or_else(|error| panic!("{error}\n{exported}"));
    assert_eq!(again, body, "exported:\n{exported}");
    assert_schema_valid(&again, true);
}

#[test]
fn a_one_image_gallery_comes_back_as_a_figure() {
    let gallery = json!({ "type": "doc", "content": [
        { "type": "gallery", "attrs": { "mediaAssetIds": [CAT], "alts": [] } },
    ] });
    let again = markdown_to_document(&document_to_markdown(&gallery), &MediaIds::new()).unwrap();
    assert_eq!(again["content"], json!([figure(CAT, "", "")]));
    assert!(Uuid::parse_str(CAT).is_ok());
}
