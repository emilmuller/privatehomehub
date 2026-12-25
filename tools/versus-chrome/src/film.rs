//! The recording that is sent, and what arrives, for the score.

use std::{
    fs::File,
    io::{BufWriter, Write},
    path::Path,
};

pub const WIDTH: u32 = 1280;
pub const HEIGHT: u32 = 720;
pub const PACE: u32 = 30;
const SIZE: usize = (WIDTH * HEIGHT * 3 / 2) as usize;

pub struct Film(Vec<u8>);

impl Film {
    pub fn open(path: &Path) -> Self {
        let film = std::fs::read(path).expect("the film can be read");
        assert!(film.len() >= SIZE * 2 && film.len().is_multiple_of(SIZE));
        Self(film)
    }

    /// Plays to its end and backwards again, so that it never jumps.
    pub fn picture(&self, n: usize) -> &[u8] {
        let all = self.0.len() / SIZE;
        let n = n % (2 * all - 2);
        let n = if n < all { n } else { 2 * all - 2 - n };
        &self.0[n * SIZE..][..SIZE]
    }
}

/// How much each pixel of a smaller row takes from which of the larger one.
fn shares(from: usize, to: usize) -> Vec<(usize, Vec<f32>)> {
    let ratio = from as f32 / to as f32;
    let share = |n: usize| {
        let middle = (n as f32 + 0.5) * ratio - 0.5;
        let first = (middle - ratio).ceil().max(0.) as usize;
        let last = ((middle + ratio).floor() as usize).min(from - 1);
        let all: Vec<f32> = (first..=last).map(|x| (1. - (x as f32 - middle).abs() / ratio).max(0.)).collect();
        let sum: f32 = all.iter().sum();
        (first, all.into_iter().map(|share| share / sum).collect())
    };
    (0..to).map(share).collect()
}

fn shrink_plane(from: &[u8], width: usize, height: usize, to_width: usize, to_height: usize, out: &mut Vec<u8>) {
    let (across, down) = (shares(width, to_width), shares(height, to_height));
    let rows: Vec<f32> = from
        .chunks_exact(width)
        .flat_map(|row| {
            across.iter().map(|(first, shares)| {
                row[*first..].iter().zip(shares).map(|(pixel, share)| f32::from(*pixel) * share).sum::<f32>()
            })
        })
        .collect();
    let mut sums = vec![0_f32; to_width];
    for (first, shares) in down {
        sums.fill(0.);
        for (row, share) in rows[first * to_width..].chunks_exact(to_width).zip(shares) {
            sums.iter_mut().zip(row).for_each(|(sum, pixel)| *sum += pixel * share);
        }
        out.extend(sums.iter().map(|sum| (sum + 0.5) as u8));
    }
}

pub fn shrink(from: &[u8], width: u32, height: u32) -> Vec<u8> {
    if (width, height) == (WIDTH, HEIGHT) {
        return from.to_vec();
    }
    let (w, h, to_w, to_h) = (WIDTH as usize, HEIGHT as usize, width as usize, height as usize);
    let mut out = Vec::with_capacity(to_w * to_h * 3 / 2);
    let (light, colors) = from.split_at(w * h);
    shrink_plane(light, w, h, to_w, to_h, &mut out);
    for plane in colors.chunks_exact(w * h / 4) {
        shrink_plane(plane, w / 2, h / 2, to_w / 2, to_h / 2, &mut out);
    }
    out
}

/// What arrived: which picture, when it was filmed and seen in milliseconds, and the picture.
pub struct Seen(BufWriter<File>);

impl Seen {
    pub fn new(path: &Path) -> Self {
        Self(BufWriter::new(File::create(path).expect("there is a place for the results")))
    }

    pub fn add(&mut self, n: u32, filmed: f64, seen: f64, width: u32, height: u32, picture: &[u8]) {
        let mut head = Vec::with_capacity(28);
        head.extend(n.to_le_bytes());
        head.extend(filmed.to_le_bytes());
        head.extend(seen.to_le_bytes());
        head.extend(width.to_le_bytes());
        head.extend(height.to_le_bytes());
        self.0.write_all(&head).and_then(|()| self.0.write_all(picture)).expect("there is room for the results");
    }
}
