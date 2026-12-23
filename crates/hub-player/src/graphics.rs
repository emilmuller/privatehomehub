//! Has the graphics card decode, which takes a tenth of the power. It also knows formats that the processor does not.

use std::time::Duration;

use hub_media::{Film, Kind, Sample, Shot};
use hub_video::{Coding, FilmOpener, Gpu, Plain, VideoError};

use crate::decoding::{Decodes, Ready};

pub struct Graphics<'a> {
    film: &'a Film,
    opener: FilmOpener,
    by: usize,
    from: f64,
    is_first: bool,
}

impl<'a> Graphics<'a> {
    pub fn open(film: &'a Film, most: u32) -> Result<Self, VideoError> {
        let coding = match film.kind() {
            Kind::H264 => Coding::H264,
            Kind::Hevc => Coding::Hevc,
            Kind::Av1 => Coding::Av1,
        };
        let (width, height) = film.filmed();
        let opener = FilmOpener::new(&Gpu::open()?, coding, width, height)?;
        Ok(Self { film, opener, by: film.smaller(most), from: 0., is_first: true })
    }
}

/// `None` if it is from before the moment that is wanted.
fn shot(picture: &Plain, from: f64, by: usize) -> Option<Shot> {
    let at = picture.at.as_secs_f64();
    // Times are a little less exact on the way back.
    if at < from - 0.0001 {
        return None;
    }
    let half = (picture.width.div_ceil(2), picture.height.div_ceil(2));
    let sizes = [(picture.width, picture.height), half, half];
    Some(Shot::new(at, sizes, by, |plane, x, y| match plane {
        0 => picture.brightness(x, y),
        _ => picture.colour(plane - 1, x, y),
    }))
}

impl Decodes for Graphics<'_> {
    fn begin(&mut self, from: f64) {
        (self.from, self.is_first) = (from, true);
    }

    fn put(&mut self, data: &[u8], sample: &Sample, _: bool) -> Result<Ready, String> {
        let (mut shots, mut until) = (Vec::new(), f64::MIN);
        let mut take = |picture: Plain| {
            // They come in order.
            until = picture.at.as_secs_f64() + 0.0001;
            shots.extend(shot(&picture, self.from, self.by));
        };
        let is_first = std::mem::take(&mut self.is_first);
        let begun = if is_first { self.opener.begin() } else { Ok(()) };
        let data = self.film.marked(data, is_first);
        let at = Duration::from_secs_f64(sample.at.max(0.));
        begun.and_then(|()| self.opener.put(&data, at, &mut take)).map_err(|error| error.to_string())?;
        Ok((shots, until))
    }

    fn end(&mut self) -> Result<Vec<Shot>, String> {
        let mut shots = Vec::new();
        let done = self.opener.end(&mut |picture| shots.extend(shot(&picture, self.from, self.by)));
        done.map_err(|error| error.to_string())?;
        Ok(shots)
    }
}
