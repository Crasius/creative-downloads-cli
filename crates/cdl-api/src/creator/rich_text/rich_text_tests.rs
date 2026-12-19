//! Conversion cases. Every produced document also passes [`assert_schema_valid`].

use serde_json::{Value, json};
use uuid::Uuid;

use super::schema_check::assert_schema_valid;
use super::{
    DOWNLOAD_MARKER, DownloadCard, MediaIds, PAYWALL_MARKER, PostBlocks, document_to_markdown,
    markdown_to_post_body,
};

/// Converts without local images, for the cases that have none.
fn markdown_to_document(source: &str) -> cdl_core::Result<Value> {
    super::markdown_to_document(source, &MediaIds::new())
}

fn text(value: &str) -> Value {
    json!({ "type": "text", "text": value })
}

fn marked(value: &str, marks: Value) -> Value {
    let mut node = text(value);
    node["marks"] = marks;
    node
}

fn with_content(kind: &str, content: Value) -> Value {
    let mut node = json!({ "type": kind });
    node["content"] = content;
    node
}

fn paragraph(content: Value) -> Value {
    with_content("paragraph", content)
}

fn doc(content: Value) -> Value {
    with_content("doc", content)
}

fn check_base_cases(cases: Vec<(&str, &str, Value)>) {
    for (name, markdown, expected) in cases {
        let document =
            markdown_to_document(markdown).unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(document, expected, "{name}");
        assert_schema_valid(&document, false);
    }
}

#[test]
fn converts_inline_markdown() {
    let cases: Vec<(&str, &str, Value)> = vec![
        ("empty input", "", doc(json!([]))),
        ("paragraph", "Hello world", doc(json!([paragraph(json!([text("Hello world")]))]))),
        ("soft break joins lines", "one\ntwo", doc(json!([paragraph(json!([text("one two")]))]))),
        (
            "hard break",
            "one  \ntwo",
            doc(json!([paragraph(json!([text("one"), { "type": "hardBreak" }, text("two")]))])),
        ),
        (
            "heading levels map deeper headings to 3",
            "# One\n\n### Three\n\n###### Six",
            doc(json!([
                { "type": "heading", "attrs": { "level": 1 }, "content": [text("One")] },
                { "type": "heading", "attrs": { "level": 3 }, "content": [text("Three")] },
                { "type": "heading", "attrs": { "level": 3 }, "content": [text("Six")] },
            ])),
        ),
        (
            "bold, italic and nested emphasis",
            "**b** *i* ***bi***",
            doc(json!([paragraph(json!([
                marked("b", json!([{ "type": "bold" }])),
                text(" "),
                marked("i", json!([{ "type": "italic" }])),
                text(" "),
                marked("bi", json!([{ "type": "italic" }, { "type": "bold" }])),
            ]))])),
        ),
        (
            "inline code drops the surrounding marks",
            "**a `x` b**",
            doc(json!([paragraph(json!([
                marked("a ", json!([{ "type": "bold" }])),
                marked("x", json!([{ "type": "code" }])),
                marked(" b", json!([{ "type": "bold" }])),
            ]))])),
        ),
        (
            "safe links keep their address",
            "[site](https://example.com) [path](/c/x) <me@example.com>",
            doc(json!([paragraph(json!([
                marked(
                    "site",
                    json!([{ "type": "link", "attrs": { "href": "https://example.com" } }])
                ),
                text(" "),
                marked("path", json!([{ "type": "link", "attrs": { "href": "/c/x" } }])),
                text(" "),
                marked(
                    "me@example.com",
                    json!([{ "type": "link", "attrs": { "href": "mailto:me@example.com" } }])
                ),
            ]))])),
        ),
        (
            "links the reader would not render become plain text",
            "[x](javascript:alert(1)) [y](docs/a.md) [z](//evil.example)",
            doc(json!([paragraph(json!([text("x y z")]))])),
        ),
        (
            "strikethrough keeps its tildes",
            "~~old~~ new",
            doc(json!([paragraph(json!([text("~~old~~ new")]))])),
        ),
    ];
    check_base_cases(cases);
}

#[test]
fn converts_block_markdown() {
    let cases: Vec<(&str, &str, Value)> = vec![
        (
            "tight bullet list gets paragraphs",
            "- one\n- two",
            doc(json!([{ "type": "bulletList", "content": [
                { "type": "listItem", "content": [paragraph(json!([text("one")]))] },
                { "type": "listItem", "content": [paragraph(json!([text("two")]))] },
            ] }])),
        ),
        (
            "ordered list keeps a start other than 1",
            "3. three\n4. four",
            doc(json!([{ "type": "orderedList", "attrs": { "start": 3 }, "content": [
                { "type": "listItem", "content": [paragraph(json!([text("three")]))] },
                { "type": "listItem", "content": [paragraph(json!([text("four")]))] },
            ] }])),
        ),
        (
            "nested list and empty item",
            "- a\n  - b\n-",
            doc(json!([{ "type": "bulletList", "content": [
                { "type": "listItem", "content": [
                    paragraph(json!([text("a")])),
                    { "type": "bulletList", "content": [
                        { "type": "listItem", "content": [paragraph(json!([text("b")]))] },
                    ] },
                ] },
                { "type": "listItem", "content": [{ "type": "paragraph" }] },
            ] }])),
        ),
        (
            "list item that starts with a code block",
            "- ```\n  x\n  ```",
            doc(json!([{ "type": "bulletList", "content": [
                { "type": "listItem", "content": [
                    { "type": "paragraph" },
                    { "type": "codeBlock", "content": [text("x")] },
                ] },
            ] }])),
        ),
        (
            "blockquote",
            "> quoted\n>\n> > deeper",
            doc(json!([{ "type": "blockquote", "content": [
                paragraph(json!([text("quoted")])),
                { "type": "blockquote", "content": [paragraph(json!([text("deeper")]))] },
            ] }])),
        ),
    ];
    check_base_cases(cases);
}

#[test]
fn converts_code_rules_and_html() {
    let cases: Vec<(&str, &str, Value)> = vec![
        (
            "fenced code block with language",
            "```rust ignore\nfn main() {}\n```",
            doc(json!([{
                "type": "codeBlock",
                "attrs": { "language": "rust" },
                "content": [text("fn main() {}")],
            }])),
        ),
        ("empty code block has no text node", "```\n```", doc(json!([{ "type": "codeBlock" }]))),
        (
            "indented code block",
            "    let x = 1;\n    let y = 2;",
            doc(json!([{ "type": "codeBlock", "content": [text("let x = 1;\nlet y = 2;")] }])),
        ),
        (
            "horizontal rule",
            "a\n\n---\n\nb",
            doc(json!([
                paragraph(json!([text("a")])),
                { "type": "horizontalRule" },
                paragraph(json!([text("b")])),
            ])),
        ),
        (
            "comments disappear",
            "<!-- note -->\n\ntext",
            doc(json!([paragraph(json!([text("text")]))])),
        ),
        (
            "raw html stays as literal text",
            "<div>\nhi\n</div>",
            doc(json!([paragraph(json!([
                text("<div>"),
                { "type": "hardBreak" },
                text("hi"),
                { "type": "hardBreak" },
                text("</div>"),
            ]))])),
        ),
        (
            "inline html stays as literal text",
            "a <b>c</b>",
            doc(json!([paragraph(json!([text("a <b>c</b>")]))])),
        ),
    ];
    check_base_cases(cases);
}

/// The blocks of a post that links `card` and offers no tiers.
pub(super) fn blocks(card: Option<DownloadCard>) -> PostBlocks<'static> {
    PostBlocks { card, ..PostBlocks::default() }
}

pub(super) fn card() -> DownloadCard {
    DownloadCard { creation: Uuid::from_u128(1), variant: Some(Uuid::from_u128(2)), package: None }
}

pub(super) fn card_node() -> Value {
    json!({ "type": "packageDownload", "attrs": {
        "projectId": "00000000-0000-0000-0000-000000000001",
        "variantId": "00000000-0000-0000-0000-000000000002",
    } })
}

#[test]
fn places_the_post_blocks() {
    let cases: Vec<(&str, String, Option<DownloadCard>, Value)> = vec![
        (
            "paywall marker",
            format!("free\n\n{PAYWALL_MARKER}\n\npaid"),
            None,
            doc(json!([
                paragraph(json!([text("free")])),
                { "type": "paywall" },
                paragraph(json!([text("paid")])),
            ])),
        ),
        (
            "paywall marker directly below a paragraph",
            "free\n<!--  PAYWALL -->\npaid".to_owned(),
            None,
            doc(json!([
                paragraph(json!([text("free")])),
                { "type": "paywall" },
                paragraph(json!([text("paid")])),
            ])),
        ),
        (
            "download marker places the card",
            format!("{DOWNLOAD_MARKER}\n\nnotes"),
            Some(card()),
            doc(json!([card_node(), paragraph(json!([text("notes")]))])),
        ),
        (
            "card goes to the end without a marker",
            "notes".to_owned(),
            Some(card()),
            doc(json!([paragraph(json!([text("notes")])), card_node()])),
        ),
        ("card alone", String::new(), Some(card()), doc(json!([card_node()]))),
        (
            "two paywalls make two zones",
            format!("{PAYWALL_MARKER}\n\na\n\n{PAYWALL_MARKER}"),
            None,
            doc(
                json!([{ "type": "paywall" }, paragraph(json!([text("a")])), { "type": "paywall" }]),
            ),
        ),
    ];
    for (name, markdown, card, expected) in cases {
        let document = markdown_to_post_body(&markdown, blocks(card), &MediaIds::new())
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(document, expected, "{name}");
        assert_schema_valid(&document, true);
    }
}

#[test]
fn refuses_misplaced_markers() {
    let post_cases: Vec<(&str, String, Option<DownloadCard>)> = vec![
        ("nested paywall", format!("- item\n\n  {PAYWALL_MARKER}"), None),
        ("paywall in a quote", format!("> {PAYWALL_MARKER}"), None),
        ("inline paywall", format!("text {PAYWALL_MARKER}"), None),
        ("download without a creation", DOWNLOAD_MARKER.to_owned(), None),
    ];
    for (name, markdown, card) in post_cases {
        let error =
            markdown_to_post_body(&markdown, blocks(card), &MediaIds::new()).expect_err(name);
        assert_eq!(error.exit_code(), 2, "{name} is an input error");
    }
    let error = markdown_to_document(PAYWALL_MARKER).expect_err("paywall outside a post");
    assert_eq!(error.exit_code(), 2);
}

#[test]
fn refuses_documents_above_the_server_limits() {
    let deep = ">".repeat(70) + " deep";
    assert_eq!(markdown_to_document(&deep).expect_err("too deep").exit_code(), 2);
    let many = "a\n\n".repeat(5_001);
    assert_eq!(markdown_to_document(&many).expect_err("too many blocks").exit_code(), 2);
}

#[test]
fn markdown_export_converts_back_to_the_same_document() {
    let source = format!(
        "# Title\n\nSome **bold**, *italic*, `code` and [a link](https://example.com).\\\nNext line \
         with a \\* star.\n\n- one\n- two\n  1. nested\n\n> quote\n\n```rust\nfn x() {{}}\n```\n\n\
         ---\n\n{PAYWALL_MARKER}\n\n{DOWNLOAD_MARKER}\n"
    );
    let none = MediaIds::new();
    let document = markdown_to_post_body(&source, blocks(Some(card())), &none).unwrap();
    let exported = document_to_markdown(&document);
    let again = markdown_to_post_body(&exported, blocks(Some(card())), &none).unwrap();
    assert_eq!(again, document, "exported:\n{exported}");
}
