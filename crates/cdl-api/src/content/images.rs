//! The header, cover and thumbnail image of a creation.
//!
//! The backend accepts JPEG, PNG and WebP (one frame, at most 8192 pixels per side) up to a size
//! limit per kind, and converts the image to WebP. [`check_image`] runs the cheap part of that check
//! before the upload: the size limit and the file signature, so a wrong file fails without a
//! transfer. The backend still decodes the image and has the last word.

#![warn(clippy::string_slice, clippy::indexing_slicing)]

use std::fmt;

use cdl_core::{ApiClient, CliError, Result, Service};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const MEBIBYTE: u64 = 1024 * 1024;

/// Which image of a creation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImageKind {
    /// A 16:9 banner, at least 1280 by 720 pixels.
    Header,
    /// A 2:3 portrait, at least 400 by 600 pixels.
    Cover,
    /// A small 2:3 portrait; the backend also derives it from the cover.
    Thumbnail,
}

impl ImageKind {
    /// The route segment, which the backend reads by member name.
    fn segment(self) -> &'static str {
        match self {
            Self::Header => "Header",
            Self::Cover => "Cover",
            Self::Thumbnail => "Thumbnail",
        }
    }

    /// The largest file the backend accepts for the image kind.
    pub fn max_bytes(self) -> u64 {
        match self {
            Self::Header | Self::Cover => 5 * MEBIBYTE,
            Self::Thumbnail => 500 * 1024,
        }
    }
}

impl fmt::Display for ImageKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Header => "header",
            Self::Cover => "cover",
            Self::Thumbnail => "thumbnail",
        })
    }
}

/// An image format that the backend decodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Jpeg,
    Png,
    Webp,
}

impl ImageFormat {
    /// The format that the file signature names.
    pub fn sniff(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            return Some(Self::Jpeg);
        }
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Some(Self::Png);
        }
        let is_webp = bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP".as_slice());
        is_webp.then_some(Self::Webp)
    }

    pub fn mime(self) -> &'static str {
        match self {
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
            Self::Webp => "image/webp",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadedImage {
    pub blob_id: Uuid,
}

/// The local part of the backend check; see the module doc.
pub fn check_image(kind: ImageKind, bytes: &[u8]) -> Result<ImageFormat> {
    if bytes.is_empty() {
        return Err(CliError::Input("the image file is empty".to_owned()));
    }
    let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if size > kind.max_bytes() {
        return Err(CliError::Input(format!(
            "a {kind} image can have at most {} bytes; this file has {size}",
            kind.max_bytes()
        )));
    }
    ImageFormat::sniff(bytes)
        .ok_or_else(|| CliError::Input("the file is not a JPEG, PNG or WebP image".to_owned()))
}

/// Checks and uploads an image; it replaces the current image of that kind.
pub async fn upload(
    api: &ApiClient,
    creation: Uuid,
    kind: ImageKind,
    file_name: &str,
    bytes: Vec<u8>,
) -> Result<UploadedImage> {
    let format = check_image(kind, &bytes)?;
    let part = reqwest::multipart::Part::bytes(bytes)
        .file_name(file_name.to_owned())
        .mime_str(format.mime())
        .map_err(CliError::from)?;
    let form = reqwest::multipart::Form::new().part("image", part);
    let id = creation.to_string();
    api.post(Service::Content, &["creations", &id, "images", kind.segment()])
        .multipart(form)
        .send_json()
        .await
}

pub async fn remove(api: &ApiClient, creation: Uuid, kind: ImageKind) -> Result<()> {
    let id = creation.to_string();
    api.delete(Service::Content, &["creations", &id, "images", kind.segment()]).send_empty().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::test_client::client;
    use wiremock::matchers::{header_regex, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

    #[test]
    fn recognizes_the_three_accepted_signatures() {
        assert_eq!(ImageFormat::sniff(&[0xFF, 0xD8, 0xFF, 0xE0]), Some(ImageFormat::Jpeg));
        assert_eq!(ImageFormat::sniff(PNG), Some(ImageFormat::Png));
        assert_eq!(ImageFormat::sniff(b"RIFF\x10\0\0\0WEBPVP8 "), Some(ImageFormat::Webp));
        assert_eq!(ImageFormat::sniff(b"RIFF\x10\0\0\0WAVE"), None);
        assert_eq!(ImageFormat::sniff(b"GIF89a"), None);
        assert_eq!(ImageFormat::sniff(b"RIFF"), None);
    }

    #[test]
    fn refuses_empty_oversized_and_unknown_files() {
        assert!(check_image(ImageKind::Cover, &[]).is_err());
        let mut large = PNG.to_vec();
        large.resize(usize::try_from(ImageKind::Thumbnail.max_bytes()).unwrap() + 1, 0);
        assert!(check_image(ImageKind::Thumbnail, &large).is_err());
        assert_eq!(check_image(ImageKind::Header, &large).unwrap(), ImageFormat::Png);
        assert!(check_image(ImageKind::Header, b"plain text").is_err());
    }

    #[tokio::test]
    async fn uploads_the_file_as_the_image_form_field() {
        let server = MockServer::start().await;
        let creation = Uuid::from_u128(1);
        let blob = Uuid::from_u128(9);
        Mock::given(method("POST"))
            .and(path(format!("/content/v1/creations/{creation}/images/Cover")))
            .and(header_regex("content-type", "^multipart/form-data; boundary="))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({ "blobId": blob })),
            )
            .mount(&server)
            .await;
        let uploaded =
            upload(&client(&server.uri()), creation, ImageKind::Cover, "c.png", PNG.to_vec())
                .await
                .unwrap();
        assert_eq!(uploaded.blob_id, blob);
        let requests = server.received_requests().await.unwrap();
        let body = String::from_utf8_lossy(&requests[0].body);
        assert!(body.contains(r#"name="image"; filename="c.png""#));
        assert!(body.contains("Content-Type: image/png"));
    }
}
