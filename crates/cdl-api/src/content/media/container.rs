//! The container rules that the server applies to MP4 and `WebM` videos.
//!
//! An MP4 file passes when its major brand is a video brand, or when the major brand is a generic
//! ISO brand and a compatible brand is a video brand. An EBML file passes only when the document
//! type of its header is `webm`, so a Matroska file fails. The backend refuses every other file
//! with HTTP 415.

const MP4_VIDEO_BRANDS: [&[u8]; 6] = [b"mp41", b"mp42", b"avc1", b"dash", b"M4V ", b"mmp4"];

/// These brands state only the ISO base media format; a compatible brand must name the video.
const GENERIC_ISO_BRANDS: [&[u8]; 6] = [b"isom", b"iso2", b"iso3", b"iso4", b"iso5", b"iso6"];

const COMPATIBLE_BRANDS_OFFSET: usize = 16;
const BRAND_LENGTH: usize = 4;

const EBML_HEADER_ID: [u8; 4] = [0x1A, 0x45, 0xDF, 0xA3];
const EBML_DOC_TYPE_ID: [u8; 2] = [0x42, 0x82];
const EBML_MAX_ID_LENGTH: usize = 4;
const EBML_MAX_SIZE_LENGTH: usize = 8;

/// `head` starts with an `ftyp` box and `brand` is its major brand.
pub(super) fn is_mp4_video(head: &[u8], brand: &[u8]) -> bool {
    if MP4_VIDEO_BRANDS.contains(&brand) {
        return true;
    }
    GENERIC_ISO_BRANDS.contains(&brand) && has_compatible_video_brand(head)
}

fn has_compatible_video_brand(head: &[u8]) -> bool {
    let Some(size) = head.get(..4).and_then(|bytes| <[u8; 4]>::try_from(bytes).ok()) else {
        return false;
    };
    let box_end = usize::try_from(u32::from_be_bytes(size)).unwrap_or(usize::MAX).min(head.len());
    head.get(COMPATIBLE_BRANDS_OFFSET..box_end).is_some_and(|brands| {
        let (brands, _) = brands.as_chunks::<BRAND_LENGTH>();
        brands.iter().any(|brand| MP4_VIDEO_BRANDS.contains(&brand.as_slice()))
    })
}

pub(super) fn is_ebml(head: &[u8]) -> bool {
    head.starts_with(&EBML_HEADER_ID)
}

pub(super) fn is_webm(head: &[u8]) -> bool {
    let Some(after_id) = head.strip_prefix(EBML_HEADER_ID.as_slice()) else {
        return false;
    };
    let Some((header_size, children)) = read_vint(after_id, EBML_MAX_SIZE_LENGTH) else {
        return false;
    };
    let end = usize::try_from(header_size).unwrap_or(usize::MAX).min(children.len());
    children.get(..end).is_some_and(has_webm_doc_type)
}

fn has_webm_doc_type(mut children: &[u8]) -> bool {
    while let Some(id_length) = vint_length(children, EBML_MAX_ID_LENGTH) {
        let Some((id, after_id)) = children.split_at_checked(id_length) else {
            return false;
        };
        let Some((data_size, after_size)) = read_vint(after_id, EBML_MAX_SIZE_LENGTH) else {
            return false;
        };
        let data_and_rest =
            usize::try_from(data_size).ok().and_then(|size| after_size.split_at_checked(size));
        let Some((data, rest)) = data_and_rest else {
            return false;
        };
        if id == EBML_DOC_TYPE_ID {
            // An EBML string can end with null padding bytes.
            let end = data.iter().rposition(|byte| *byte != 0).map_or(0, |last| last + 1);
            return data.get(..end) == Some(b"webm".as_slice());
        }
        children = rest;
    }
    false
}

/// An EBML variable-size integer encodes its length as the count of leading zero bits.
fn vint_length(data: &[u8], max_length: usize) -> Option<usize> {
    let first = data.first()?;
    let length = usize::try_from(first.leading_zeros()).ok()? + 1;
    (length <= max_length && length <= data.len()).then_some(length)
}

/// Reads one EBML variable-size integer; returns its value and the bytes after it.
fn read_vint(data: &[u8], max_length: usize) -> Option<(u64, &[u8])> {
    let length = vint_length(data, max_length)?;
    let (vint, rest) = data.split_at_checked(length)?;
    let (first, tail) = vint.split_first()?;
    let value = tail
        .iter()
        .fold(u64::from(*first) & (0xFF >> length), |value, next| (value << 8) | u64::from(*next));
    Some((value, rest))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// An `ftyp` box with a major brand, a zero minor version and the compatible brands.
    pub(in crate::content) fn file_type_box(major: [u8; 4], compatible: &[[u8; 4]]) -> Vec<u8> {
        let size = u32::try_from(16 + 4 * compatible.len()).unwrap();
        let mut bytes = size.to_be_bytes().to_vec();
        bytes.extend_from_slice(b"ftyp");
        bytes.extend_from_slice(&major);
        bytes.extend_from_slice(&[0; 4]);
        bytes.extend(compatible.iter().flatten());
        bytes
    }

    /// An EBML header as `FFmpeg` writes it, with the document type between the version elements.
    pub(in crate::content) fn ebml_header(doc_type: &[u8]) -> Vec<u8> {
        let leading = [0x42, 0x86, 0x81, 0x01, 0x42, 0xF7, 0x81, 0x01, 0x42, 0xF2, 0x81, 0x04];
        let trailing = [0x42, 0x87, 0x81, 0x04, 0x42, 0x85, 0x81, 0x02];
        let mut children = leading.to_vec();
        children.extend_from_slice(&EBML_DOC_TYPE_ID);
        children.push(0x80 | u8::try_from(doc_type.len()).unwrap());
        children.extend_from_slice(doc_type);
        children.extend_from_slice(&trailing);
        let mut bytes = EBML_HEADER_ID.to_vec();
        bytes.push(0x80 | u8::try_from(children.len()).unwrap());
        bytes.extend(children);
        bytes
    }

    fn mp4(major: [u8; 4], compatible: &[[u8; 4]]) -> bool {
        let head = file_type_box(major, compatible);
        is_mp4_video(&head, &major)
    }

    #[test]
    fn a_video_brand_or_a_generic_brand_with_a_video_brand_is_mp4() {
        assert!(mp4(*b"mp42", &[*b"isom", *b"mp42"]));
        assert!(mp4(*b"isom", &[*b"isom", *b"iso2", *b"avc1", *b"mp41"]));
        assert!(mp4(*b"dash", &[]));
    }

    #[test]
    fn quicktime_audio_and_still_images_are_not_mp4() {
        assert!(!mp4(*b"qt  ", &[*b"qt  "]));
        assert!(!mp4(*b"M4A ", &[*b"M4A ", *b"mp42", *b"isom"]));
        assert!(!mp4(*b"isom", &[*b"isom", *b"mif1", *b"heic"]));
        assert!(!mp4(*b"isom", &[]));
    }

    #[test]
    fn a_compatible_brand_after_the_box_end_does_not_count() {
        let mut head = file_type_box(*b"isom", &[*b"isom"]);
        head.extend_from_slice(b"avc1");
        assert!(!is_mp4_video(&head, b"isom"));
    }

    #[test]
    fn only_the_webm_doc_type_is_webm() {
        assert!(is_webm(&ebml_header(b"webm")));
        assert!(is_webm(&ebml_header(b"webm\0\0")));
        assert!(!is_webm(&ebml_header(b"matroska")));
        let header = ebml_header(b"webm");
        assert!(!is_webm(&header[..14]));
        assert!(!is_webm(b"\x1a\x45\xdf\xa3\x9f\x42\x86\x81"));
    }
}
