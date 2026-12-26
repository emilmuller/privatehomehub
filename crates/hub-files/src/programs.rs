//! What programs of the AI on people's devices get of a photo or a file. A browser runs them, and it can't open everything
//! that a camera makes.

use futures::TryStreamExt;
use hub_protocol::{File, PreviewSize};
use uuid::Uuid;

use crate::{Files, FilesError, Result, Viewer};

/// A program has all of it in memory at once.
pub(crate) const LARGEST: u64 = 64 * 1024 * 1024;
/// Drawings that browsers know come as they are up to this size, because a JPEG has no see-through parts and no movement.
const LARGEST_DRAWING: u64 = 4 * 1024 * 1024;

/// Whether a program gets a JPEG of it instead of the file.
pub(crate) fn gets_a_preview(file: &File) -> bool {
    let is_drawing = ["image/png", "image/gif", "image/webp", "image/svg+xml", "image/avif"].contains(&&*file.mime);
    file.is_picture() && !(is_drawing && file.size <= LARGEST_DRAWING)
}

impl Files {
    /// All of a file for a program, or a large JPEG of a photo.
    pub async fn for_program(&self, viewer: &Viewer, id: Uuid) -> Result<Vec<u8>> {
        let file = self.file(viewer, id).await?;
        let content = if gets_a_preview(&file) {
            self.preview(viewer, id, PreviewSize::Large).await?
        } else if file.size <= LARGEST {
            self.content(viewer, id, 0..file.size, None).await?
        } else {
            return Err(FilesError::BadRequest("It is too large for a program".into()));
        };
        Ok(content.map_ok(|bytes| bytes.to_vec()).try_concat().await?)
    }
}
