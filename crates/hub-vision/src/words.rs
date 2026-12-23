//! Reads what is written in a picture, such as a photo of a receipt or a scanned letter.
//!
//! One model marks where there is writing, and another reads each line. Both are small, so that a small computer can
//! read a page in a few seconds, and one line after the other needs little memory.

use std::{path::Path, sync::Arc};

use aws_lc_rs::digest;
use image::{RgbImage, imageops};
use rten::{Model, RunOptions, ThreadPool, Value};
use rten_tensor::{NdTensor, prelude::*};

use crate::{Download, Result, VisionError, fetch};

/// PP-OCRv6 small from PaddleOCR, Apache 2.0. The one model reads fifty languages, with all their letters.
const FINDER: Download = Download {
    name: "pp-ocrv6_small_det.onnx",
    url: "https://github.com/GreatV/oar-ocr/releases/download/v0.7.0/pp-ocrv6_small_det.onnx",
    sha256: "d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e",
};
const READER: Download = Download {
    name: "pp-ocrv6_small_rec.onnx",
    url: "https://github.com/GreatV/oar-ocr/releases/download/v0.7.0/pp-ocrv6_small_rec.onnx",
    sha256: "5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634",
};
const LETTERS: Download = Download {
    name: "ppocrv6_dict.txt",
    url: "https://github.com/GreatV/oar-ocr/releases/download/v0.7.0/ppocrv6_dict.txt",
    sha256: "b5f2bfe2bdd9448429e3e82b51c789775d9b42f2403d082b00662eb77e401c5d",
};

/// The longer side of a picture while looking for writing. Small print on a whole page is still found at this size.
const LONGEST: u32 = 1280;
/// How sure the finder is of a point that belongs to writing, and on average of a whole line.
const POINT: f32 = 0.2;
const LINE: f32 = 0.45;
/// It marks the middle of the letters. This is how much is missing around that.
const AROUND: f32 = 1.7;
/// The reader sees lines of this height.
const HEIGHT: usize = 48;
/// And no line longer than this. That is about 200 letters.
const WIDEST: usize = 3200;
/// Lines that the reader is less sure of are mostly patterns that are no writing at all.
const READABLE: f32 = 0.6;
/// How sure it is on average of a paper that lies the right way up. Upside down it still sees letters in it, but fewer.
const CLEAR: f32 = 0.88;
/// A photo of a wall of posters does not need to be read to the end.
const MOST_LINES: usize = 600;

/// Something that is written in one line.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub text: String,
    /// How sure the reader is, up to 1.
    pub sure: f32,
    /// The middle, the direction and the size, in pixels of the picture.
    place: Slanted,
}

/// Cheap to clone.
#[derive(Clone)]
pub struct Words(Arc<Inner>);

struct Inner {
    finder: Model,
    reader: Model,
    letters: Vec<String>,
    threads: Arc<ThreadPool>,
}

impl Words {
    /// Goes with every text that was read, to read again what an older one did not understand.
    pub const MODEL: &str = "pp-ocrv6-small";

    /// Downloads what is missing into `folder` (31 MB).
    pub async fn open(folder: &Path) -> Result<Self> {
        tokio::fs::create_dir_all(folder).await?;
        let mut contents = Vec::new();
        for file in [&FINDER, &READER, &LETTERS] {
            fetch(file, folder).await?;
            let content = tokio::fs::read(folder.join(file.name)).await?;
            if data_encoding::HEXLOWER.encode(digest::digest(&digest::SHA256, &content).as_ref()) != file.sha256 {
                return Err(VisionError::Damaged(file.name));
            }
            contents.push(content);
        }
        tokio::task::spawn_blocking(move || {
            let letters = contents.pop().unwrap_or_default();
            let reader = Model::load(contents.pop().unwrap_or_default()).map_err(failed)?;
            let finder = Model::load(contents.pop().unwrap_or_default()).map_err(failed)?;
            let letters = String::from_utf8(letters).map_err(failed)?;
            let letters = letters.lines().map(str::to_owned).chain([" ".to_owned()]).collect();
            // It has all the time in the world, and everything else that the computer does comes first.
            let threads = std::thread::available_parallelism().map_or(1, |n| (n.get() / 4).max(1));
            let threads = Arc::new(ThreadPool::with_num_threads(threads));
            Ok(Self(Arc::new(Inner { finder, reader, letters, threads })))
        })
        .await?
    }

    /// Everything that is written in the picture, from top to bottom. Blocks for seconds.
    pub fn read(&self, picture: &RgbImage) -> Result<Vec<Line>> {
        self.0.read(picture)
    }
}

/// The lines as one text. What stands next to each other is in the same line, such as something on a receipt and what
/// it cost.
pub fn text_of(lines: &[Line]) -> String {
    let mut rows: Vec<Vec<&Line>> = Vec::new();
    for line in lines {
        let height = line.place.high;
        let same = rows.iter_mut().rev().take(4).find(|row| {
            row.iter().any(|other| (other.place.y - line.place.y).abs() < 0.5 * height.min(other.place.high))
                && row
                    .iter()
                    .all(|other| (other.place.x - line.place.x).abs() > 0.45 * (other.place.wide + line.place.wide))
        });
        match same {
            Some(row) => row.push(line),
            None => rows.push(vec![line]),
        }
    }
    let mut text = String::new();
    for mut row in rows {
        row.sort_by(|a, b| a.place.x.total_cmp(&b.place.x));
        let words: Vec<&str> = row.iter().map(|line| line.text.as_str()).collect();
        text.push_str(&words.join("  "));
        text.push('\n');
    }
    text
}

fn failed(error: impl std::fmt::Display) -> VisionError {
    VisionError::Words(error.to_string())
}

impl Inner {
    fn run(&self, model: &Model, input: NdTensor<f32, 4>) -> Result<Value> {
        let options = Some(RunOptions::default().with_thread_pool(Some(self.threads.clone())));
        let input = vec![(model.input_ids()[0], input.into())];
        let mut values = model.run(input, &[model.output_ids()[0]], options).map_err(failed)?;
        values.pop().ok_or_else(|| failed("no answer"))
    }

    fn read(&self, picture: &RgbImage) -> Result<Vec<Line>> {
        let (lines, places) = self.read_as_it_lies(picture)?;
        // Papers are photographed from all sides. If most of it is unreadable or on its side, another way up is better.
        let on_side = places.iter().filter(|place| place.high > 1.5 * place.wide).count();
        let score = |lines: &[Line]| lines.iter().map(|line| line.sure * line.text.chars().count() as f32).sum::<f32>();
        let letters = lines.iter().map(|line| line.text.chars().count()).sum::<usize>() as f32;
        let is_fine = lines.len() * 3 >= places.len() * 2
            && on_side * 2 < places.len().max(1)
            && score(&lines) >= CLEAR * letters;
        if places.len() < 3 || is_fine {
            return Ok(lines);
        }
        let turned = if on_side * 2 >= places.len() {
            vec![imageops::rotate90(picture), imageops::rotate270(picture)]
        } else {
            vec![imageops::rotate180(picture)]
        };
        let mut best = lines;
        for picture in turned {
            let (lines, _) = self.read_as_it_lies(&picture)?;
            if score(&lines) > score(&best) {
                best = lines;
            }
        }
        Ok(best)
    }

    fn read_as_it_lies(&self, picture: &RgbImage) -> Result<(Vec<Line>, Vec<Slanted>)> {
        let mut places = self.find(picture)?;
        places.sort_by(|a, b| a.y.total_cmp(&b.y));
        places.truncate(MOST_LINES);
        let mut lines = Vec::new();
        for place in &places {
            let (text, sure) = self.read_line(picture, place)?;
            if sure >= READABLE && !text.trim().is_empty() {
                lines.push(Line { text: text.trim().to_owned(), sure, place: *place });
            }
        }
        // Hardly anybody holds a camera straight. From here on it is as if they had.
        let mut angles: Vec<f32> =
            lines.iter().filter(|l| l.place.wide > 3. * l.place.high).map(|l| l.place.angle).collect();
        angles.sort_by(f32::total_cmp);
        let (sin, cos) = angles.get(angles.len() / 2).copied().unwrap_or(0.).sin_cos();
        for Line { place, .. } in &mut lines {
            (place.x, place.y) = (place.x * cos + place.y * sin, place.y * cos - place.x * sin);
        }
        lines.sort_by(|a, b| a.place.y.total_cmp(&b.place.y));
        Ok((lines, places))
    }

    /// Where there is writing.
    fn find(&self, picture: &RgbImage) -> Result<Vec<Slanted>> {
        let (width, height) = picture.dimensions();
        let scale = (LONGEST as f32 / width.max(height) as f32).min(1.);
        let fit = |side: u32| ((side as f32 * scale / 32.).round() as u32).max(1) * 32;
        let (wide, high) = (fit(width), fit(height));
        let small = imageops::thumbnail(picture, wide, high);
        let mut input = NdTensor::<f32, 4>::zeros([1, 3, high as usize, wide as usize]);
        const MIDDLE: [f32; 3] = [0.485, 0.456, 0.406];
        const SPREAD: [f32; 3] = [0.229, 0.224, 0.225];
        for (x, y, pixel) in small.enumerate_pixels() {
            for channel in 0..3 {
                // It learned from pictures with blue first.
                let value = f32::from(pixel.0[2 - channel]) / 255.;
                input[[0, channel, y as usize, x as usize]] = (value - MIDDLE[channel]) / SPREAD[channel];
            }
        }
        let map: NdTensor<f32, 4> = self.run(&self.finder, input)?.try_into().map_err(failed)?;
        let (rows, columns) = (map.size(2), map.size(3));
        let map: Vec<f32> = map.iter().copied().collect();
        let (across, down) = (width as f32 / columns as f32, height as f32 / rows as f32);
        let mut places = Vec::new();
        for points in marked(&map, columns) {
            let sure = points.iter().map(|&at| map[at]).sum::<f32>() / points.len() as f32;
            if sure < LINE || points.len() < 12 {
                continue;
            }
            // In pixels of the picture, because its sides may have been shortened differently.
            let corners = points.iter().flat_map(|&at| {
                let (x, y) = ((at % columns) as f32, (at / columns) as f32);
                [[x, y], [x + 1., y], [x, y + 1.], [x + 1., y + 1.]].map(|[x, y]| [x * across, y * down])
            });
            let Some(mut place) = Slanted::around(corners.collect()) else { continue };
            let more = AROUND * place.wide * place.high / (place.wide + place.high);
            place.wide += more;
            place.high += more;
            places.push(place);
        }
        Ok(places)
    }

    fn read_line(&self, picture: &RgbImage, place: &Slanted) -> Result<(String, f32)> {
        let wide = (HEIGHT as f32 * place.wide / place.high).round() as usize;
        let wide = wide.clamp(16, WIDEST).next_multiple_of(8);
        let mut input = NdTensor::<f32, 4>::zeros([1, 3, HEIGHT, wide]);
        let (sin, cos) = place.angle.sin_cos();
        let (step_x, step_y) = (place.wide / wide as f32, place.high / HEIGHT as f32);
        // Several points for each one of a line that is made smaller, or thin strokes go missing.
        let samples = (step_y.ceil() as usize).clamp(1, 4);
        for row in 0..HEIGHT {
            for column in 0..wide {
                let mut sum = [0.; 3];
                for n in 0..samples * samples {
                    let part = |n: usize| (n as f32 + 0.5) / samples as f32;
                    let x = (column as f32 + part(n % samples)) * step_x - place.wide / 2.;
                    let y = (row as f32 + part(n / samples)) * step_y - place.high / 2.;
                    let there = pixel(picture, place.x + x * cos - y * sin, place.y + x * sin + y * cos);
                    (0..3).for_each(|channel| sum[channel] += there[channel]);
                }
                for channel in 0..3 {
                    let value = sum[2 - channel] / (samples * samples) as f32;
                    input[[0, channel, row, column]] = value / 127.5 - 1.;
                }
            }
        }
        let steps: NdTensor<f32, 3> = self.run(&self.reader, input)?.try_into().map_err(failed)?;
        let kinds = steps.size(2);
        let steps: Vec<f32> = steps.iter().copied().collect();
        let (mut text, mut sure, mut count, mut last) = (String::new(), 0., 0, 0);
        for step in steps.chunks_exact(kinds) {
            let (best, value) =
                step.iter().enumerate().fold((0, f32::MIN), |best, (n, &v)| if v > best.1 { (n, v) } else { best });
            // The first one stands for nothing. The same one twice in a row is one letter.
            if best != 0 && best != last {
                text.push_str(self.letters.get(best - 1).map_or("", String::as_str));
                sure += value;
                count += 1;
            }
            last = best;
        }
        Ok((text, if count == 0 { 0. } else { sure / count as f32 }))
    }
}

/// The colour between four pixels. Outside, it is that of the edge.
fn pixel(picture: &RgbImage, x: f32, y: f32) -> [f32; 3] {
    let (width, height) = (picture.width() as i32, picture.height() as i32);
    let (x, y) = (x - 0.5, y - 0.5);
    let (left, top) = (x.floor(), y.floor());
    let (right, below) = (x - left, y - top);
    let at = |x: i32, y: i32| picture.get_pixel(x.clamp(0, width - 1) as u32, y.clamp(0, height - 1) as u32).0;
    let (left, top) = (left as i32, top as i32);
    let corners = [
        (at(left, top), (1. - right) * (1. - below)),
        (at(left + 1, top), right * (1. - below)),
        (at(left, top + 1), (1. - right) * below),
        (at(left + 1, top + 1), right * below),
    ];
    std::array::from_fn(|channel| corners.iter().map(|(color, share)| f32::from(color[channel]) * share).sum())
}

/// The points of each spot in the map that is connected.
fn marked(map: &[f32], columns: usize) -> Vec<Vec<usize>> {
    let mut seen = vec![false; map.len()];
    let mut spots = Vec::new();
    for start in 0..map.len() {
        if seen[start] || map[start] <= POINT {
            continue;
        }
        seen[start] = true;
        let mut spot = vec![start];
        let mut next = 0;
        while let Some(&at) = spot.get(next) {
            next += 1;
            let column = at % columns;
            let near = [
                (column > 0).then(|| at - 1),
                (column + 1 < columns).then_some(at + 1),
                at.checked_sub(columns),
                Some(at + columns).filter(|at| *at < map.len()),
            ];
            for at in near.into_iter().flatten() {
                if !seen[at] && map[at] > POINT {
                    seen[at] = true;
                    spot.push(at);
                }
            }
        }
        spots.push(spot);
    }
    spots
}

/// A rectangle that may be turned.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Slanted {
    x: f32,
    y: f32,
    wide: f32,
    high: f32,
    /// How far it is turned, clockwise.
    angle: f32,
}

impl Slanted {
    /// The smallest one with all points in it.
    fn around(points: Vec<[f32; 2]>) -> Option<Self> {
        let hull = hull(points);
        let mut best: Option<Self> = None;
        for (n, from) in hull.iter().enumerate() {
            let to = hull[(n + 1) % hull.len()];
            let mut angle = (to[1] - from[1]).atan2(to[0] - from[0]);
            // Writing goes from left to right, or it is on its side.
            while angle > std::f32::consts::FRAC_PI_4 {
                angle -= std::f32::consts::FRAC_PI_2;
            }
            while angle < -std::f32::consts::FRAC_PI_4 {
                angle += std::f32::consts::FRAC_PI_2;
            }
            let (sin, cos) = angle.sin_cos();
            let mut edges = [f32::MAX, f32::MIN, f32::MAX, f32::MIN];
            for [x, y] in &hull {
                let (u, v) = (x * cos + y * sin, y * cos - x * sin);
                edges = [edges[0].min(u), edges[1].max(u), edges[2].min(v), edges[3].max(v)];
            }
            let [left, right, top, bottom] = edges;
            let (wide, high) = (right - left, bottom - top);
            if best.is_none_or(|best| wide * high < best.wide * best.high) {
                let (u, v) = ((left + right) / 2., (top + bottom) / 2.);
                best = Some(Self { x: u * cos - v * sin, y: u * sin + v * cos, wide, high, angle });
            }
        }
        best.filter(|best| best.wide >= 3. && best.high >= 3.)
    }
}

/// The outermost points, one after the other.
fn hull(mut points: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    let turns_left =
        |a: [f32; 2], b: [f32; 2], c: [f32; 2]| (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]) > 0.;
    let side = |points: &mut dyn Iterator<Item = [f32; 2]>| {
        let mut side: Vec<[f32; 2]> = Vec::new();
        for point in points {
            while let [.., a, b] = side[..] {
                if turns_left(a, b, point) {
                    break;
                }
                side.pop();
            }
            side.push(point);
        }
        side.pop();
        side
    };
    let mut all = side(&mut points.iter().copied());
    all.extend(side(&mut points.iter().rev().copied()));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turned_line_is_surrounded_closely() {
        let (sin, cos) = 0.2_f32.sin_cos();
        let points = (0..=100).flat_map(|x| (0..=10).map(move |y| [x as f32, y as f32]));
        let points = points.map(|[x, y]| [50. + x * cos - y * sin, 20. + x * sin + y * cos]).collect();
        let place = Slanted::around(points).unwrap();
        assert!((place.wide - 100.).abs() < 0.5 && (place.high - 10.).abs() < 0.5, "{place:?}");
        assert!((place.angle - 0.2).abs() < 0.01, "{place:?}");
    }

    #[test]
    fn what_stands_next_to_each_other_is_one_line() {
        let line = |text: &str, x, y, wide| Line {
            text: text.into(),
            sure: 1.,
            place: Slanted { x, y, wide, high: 20., angle: 0. },
        };
        let lines =
            [line("Total", 60., 98., 60.), line("249,00", 400., 101., 80.), line("Thank you", 100., 130., 100.)];
        assert_eq!(text_of(&lines), "Total  249,00\nThank you\n");
    }
}
