//! The pictures of what TVs and speakers play, such as the cover of an album.
//!
//! A device only says where its picture is, and that can be any address. The smart home gets the ones that are on the
//! device itself, and the hub gets the others, but only from the public internet. Apps get a small picture that the hub has
//! made, and never learn where it's from.

use std::collections::VecDeque;

use axum::body::Bytes;
use data_encoding::BASE64;
use hub_house_line::{Ask, Cover};
use hub_internet::{Internet, read, reqwest::header::HeaderMap};
use hub_media::{measure, previews};
use hub_protocol::PreviewSize;
use parking_lot::Mutex;
use uuid::Uuid;

use crate::{Plugins, PluginsError, Result, house};

/// The file of a cover, in bytes. Most have less than a tenth of this.
const LARGEST: usize = 8 << 20;
/// In pixels, so that a tiny file can't become a picture that fills the memory.
const MOST_PIXELS: u64 = 6000 * 6000;
/// Several people look at the same few pictures.
const KEPT: usize = 24;

#[derive(Default)]
pub(crate) struct Covers(Mutex<VecDeque<(Uuid, Bytes)>>);

impl Plugins {
    /// The picture of what a device plays, as a JPEG file.
    pub async fn cover(&self, id: Uuid, cover: Uuid) -> Result<Bytes> {
        let (device, _) = house::one(&self.0.home, id).await?;
        let inside = device.details.inside.filter(|_| device.is_direct() && device.details.cover == Some(cover));
        let inside = inside.ok_or(PluginsError::NotFound)?;
        let kept = self.0.covers.0.lock().iter().find(|(of, _)| *of == cover).map(|(_, picture)| picture.clone());
        if let Some(picture) = kept {
            return Ok(picture);
        }
        let file = match self.0.own.ask(&Ask::Cover { device: inside, cover }).await? {
            Cover::File(file) => BASE64.decode(file.as_bytes()).map_err(|_| PluginsError::NotFound)?,
            Cover::Address(address) => self.picture_at(&address).await.map_err(|problem| {
                tracing::debug!(name = device.name, %problem, "No cover");
                PluginsError::NotFound
            })?,
        };
        let small = tokio::task::spawn_blocking(move || smaller(file)).await.expect("reading a picture does not panic");
        let picture = Bytes::from(small.ok_or(PluginsError::NotFound)?);
        let mut all = self.0.covers.0.lock();
        all.truncate(KEPT - 1);
        all.push_front((cover, picture.clone()));
        Ok(picture)
    }

    async fn picture_at(&self, address: &str) -> Result<Vec<u8>, hub_internet::Problem> {
        let answer = Internet::new(self.0.only_public)?.get(address, HeaderMap::new()).await?;
        let status = answer.status();
        if !status.is_success() {
            return Err(hub_internet::Problem::Refused { status, says: String::new() });
        }
        read(answer, LARGEST).await
    }
}

fn smaller(file: Vec<u8>) -> Option<Vec<u8>> {
    let (width, height) = measure(&file)?;
    if u64::from(width) * u64::from(height) > MOST_PIXELS {
        return None;
    }
    let sizes = previews(file).ok()?.sizes;
    sizes.into_iter().find(|(size, _)| *size == PreviewSize::Small).map(|(_, picture)| picture)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cover_is_a_small_picture() {
        // A picture of one pixel.
        let file = BASE64
            .decode(b"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")
            .unwrap();
        let small = smaller(file).unwrap();
        assert_eq!((&small[..3], measure(&small)), (&[0xFF, 0xD8, 0xFF][..], Some((1, 1))));
        assert!(smaller(b"<html>Not found</html>".to_vec()).is_none());
    }
}
