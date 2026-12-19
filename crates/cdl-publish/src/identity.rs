//! The content identity: the cut rule of a file and the integrity hash over its digests.
//!
//! A content is a byte set, not a file. Two files of equal size whose chunks hash equal are one
//! content and upload once. The identity is a SHA-256 over one 48-byte frame per extent, ordered by
//! offset:
//!
//! ```text
//! sha256(extent) (32 bytes) || offset (u64 little-endian) || length (u64 little-endian)
//! ```
//!
//! The cut rule: a file of more than [`MAX_PACKED_FILE_SIZE`] gets chunks of its own, cut at the
//! chunk size of the plan. A smaller file is one extent, and its bytes go into a chunk that it
//! shares with other small files. A zero-byte file has no extent. So the digests of a small file
//! are the one SHA-256 of the file, and its identity is the same formula over one frame.
//!
//! The server and the Studio compute the same value; the tests pin the vector both of them pin.
//! The digest of a chunk of its own is also the content key of that chunk, so a hashed file keeps
//! its digests (32 bytes per chunk) and is never hashed twice.

use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::Path;

use sha2::{Digest, Sha256};

/// The SHA-256 of one chunk.
pub type ChunkDigest = [u8; 32];

const FRAME_BYTES: usize = 32 + 8 + 8;

/// The read buffer of the hash pass. Small and fixed, so hashing a file of any size holds this
/// much memory per hashing thread.
const READ_BUFFER_BYTES: usize = 1024 * 1024;

/// The digest list of a file grows past this many entries only as the hash pass reads the file,
/// so a server that names a tiny chunk size cannot make one huge allocation.
const PREALLOCATED_DIGESTS: usize = 4096;

/// The largest file that the server lets share a chunk; a larger file gets chunks of its own.
pub const MAX_PACKED_FILE_SIZE: u64 = 1024 * 1024;

/// True for a file that the cut rule packs into a shared chunk. The second bound keeps the rule
/// whole for a chunk size below 1 MiB.
pub fn is_packed_size(size: u64, chunk_size: u64) -> bool {
    size > 0 && size <= MAX_PACKED_FILE_SIZE.min(chunk_size)
}

/// The extents of a complete file: none for an empty file, one for a packed file, one for each
/// chunk otherwise. A resume compares it with the extent count of the server.
pub fn needed_extents(size: u64, chunk_size: u64) -> u64 {
    if size == 0 || is_packed_size(size, chunk_size) {
        return size.min(1);
    }
    chunk_count(size, chunk_size)
}

/// One chunk of a content: its position, where it starts and how many bytes it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkBounds {
    pub position: u32,
    pub offset: u64,
    pub length: u64,
}

/// The chunks of a content of `size` bytes. A zero-byte file has no chunk: it commits without an
/// extent.
pub fn chunk_bounds(size: u64, chunk_size: u64) -> impl Iterator<Item = ChunkBounds> {
    let step = chunk_size.max(1);
    (0_u64..).map_while(move |position| {
        let offset = position.checked_mul(step)?;
        if offset >= size {
            return None;
        }
        let position = u32::try_from(position).ok()?;
        Some(ChunkBounds { position, offset, length: step.min(size - offset) })
    })
}

/// How many chunks a content of `size` bytes has.
pub fn chunk_count(size: u64, chunk_size: u64) -> u64 {
    size.div_ceil(chunk_size.max(1))
}

/// The integrity hash of a content from its chunk digests in offset order, as lowercase hex.
/// The chunks of a content are contiguous, so the offsets and lengths follow from the size.
pub fn integrity_hash(digests: &[ChunkDigest], size: u64, chunk_size: u64) -> String {
    let mut hasher = Sha256::new();
    let mut frame = [0_u8; FRAME_BYTES];
    for (digest, bounds) in digests.iter().zip(chunk_bounds(size, chunk_size)) {
        frame[..32].copy_from_slice(digest);
        frame[32..40].copy_from_slice(&bounds.offset.to_le_bytes());
        frame[40..].copy_from_slice(&bounds.length.to_le_bytes());
        hasher.update(frame);
    }
    hex::encode(hasher.finalize())
}

/// The SHA-256 of a byte slice.
pub fn sha256(bytes: &[u8]) -> ChunkDigest {
    Sha256::digest(bytes).into()
}

/// Reads a file once and answers the digest of every chunk. Blocking: run it on the blocking pool.
/// A file that is shorter or longer than `size` changed since the scan and fails the read.
/// `on_bytes` hears every read, for a progress bar.
pub fn hash_file(
    path: &Path,
    size: u64,
    chunk_size: u64,
    mut on_bytes: impl FnMut(u64),
) -> std::io::Result<Vec<ChunkDigest>> {
    let mut file = File::open(path)?;
    let capacity = usize::try_from(chunk_count(size, chunk_size)).unwrap_or(0);
    let mut digests = Vec::with_capacity(capacity.min(PREALLOCATED_DIGESTS));
    let mut buffer = vec![0_u8; READ_BUFFER_BYTES];
    for bounds in chunk_bounds(size, chunk_size) {
        let mut hasher = Sha256::new();
        let mut remaining = bounds.length;
        while remaining > 0 {
            let want =
                usize::try_from(remaining).map_or(buffer.len(), |left| left.min(buffer.len()));
            let slice = &mut buffer[..want];
            file.read_exact(slice).map_err(|error| changed_on_disk(path, &error))?;
            hasher.update(&*slice);
            remaining -= want as u64;
            on_bytes(want as u64);
        }
        digests.push(hasher.finalize().into());
    }
    let mut probe = [0_u8; 1];
    if file.read(&mut probe)? != 0 {
        return Err(std::io::Error::other(format!(
            "{} grew while it was read; it changed on disk",
            path.display()
        )));
    }
    Ok(digests)
}

fn changed_on_disk(path: &Path, error: &std::io::Error) -> std::io::Error {
    if error.kind() == ErrorKind::UnexpectedEof {
        return std::io::Error::other(format!(
            "{} is shorter than when it was scanned; it changed on disk",
            path.display()
        ));
    }
    std::io::Error::new(error.kind(), format!("cannot read {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest(hex_text: &str) -> ChunkDigest {
        hex::decode(hex_text).unwrap().try_into().unwrap()
    }

    #[test]
    fn matches_the_vector_the_server_and_the_studio_pin() {
        // The server and the Studio pin these values.
        let first = sha256(b"chunk-0");
        let second = sha256(b"chunk-1");
        assert_eq!(
            hex::encode(first),
            "b18efa847f7a3fa48fe0aafd4a6250aa5129740e05126859377af20cedafdeee"
        );
        assert_eq!(
            hex::encode(second),
            "2725aea2d2dea736fbe38e41ecb518f6098cb68ac77362c5e34faafb356567c5"
        );
        let chunk_size = 10 * 1024 * 1024;
        let integrity = integrity_hash(&[first, second], chunk_size + 4096, chunk_size);
        assert_eq!(integrity, "0a12fe850159fabfccfb7146f5f8df829789d02ed5be76b7f178a82596477367");
    }

    #[test]
    fn hashes_an_empty_frame_list_to_the_empty_digest() {
        assert_eq!(
            integrity_hash(&[], 0, 8),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn hashes_one_chunk_like_the_studio() {
        // Computed by the Studio over the bytes "hello" and a chunk size of 8.
        let digests = [sha256(b"hello")];
        assert_eq!(
            digests[0],
            digest("2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824")
        );
        assert_eq!(
            integrity_hash(&digests, 5, 8),
            "631226d526c314e0ad29e4f3950ce4e84bae71d535f76a351433e21d93b4c2d9"
        );
    }

    #[test]
    fn hashes_a_file_with_a_short_tail_like_the_studio() {
        // Computed by the Studio over "hello world" and a chunk size of 4.
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("file.bin");
        std::fs::write(&path, b"hello world").unwrap();
        let digests = hash_file(&path, 11, 4, |_| {}).unwrap();
        assert_eq!(digests.len(), 3);
        assert_eq!(
            digests[2],
            digest("85c76dcae2299d2235c793fe3425bd88376f5c4721cfddc1c9a9c452c20c5d33")
        );
        assert_eq!(
            integrity_hash(&digests, 11, 4),
            "6895a8b160c6482821b2db34d5a1a6efde360d1b4aa6b9c426ab5a9cc3b8c6b8"
        );
    }

    #[test]
    fn refuses_a_file_that_changed_size_since_the_scan() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("file.bin");
        std::fs::write(&path, b"hello world").unwrap();
        assert!(hash_file(&path, 12, 4, |_| {}).is_err());
        assert!(hash_file(&path, 10, 4, |_| {}).is_err());
    }

    #[test]
    fn packs_only_files_from_one_byte_to_one_mebibyte() {
        let chunk_size = 10 * 1024 * 1024;
        assert!(!is_packed_size(0, chunk_size));
        assert!(is_packed_size(1, chunk_size));
        assert!(is_packed_size(MAX_PACKED_FILE_SIZE, chunk_size));
        assert!(!is_packed_size(MAX_PACKED_FILE_SIZE + 1, chunk_size));
        assert!(!is_packed_size(5, 4), "a file above a small chunk size gets chunks of its own");
        assert_eq!(needed_extents(0, chunk_size), 0);
        assert_eq!(needed_extents(MAX_PACKED_FILE_SIZE, chunk_size), 1);
        assert_eq!(needed_extents(MAX_PACKED_FILE_SIZE + 1, chunk_size), 1);
        assert_eq!(needed_extents(2 * chunk_size + 1, chunk_size), 3);
    }

    #[test]
    fn cuts_the_tail_chunk_short() {
        let bounds: Vec<_> = chunk_bounds(10, 4).collect();
        assert_eq!(bounds.len(), 3);
        assert_eq!(bounds[2], ChunkBounds { position: 2, offset: 8, length: 2 });
        assert_eq!(chunk_bounds(0, 4).count(), 0);
        assert_eq!(chunk_count(8, 4), 2);
    }
}
