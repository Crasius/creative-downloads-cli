//! The media of a post that a run of `cdl post apply` can use again instead of uploading it.
//!
//! The API offers no lookup of an upload by its content, so cdl reads the stored media of the post with
//! the view grants of its editor view and compares them with the planned files: first the length
//! (`Content-Length`, before any byte of the body arrives), then the SHA-256 of the bytes. Only a
//! medium with the length of a planned file is read in full, so a rerun reads about the bytes that
//! it would otherwise upload again, and stores nothing twice.
//!
//! A medium that cannot be read is no failure: its file uploads again, and a warning says why.

use sha2::{Digest, Sha256};
use uuid::Uuid;

use cdl_api::content::media::{self, ViewGrant};
use cdl_api::creator::post::Post;
use cdl_core::Result;

use crate::commands::media::{FileRef, MediaPlan, Reused};
use crate::context::Context;

/// The planned files that `post` holds already.
pub(super) async fn find(context: &Context, post: &Post, plan: &MediaPlan) -> Reused {
    let mut reused = Reused::default();
    let mut open: Vec<(FileRef, u64, [u8; 32])> =
        plan.entries().map(|(file, planned)| (file, planned.bytes, planned.hash)).collect();
    let mut stored: Vec<(&Uuid, &ViewGrant)> = post.media_view_grants.iter().collect();
    stored.sort_by_key(|(asset, _)| **asset);
    for (asset, grant) in stored {
        if open.is_empty() {
            break;
        }
        let sizes: Vec<u64> = open.iter().map(|(_, bytes, _)| *bytes).collect();
        match digest(context, *asset, grant, &sizes).await {
            Ok(Some(hash)) => {
                if let Some(index) = open.iter().position(|(_, _, planned)| *planned == hash) {
                    let (file, _, _) = open.swap_remove(index);
                    reused.insert(file, *asset);
                }
            }
            Ok(None) => {}
            Err(error) => context.output.warn(format!(
                "cannot compare the medium {asset} of the post with the local files ({error}); \
                 a file that matches it uploads again"
            )),
        }
    }
    if !reused.is_empty() {
        context.output.status(format!(
            "{} of {} media files are on the post already; they are not uploaded again.",
            reused.len(),
            plan.files().len()
        ));
    }
    reused
}

/// The SHA-256 of a stored medium whose length is one of `sizes`; `None` for any other length.
async fn digest(
    context: &Context,
    asset: Uuid,
    grant: &ViewGrant,
    sizes: &[u64],
) -> Result<Option<[u8; 32]>> {
    let mut response = media::read(context.api(), asset, grant).await?;
    let largest = sizes.iter().copied().max().unwrap_or(0);
    if let Some(length) = response.content_length()
        && !sizes.contains(&length)
    {
        return Ok(None);
    }
    let mut hasher = Sha256::new();
    let mut read = 0_u64;
    while let Some(chunk) = response.chunk().await? {
        read += u64::try_from(chunk.len()).unwrap_or(u64::MAX);
        if read > largest {
            return Ok(None);
        }
        hasher.update(&chunk);
    }
    Ok(sizes.contains(&read).then(|| hasher.finalize().into()))
}
