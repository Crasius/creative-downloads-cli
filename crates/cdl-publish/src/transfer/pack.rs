//! The shared chunks of the small files: which contents share the next chunk, and the bytes of
//! one shared chunk.
//!
//! The cut rule of the server: a file of 1 byte to 1 MiB goes into a chunk that it shares with
//! other small files, at most one chunk size in total. The server takes any grouping, so the
//! packs fill in order: a content that does not fit closes the pack and opens the next one.

use std::path::PathBuf;

use bytes::{Bytes, BytesMut};
use cdl_core::{CliError, Result};

use crate::identity::{ChunkDigest, sha256};

/// The file identity limit of one negotiation request: the members of one pack fit one request.
pub const MAX_MEMBERS: usize = 1024;

/// Groups `(content, size)` pairs into packs of at most `chunk_size` bytes, in the given order.
pub fn plan(contents: impl IntoIterator<Item = (usize, u64)>, chunk_size: u64) -> Vec<Vec<usize>> {
    let mut packs = Vec::new();
    let mut current: Vec<usize> = Vec::new();
    let mut bytes = 0;
    for (content, size) in contents {
        let fits = bytes + size <= chunk_size && current.len() < MAX_MEMBERS;
        if !fits && !current.is_empty() {
            packs.push(std::mem::take(&mut current));
            bytes = 0;
        }
        current.push(content);
        bytes += size;
    }
    if !current.is_empty() {
        packs.push(current);
    }
    packs
}

/// One member of a pack: where its bytes are and what they must hash to.
#[derive(Debug, Clone)]
pub struct Member {
    pub path: String,
    pub absolute: PathBuf,
    pub size: u64,
    pub digest: ChunkDigest,
}

/// The bytes of one shared chunk, and where each member starts in it.
#[derive(Debug, Clone)]
pub struct PackBytes {
    pub bytes: Bytes,
    pub digest: ChunkDigest,
    pub offsets: Vec<u64>,
}

/// Reads every member once on the blocking pool and joins the bytes without gaps. A member that
/// does not hash to its digest changed since the hash pass and stops the publish.
pub async fn read(members: Vec<Member>) -> Result<PackBytes> {
    tokio::task::spawn_blocking(move || {
        let total: u64 = members.iter().map(|member| member.size).sum();
        let capacity = usize::try_from(total)
            .map_err(|_| CliError::Input("a shared chunk does not fit into memory".to_owned()))?;
        let mut joined = BytesMut::with_capacity(capacity);
        let mut offsets = Vec::with_capacity(members.len());
        for member in &members {
            let bytes = std::fs::read(&member.absolute).map_err(|error| {
                CliError::Input(format!("cannot read '{}': {error}", member.path))
            })?;
            if bytes.len() as u64 != member.size || sha256(&bytes) != member.digest {
                return Err(CliError::Input(format!(
                    "'{}' changed on disk since it was hashed; publish again",
                    member.path
                )));
            }
            offsets.push(joined.len() as u64);
            joined.extend_from_slice(&bytes);
        }
        let digest = sha256(&joined);
        Ok(PackBytes { bytes: joined.freeze(), digest, offsets })
    })
    .await
    .map_err(|error| CliError::Io(std::io::Error::other(error)))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_each_pack_in_order_up_to_the_chunk_size() {
        let packs = plan([(0, 4), (1, 3), (2, 3), (3, 10), (4, 1)], 10);
        assert_eq!(packs, [vec![0, 1, 2], vec![3], vec![4]]);
    }

    #[test]
    fn closes_a_pack_at_the_member_limit() {
        let packs = plan((0..=MAX_MEMBERS).map(|content| (content, 1)), 1 << 20);
        assert_eq!(packs.len(), 2);
        assert_eq!(packs[0].len(), MAX_MEMBERS);
        assert_eq!(packs[1], [MAX_MEMBERS]);
    }

    #[tokio::test]
    async fn joins_the_members_and_refuses_one_that_changed() {
        let folder = tempfile::tempdir().unwrap();
        let member = |name: &str, bytes: &[u8]| {
            let absolute = folder.path().join(name);
            std::fs::write(&absolute, bytes).unwrap();
            Member {
                path: name.to_owned(),
                absolute,
                size: bytes.len() as u64,
                digest: sha256(bytes),
            }
        };
        let pack = read(vec![member("a", b"abc"), member("b", b"de")]).await.unwrap();
        assert_eq!(&pack.bytes[..], b"abcde");
        assert_eq!(pack.offsets, [0, 3]);
        assert_eq!(pack.digest, sha256(b"abcde"));

        let mut changed = member("c", b"xyz");
        changed.digest = sha256(b"old");
        let error = read(vec![changed]).await.unwrap_err().to_string();
        assert!(error.contains("'c' changed on disk"), "{error}");
    }
}
