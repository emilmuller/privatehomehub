//! What photos and videos say about themselves, and smaller pictures made from them.
//!
//! Files come from anywhere, so everything that reads them is written in safe Rust and has limits.

mod clip;
mod edit;
mod facts;
mod film;
mod frame;
mod looks;
mod moving;
mod named;
mod picture;
mod unplaced;

pub use clip::Clip;
pub use edit::{Edited, apply, edited};
pub use facts::{Facts, facts, kind};
pub use film::{Decoder, Film, Kind, Part, Sample, Shot, sounds};
pub use frame::{video_previews, video_still, video_stills};
pub use looks::{Looks, is_copy, looks, traits};
pub use named::taken_at;
pub use picture::{
    LARGE, MAX_PICTURE, Previews, face, face_at, jpeg, measure, on_white, open, previews, previews_of, sharp,
};
pub use unplaced::{Blot, Ink, blot, blots};

pub type Result<T, E = MediaError> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    #[error(transparent)]
    Picture(#[from] image::ImageError),
    #[error(transparent)]
    Heif(#[from] heifer::Error),
    #[error("not a video this can read: {0}")]
    Video(String),
    #[error("nothing in it can be seen")]
    Damaged,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}
