//! Inline media: the images and videos of post bodies, and the images of galleries, covers and
//! profile pictures.
//!
//! `POST /content/v1/media` takes one file in the multipart field `file` and answers with the
//! `assetId` that every media field of the Creator service stores (`figure.mediaAssetId`,
//! `gallery.mediaAssetIds`, `video.mediaAssetId`, `coverMediaAssetId`, `thumbnailMediaAssetId`,
//! `avatarMediaAssetId`, gallery `imageMediaAssetIds`).
//!
//! The optional field `publisherId` names the holder of the upload. A post, a community or a
//! profile only keeps media that its publisher holds, so the commands that save one upload in
//! the name of that publisher. Without the field the account holds the upload.
//! The backend stores the bytes as they are, so an animated GIF stays animated, and it refuses a
//! file whose first bytes do not match the declared type. [`check`] runs that test and the size
//! limit before the upload, so a wrong file fails without a transfer.
//!
//! This is another pipeline than the creation images of [`super::images`]: those use the field
//! `image`, refuse GIF and convert to WebP, and their blob IDs are not valid media IDs.
//!
//! An upload that no saved post, community or profile references is deleted after
//! [`UNREFERENCED_GRACE_DAYS`] days. A command therefore uploads and saves in one run.
//!
//! The API offers no lookup of an upload by its content. To use a file
//! again that a post holds already, [`read`] fetches the stored bytes with the view grant that the
//! editor view of the post carries; the caller compares length and hash with the local file.

#![warn(clippy::string_slice, clippy::indexing_slicing)]

use std::fmt;

use cdl_core::{ApiClient, CliError, Result, Service};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

mod container;

/// The size limit of the backend per image.
pub const MAX_IMAGE_BYTES: u64 = 25 * 1024 * 1024;

/// The size limit of the backend per video. The gateway refuses a request body above 100 MB.
pub const MAX_VIDEO_BYTES: u64 = 90 * 1024 * 1024;

/// The largest file of any format; [`check`] applies the limit of the format.
pub const MAX_MEDIA_BYTES: u64 = MAX_VIDEO_BYTES;

/// The days after which the backend deletes an upload that nothing references.
pub const UNREFERENCED_GRACE_DAYS: u32 = 7;

/// How many leading bytes [`MediaFormat::sniff`] reads. Encoders write the compatible brands of
/// an MP4 file and the document type of a `WebM` file inside the first 64 bytes.
pub const SIGNATURE_LENGTH: usize = 64;

/// A media format that the backend stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaFormat {
    Png,
    Jpeg,
    Webp,
    Gif,
    Avif,
    Mp4,
    Webm,
}

/// What a format shows: a still or animated image, or a video with a player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    Video,
}

impl MediaFormat {
    /// The format that the file signature names, by the signature rules the server applies.
    pub fn sniff(head: &[u8]) -> Option<Self> {
        if head.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Some(Self::Png);
        }
        if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
            return Some(Self::Jpeg);
        }
        if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
            return Some(Self::Gif);
        }
        if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP".as_slice()) {
            return Some(Self::Webp);
        }
        if container::is_ebml(head) {
            return container::is_webm(head).then_some(Self::Webm);
        }
        if head.get(4..8) != Some(b"ftyp".as_slice()) {
            return None;
        }
        let brand = head.get(8..12)?;
        if brand == b"avif" {
            return Some(Self::Avif);
        }
        container::is_mp4_video(head, brand).then_some(Self::Mp4)
    }

    /// The content type of the multipart part; the backend allows only these seven.
    pub fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
            Self::Gif => "image/gif",
            Self::Avif => "image/avif",
            Self::Mp4 => "video/mp4",
            Self::Webm => "video/webm",
        }
    }

    pub fn kind(self) -> MediaKind {
        match self {
            Self::Mp4 | Self::Webm => MediaKind::Video,
            Self::Png | Self::Jpeg | Self::Webp | Self::Gif | Self::Avif => MediaKind::Image,
        }
    }

    /// The size limit of the backend for this format.
    pub fn max_bytes(self) -> u64 {
        match self.kind() {
            MediaKind::Image => MAX_IMAGE_BYTES,
            MediaKind::Video => MAX_VIDEO_BYTES,
        }
    }
}

impl fmt::Display for MediaFormat {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::Webp => "WebP",
            Self::Gif => "GIF",
            Self::Avif => "AVIF",
            Self::Mp4 => "MP4",
            Self::Webm => "WebM",
        })
    }
}

/// Why a file cannot be uploaded; the caller names the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Empty,
    TooLarge { size: u64, format: MediaFormat },
    UnknownType,
}

impl fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => formatter.write_str("the file is empty"),
            Self::TooLarge { size, format } => {
                let limit = format.max_bytes();
                let mebibytes = limit / (1024 * 1024);
                let fix = match format.kind() {
                    MediaKind::Image => "Make the image smaller or export it as WebP or JPEG",
                    MediaKind::Video => "Make the video shorter or export it with a lower bitrate",
                };
                write!(
                    formatter,
                    "the {format} file has {size} bytes; the limit is {limit} bytes \
                     ({mebibytes} MiB). {fix}"
                )
            }
            Self::UnknownType => formatter.write_str(
                "the file is not a PNG, JPEG, WebP, GIF or AVIF image or an MP4 or WebM video \
                 (checked by its first bytes)",
            ),
        }
    }
}

/// The local part of the backend check: `size` is the file length, `head` its first
/// [`SIGNATURE_LENGTH`] bytes (or all of a shorter file).
pub fn check(size: u64, head: &[u8]) -> Result<MediaFormat, Refusal> {
    if size == 0 {
        return Err(Refusal::Empty);
    }
    let format = MediaFormat::sniff(head).ok_or(Refusal::UnknownType)?;
    if size > format.max_bytes() {
        return Err(Refusal::TooLarge { size, format });
    }
    Ok(format)
}

/// The form field that names the publisher who holds the upload.
const PUBLISHER_FIELD: &str = "publisherId";

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadedMedia {
    pub asset_id: Uuid,
}

/// Uploads one checked file. `body` streams the bytes (for a progress bar) and `length` is their
/// count, so the part carries a fixed length.
pub async fn upload(
    api: &ApiClient,
    publisher: Option<Uuid>,
    file_name: &str,
    format: MediaFormat,
    body: reqwest::Body,
    length: u64,
) -> Result<UploadedMedia> {
    let part = reqwest::multipart::Part::stream_with_length(body, length)
        .file_name(file_name.to_owned())
        .mime_str(format.mime())
        .map_err(CliError::from)?;
    let mut form = reqwest::multipart::Form::new();
    if let Some(publisher) = publisher {
        form = form.text(PUBLISHER_FIELD, publisher.to_string());
    }
    let form = form.part("file", part);
    api.post(Service::Content, &["media"]).multipart(form).send_json().await.map_err(plan_limit)
}

/// The path of a stored medium at the gateway, without the API version prefix.
const READ_PATH: [&str; 2] = ["assets", "media"];
const READ_EXTENSION: &str = ".bin";
/// The query parameter that carries a view grant.
const VIEW_GRANT_QUERY: &str = "view";

/// A short-lived grant that opens one stored medium. It acts like a password for that medium, so
/// it is never printed.
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct ViewGrant(String);

impl fmt::Debug for ViewGrant {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ViewGrant(..)")
    }
}

/// Starts the download of a stored medium. The answer streams; the caller reads the
/// `Content-Length` first and drops the answer when the length cannot match.
pub async fn read(api: &ApiClient, asset: Uuid, grant: &ViewGrant) -> Result<reqwest::Response> {
    let mut url = api.base_url().clone();
    let no_path = CliError::Config(format!("the gateway address {url} has no path"));
    url.path_segments_mut()
        .map_err(|()| no_path)?
        .pop_if_empty()
        .extend(READ_PATH)
        .push(&format!("{asset}{READ_EXTENSION}"));
    url.query_pairs_mut().append_pair(VIEW_GRANT_QUERY, &grant.0);
    let response = api.raw_http().get(url).send().await.map_err(|error| {
        // The address holds the grant, so the message names only the asset.
        CliError::Network(format!("cannot read the medium {asset}: {}", error.without_url()))
    })?;
    if !response.status().is_success() {
        return Err(CliError::Protocol(format!(
            "reading the medium {asset} answered HTTP {}",
            response.status().as_u16()
        )));
    }
    Ok(response)
}

/// Rewrites the plan refusal (HTTP 402) so it names the limit; the exit code stays the same.
fn plan_limit(error: CliError) -> CliError {
    let CliError::Api(mut failure) = error else {
        return error;
    };
    if failure.status != 402 {
        return CliError::Api(failure);
    }
    let size = |name: &str| {
        failure
            .extensions
            .get(name)
            .and_then(serde_json::Value::as_u64)
            .map_or_else(|| "?".to_owned(), mebibytes)
    };
    let (limit, used) = (size("limitBytes"), size("usedBytes"));
    let detail = match failure.extension_str("planLimitReason") {
        Some("storage-quota") => format!(
            "the storage of your plan is full ({used} of {limit} used). Delete old versions or \
             media, or upgrade the plan"
        ),
        Some("max-file-size") => format!(
            "your plan allows files up to {limit}. Make the file smaller, or upgrade the plan"
        ),
        _ => return CliError::Api(failure),
    };
    failure.detail = detail;
    CliError::Api(failure)
}

fn mebibytes(bytes: u64) -> String {
    format!("{} MiB", bytes.div_ceil(1024 * 1024))
}

#[cfg(test)]
mod tests {
    use super::container::tests::{ebml_header, file_type_box};
    use super::*;
    use crate::content::test_client::client;
    use wiremock::matchers::{header_regex, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    const GIF: &[u8] = b"GIF89a\x01\0\x01\0\x80\0";
    const AVIF: &[u8] = b"\0\0\0\x1cftypavif\0\0";

    fn mp4() -> Vec<u8> {
        file_type_box(*b"isom", &[*b"isom", *b"avc1"])
    }

    fn webm() -> Vec<u8> {
        ebml_header(b"webm")
    }

    #[test]
    fn recognizes_the_seven_accepted_signatures() {
        assert_eq!(MediaFormat::sniff(PNG), Some(MediaFormat::Png));
        assert_eq!(MediaFormat::sniff(&[0xFF, 0xD8, 0xFF, 0xE0]), Some(MediaFormat::Jpeg));
        assert_eq!(MediaFormat::sniff(b"RIFF\x10\0\0\0WEBPVP8 "), Some(MediaFormat::Webp));
        assert_eq!(MediaFormat::sniff(GIF), Some(MediaFormat::Gif));
        assert_eq!(MediaFormat::sniff(b"GIF87a"), Some(MediaFormat::Gif));
        assert_eq!(MediaFormat::sniff(AVIF), Some(MediaFormat::Avif));
        assert_eq!(MediaFormat::sniff(b"\0\0\0\x1cftypheic"), None);
        assert_eq!(MediaFormat::sniff(b"\0\0\0\x1cftypmif1"), None);
        assert_eq!(MediaFormat::sniff(&mp4()), Some(MediaFormat::Mp4));
        assert_eq!(MediaFormat::sniff(b"\0\0\0\x20ftypmp42"), Some(MediaFormat::Mp4));
        assert_eq!(MediaFormat::sniff(&file_type_box(*b"qt  ", &[*b"qt  "])), None);
        assert_eq!(MediaFormat::sniff(&webm()), Some(MediaFormat::Webm));
        assert_eq!(MediaFormat::sniff(&ebml_header(b"matroska")), None);
        assert_eq!(MediaFormat::sniff(b"\0\0\0\x1cftyp"), None);
        assert_eq!(MediaFormat::sniff(b"RIFF\x10\0\0\0WAVE"), None);
        assert_eq!(MediaFormat::sniff(b"GIF88a"), None);
        assert_eq!(MediaFormat::sniff(b"<svg"), None);
    }

    #[test]
    fn refuses_empty_oversized_and_unknown_files() {
        assert_eq!(check(0, PNG), Err(Refusal::Empty));
        assert_eq!(check(MAX_IMAGE_BYTES, PNG), Ok(MediaFormat::Png));
        let too_large = check(MAX_IMAGE_BYTES + 1, PNG).unwrap_err();
        let format = MediaFormat::Png;
        assert_eq!(too_large, Refusal::TooLarge { size: MAX_IMAGE_BYTES + 1, format });
        assert!(too_large.to_string().contains("25 MiB"), "{too_large}");
        assert_eq!(check(10, b"plain text"), Err(Refusal::UnknownType));
    }

    #[test]
    fn a_video_has_its_own_larger_limit() {
        assert_eq!(check(MAX_IMAGE_BYTES + 1, &mp4()), Ok(MediaFormat::Mp4));
        assert_eq!(check(MAX_VIDEO_BYTES, &webm()), Ok(MediaFormat::Webm));
        let too_large = check(MAX_VIDEO_BYTES + 1, &mp4()).unwrap_err();
        assert!(too_large.to_string().contains("90 MiB"), "{too_large}");
        assert!(too_large.to_string().contains("lower bitrate"), "{too_large}");
        assert_eq!(MediaFormat::Mp4.kind(), MediaKind::Video);
        assert_eq!(MediaFormat::Webm.mime(), "video/webm");
    }

    #[tokio::test]
    async fn uploads_the_file_as_the_file_form_field_and_reads_the_asset_id() {
        let server = MockServer::start().await;
        let asset = Uuid::from_u128(9);
        Mock::given(method("POST"))
            .and(path("/content/v1/media"))
            .and(header_regex("content-type", "^multipart/form-data; boundary="))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({ "assetId": asset })),
            )
            .expect(1)
            .mount(&server)
            .await;
        let body = reqwest::Body::from(GIF.to_vec());
        let length = u64::try_from(GIF.len()).unwrap();
        let uploaded =
            upload(&client(&server.uri()), None, "a.gif", MediaFormat::Gif, body, length)
                .await
                .unwrap();
        assert_eq!(uploaded.asset_id, asset);
        let requests = server.received_requests().await.unwrap();
        let body = String::from_utf8_lossy(&requests[0].body);
        assert!(body.contains(r#"name="file"; filename="a.gif""#), "{body}");
        assert!(body.contains("Content-Type: image/gif"), "{body}");
        assert!(body.contains("GIF89a"), "{body}");
        assert!(!body.contains("publisherId"), "the account holds an upload without a publisher");
    }

    #[tokio::test]
    async fn an_upload_for_a_publisher_names_it_in_the_publisher_id_field() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/content/v1/media"))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                serde_json::json!({ "assetId": Uuid::from_u128(9), "viewGrant": "g" }),
            ))
            .mount(&server)
            .await;
        let publisher = Uuid::from_u128(0x77);
        let body = reqwest::Body::from(PNG.to_vec());
        upload(&client(&server.uri()), Some(publisher), "a.png", MediaFormat::Png, body, 16)
            .await
            .unwrap();
        let requests = server.received_requests().await.unwrap();
        let body = String::from_utf8_lossy(&requests[0].body);
        let field = format!("name=\"publisherId\"\r\n\r\n{publisher}\r\n");
        assert!(body.contains(&field), "{body}");
    }

    async fn refused_upload(status: u16, problem: serde_json::Value) -> CliError {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/content/v1/media"))
            .respond_with(ResponseTemplate::new(status).set_body_json(problem))
            .mount(&server)
            .await;
        let body = reqwest::Body::from(PNG.to_vec());
        upload(&client(&server.uri()), None, "a.png", MediaFormat::Png, body, 16).await.unwrap_err()
    }

    #[tokio::test]
    async fn a_full_storage_quota_names_the_use_and_the_limit() {
        let error = refused_upload(
            402,
            serde_json::json!({
                "title": "Storage limit reached", "status": 402,
                "planLimitReason": "storage-quota", "usedBytes": 1_073_741_824_u64,
                "limitBytes": 1_073_741_824_u64
            }),
        )
        .await;
        let message = error.to_string();
        assert!(message.contains("storage of your plan is full"), "{message}");
        assert!(message.contains("1024 MiB of 1024 MiB"), "{message}");
        assert_eq!(error.exit_code(), 7);
    }

    #[tokio::test]
    async fn a_plan_file_limit_names_the_limit() {
        let error = refused_upload(
            402,
            serde_json::json!({ "planLimitReason": "max-file-size", "limitBytes": 5_242_880 }),
        )
        .await;
        assert!(error.to_string().contains("files up to 5 MiB"), "{error}");
    }

    #[tokio::test]
    async fn an_expired_sign_in_is_exit_code_3() {
        let error = refused_upload(401, serde_json::json!({ "title": "Unauthorized" })).await;
        assert_eq!(error.exit_code(), 3);
    }
}
