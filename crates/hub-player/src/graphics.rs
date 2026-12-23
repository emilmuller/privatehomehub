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
    /// How many pictures of this part came out.
    count: usize,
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
        Ok(Self { film, opener, by: film.smaller(most), from: 0., is_first: true, count: 0 })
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
        (self.from, self.is_first, self.count) = (from, true, 0);
    }

    fn put(&mut self, data: &[u8], sample: &Sample, _: bool) -> Result<Ready, String> {
        let (mut shots, mut until) = (Vec::new(), f64::MIN);
        let mut take = |picture: Plain| {
            self.count += 1;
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
        let done = self.opener.end(&mut |picture| {
            self.count += 1;
            shots.extend(shot(&picture, self.from, self.by));
        });
        done.map_err(|error| error.to_string())?;
        // Some cards take very small videos and then never say anything.
        if self.count == 0 && !self.is_first { Err("no pictures came out".into()) } else { Ok(shots) }
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, io::Cursor};

    use super::*;

    /// Every picture has to look the same, whoever decoded it. `FILMS` can name more of them, separated by `;`. Graphics
    /// cards may refuse very small ones.
    #[test]
    fn the_same_pictures_as_from_the_processor() {
        let samples = ["h264.mp4", "hevc.mov", "turned.mov", "hlg.mov"];
        let mut names = samples.map(|name| format!("../hub-media/tests/samples/{name}")).to_vec();
        names.extend(std::env::var("FILMS").iter().flat_map(|films| films.split(';').map(str::to_owned)));
        for name in names {
            let data = fs::read(&name).unwrap();
            let film = Film::open(Cursor::new(&data)).unwrap();
            let mut graphics = match Graphics::open(&film, 1280) {
                Ok(graphics) => graphics,
                Err(error) => {
                    println!("{name}: {error}");
                    continue;
                }
            };
            let mut processor = film.decoder(1280).unwrap();
            'parts: for part in film.parts().iter().take(2) {
                graphics.begin(part.from);
                processor.begin(part.from);
                let (mut some, mut others) = (Vec::new(), Vec::new());
                for sample in &part.samples {
                    let data = &data[sample.from as usize..][..sample.size];
                    some.extend(graphics.put(data, sample, false).unwrap().0);
                    others.extend(processor.put(data, sample.at, false));
                }
                match graphics.end() {
                    Ok(last) => some.extend(last),
                    Err(error) => {
                        println!("{name}: {error}");
                        break 'parts;
                    }
                }
                others.sort_by(|one, other| one.at.total_cmp(&other.at));
                println!("{name}: {} and {} pictures", some.len(), others.len());
                assert_eq!(some.len(), others.len(), "{name}");
                for (one, other) in some.iter().zip(&others) {
                    assert!((one.at - other.at).abs() < 0.001, "{name}: {} and {}", one.at, other.at);
                    let (one, other) = (film.paint(one), film.paint(other));
                    assert_eq!((one.0, one.1), (other.0, other.1), "{name}");
                    let sum: u64 = one.2.iter().zip(&other.2).map(|(a, b)| u64::from(a.abs_diff(*b))).sum();
                    let away = sum as f64 / one.2.len() as f64;
                    assert!(away < 1.5, "{name}: {away}");
                }
            }
        }
    }
}
