//! Post bodies with media: upload order, the body nodes, and the refusals before the first upload.

use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::{
    COMMUNITY, GIF, MP4, PNG, POST, PUBLISHER, asset, calls, gateway, mount_community_read,
    mount_post_create, request_body, run, upload_publishers, write,
};
const DEVLOG: &str = "# Devlog\n\nThe new boss: ![Boss](shots/boss.png \"Phase two\") is here.\n\n\
                      ![Night](shots/night.png)\n![Fire](../fire.gif)\n\nhttps://youtu.be/xyz\n";

#[tokio::test]
async fn post_create_uploads_every_file_once_before_it_creates_and_saves_the_post() {
    let server = gateway().await;
    mount_post_create(&server).await;
    let root = tempfile::tempdir().unwrap();
    let markdown = write(&root.path().join("posts"), "devlog.md", DEVLOG.as_bytes());
    write(&root.path().join("posts"), "shots/boss.png", PNG);
    // The same bytes as the boss image: one upload for both.
    let cover = write(root.path(), "cover.png", PNG);
    write(&root.path().join("posts"), "shots/night.png", b"\x89PNG\r\n\x1a\nnight");
    write(root.path(), "fire.gif", GIF);
    let arguments = ["post", "create", "--community", COMMUNITY, "--title", "Devlog"];
    run(&server, &[&arguments[..], &["--file", &markdown, "--cover-file", &cover]].concat())
        .await
        .unwrap();
    assert_eq!(
        calls(&server).await,
        [
            &format!("GET /creators/v1/communities/{COMMUNITY}"),
            "POST /content/v1/media",
            "POST /content/v1/media",
            "POST /content/v1/media",
            "POST /creators/v1/posts",
            &format!("PUT /creators/v1/posts/{POST}"),
        ]
    );
    let held = Some(PUBLISHER.to_owned());
    assert_eq!(upload_publishers(&server).await, [held.clone(), held.clone(), held]);
    let requests = server.received_requests().await.unwrap();
    let upload = String::from_utf8_lossy(&requests[1].body);
    assert!(upload.contains(r#"name="file"; filename="boss.png""#), "{upload}");
    assert!(upload.contains("Content-Type: image/png"), "{upload}");
    let save = request_body(&server, &format!("PUT /creators/v1/posts/{POST}")).await;
    assert_eq!(save["coverMediaAssetId"], asset(1), "the cover reuses the boss upload");
    let body: Value = serde_json::from_str(save["body"].as_str().unwrap()).unwrap();
    assert_eq!(
        body["content"],
        json!([
            { "type": "heading", "attrs": { "level": 1 }, "content": [{ "type": "text", "text": "Devlog" }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "The new boss:" }] },
            { "type": "figure", "attrs": { "mediaAssetId": asset(1), "alt": "Boss", "caption": "Phase two" } },
            { "type": "paragraph", "content": [{ "type": "text", "text": "is here." }] },
            { "type": "gallery", "attrs": { "mediaAssetIds": [asset(2), asset(3)], "alts": ["Night", "Fire"] } },
            { "type": "embed", "attrs": { "url": "https://youtu.be/xyz" } },
        ])
    );
}

#[tokio::test]
async fn a_video_comment_uploads_the_video_and_saves_a_video_block() {
    let server = gateway().await;
    mount_post_create(&server).await;
    let root = tempfile::tempdir().unwrap();
    let markdown = write(root.path(), "post.md", b"Trailer:\n\n<!-- video clip.mp4 \"Boss\" -->");
    write(root.path(), "clip.mp4", MP4);
    let arguments = ["post", "create", "--community", COMMUNITY, "--title", "T", "--file"];
    run(&server, &[&arguments[..], &[&markdown]].concat()).await.unwrap();
    let requests = server.received_requests().await.unwrap();
    let upload = String::from_utf8_lossy(&requests[1].body);
    assert!(upload.contains(r#"filename="clip.mp4""#), "{upload}");
    assert!(upload.contains("Content-Type: video/mp4"), "{upload}");
    let save = request_body(&server, &format!("PUT /creators/v1/posts/{POST}")).await;
    let body: Value = serde_json::from_str(save["body"].as_str().unwrap()).unwrap();
    assert_eq!(
        body["content"][1],
        json!({ "type": "video", "attrs": { "mediaAssetId": asset(1), "caption": "Boss" } })
    );
}

#[tokio::test]
async fn a_bad_file_or_a_dry_run_sends_nothing() {
    let server = gateway().await;
    let root = tempfile::tempdir().unwrap();
    let markdown = write(
        root.path(),
        "post.md",
        b"![a](missing.png)\n\n![b](notes.txt)\n\n![c](big.png)\n\n![d](clip.mp4)\n\n\
          <!-- video a.png -->",
    );
    write(root.path(), "notes.txt", b"plain text");
    write(root.path(), "a.png", PNG);
    write(root.path(), "clip.mp4", MP4);
    write(root.path(), "big.png", PNG);
    let big = std::fs::OpenOptions::new().write(true).open(root.path().join("big.png")).unwrap();
    big.set_len(25 * 1024 * 1024 + 1).unwrap();
    let clip = root.path().join("clip.mp4").display().to_string();
    let arguments = ["post", "create", "--community", COMMUNITY, "--title", "T"];
    let arguments = [&arguments[..], &["--file", &markdown, "--cover-file", &clip]].concat();
    let error = run(&server, &arguments).await.unwrap_err();
    assert_eq!(error.exit_code(), 2);
    let message = error.to_string();
    assert!(
        message.starts_with("6 media files cannot be uploaded; nothing was changed"),
        "{message}"
    );
    let has = |place: &str, text: &str| {
        message.lines().any(|line| line.contains(place) && line.contains(text))
    };
    assert!(has("post.md line 1: ", "missing.png"), "{message}");
    assert!(has("post.md line 3: ", "not a PNG, JPEG"), "{message}");
    assert!(has("post.md line 5: ", "25 MiB"), "{message}");
    assert!(has("post.md line 7: ", "an MP4 video, and only an image fits here"), "{message}");
    assert!(has("post.md line 9: ", "a PNG image, not an MP4 or WebM video"), "{message}");
    assert!(has("--cover-file: ", "only an image fits here"), "{message}");

    let good = write(root.path(), "good.md", b"![a](a.png)");
    let dry_run = ["post", "create", "--community", COMMUNITY, "--title", "T", "--dry-run"];
    run(&server, &[&dry_run[..], &["--file", &good]].concat()).await.unwrap();
    let image_in_heading = write(root.path(), "heading.md", b"# A ![a](a.png)");
    let error =
        run(&server, &[&dry_run[..], &["--file", &image_in_heading]].concat()).await.unwrap_err();
    assert!(error.to_string().contains("heading.md: line 1: an image cannot be part of a heading"));
    assert!(calls(&server).await.is_empty(), "neither a refusal nor a dry run reaches the server");
}

#[tokio::test]
async fn a_full_storage_quota_stops_before_the_post_is_created() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/content/v1/media"))
        .respond_with(ResponseTemplate::new(402).set_body_json(json!({
            "planLimitReason": "storage-quota", "usedBytes": 1_048_576, "limitBytes": 1_048_576
        })))
        .mount(&server)
        .await;
    mount_community_read(&server).await;
    let root = tempfile::tempdir().unwrap();
    let markdown = write(root.path(), "post.md", b"![a](a.png)");
    write(root.path(), "a.png", PNG);
    let arguments =
        ["post", "create", "--community", COMMUNITY, "--title", "T", "--file", &markdown];
    let error = run(&server, &arguments).await.unwrap_err();
    assert_eq!(error.exit_code(), 7);
    assert!(error.to_string().contains("storage of your plan is full (1 MiB of 1 MiB used)"));
    assert_eq!(
        calls(&server).await,
        [format!("GET /creators/v1/communities/{COMMUNITY}"), "POST /content/v1/media".to_owned()]
    );
}

#[tokio::test]
async fn an_expired_sign_in_on_upload_is_exit_code_3() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/content/v1/media"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    let root = tempfile::tempdir().unwrap();
    let image = write(root.path(), "a.gif", GIF);
    let error = run(&server, &["media", "upload", &image]).await.unwrap_err();
    assert_eq!(error.exit_code(), 3);
}

#[tokio::test]
async fn media_upload_sends_each_distinct_file_once() {
    let server = gateway().await;
    let root = tempfile::tempdir().unwrap();
    let first = write(root.path(), "a.png", PNG);
    let copy = write(root.path(), "copy.png", PNG);
    let gif = write(root.path(), "b.gif", GIF);
    run(&server, &["media", "upload", &first, &copy, &gif]).await.unwrap();
    assert_eq!(calls(&server).await, ["POST /content/v1/media", "POST /content/v1/media"]);
    assert_eq!(upload_publishers(&server).await, [None, None], "the account holds them");
    let missing = root.path().join("none.png").display().to_string();
    let error = run(&server, &["media", "upload", &first, &missing]).await.unwrap_err();
    assert_eq!(error.exit_code(), 2);
    assert_eq!(calls(&server).await.len(), 2, "a missing file stops the whole command");
}

#[tokio::test]
async fn media_upload_with_a_publisher_uploads_in_its_name() {
    let server = gateway().await;
    let root = tempfile::tempdir().unwrap();
    let image = write(root.path(), "a.png", PNG);
    run(&server, &["media", "upload", "--publisher", PUBLISHER, &image]).await.unwrap();
    assert_eq!(upload_publishers(&server).await, [Some(PUBLISHER.to_owned())]);
}
