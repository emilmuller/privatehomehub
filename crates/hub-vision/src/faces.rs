//! Finds faces, and tells whether two are of the same person.
//!
//! These are two separate steps on purpose. Finding a face says nothing about whose it is. Only the second step makes
//! something that identifies a person, and it only happens when it is asked for.

use std::{path::Path, sync::Arc};

use aws_lc_rs::digest;
use image::{RgbImage, imageops::FilterType};
use rten::{Model, RunOptions, ThreadPool, Value};
use rten_tensor::{NdTensor, prelude::*};

use crate::{Download, Result, Vector, VisionError, fetch};

/// YuNet of May 2026 from the OpenCV Zoo. MIT licence. Small enough to be a part of the hub.
const DETECTOR: &[u8] = include_bytes!("yunet.onnx");
/// SFace from the OpenCV Zoo. Apache 2.0.
const RECOGNISER: Download = Download {
    name: "face_recognition_sface_2021dec.onnx",
    url: "https://media.githubusercontent.com/media/opencv/opencv_zoo/main/models/face_recognition_sface/face_recognition_sface_2021dec.onnx",
    sha256: "0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79",
};
/// The detector knows faces of 10 to 300 pixels. A portrait is looked at smaller, and a group as large as it gets.
const SIDES: [u32; 2] = [1280, 416];
const SURE: f32 = 0.75;
/// Two boxes that share more than this are the same face.
const SAME_PLACE: f32 = 0.3;
/// Where eyes, nose and corners of the mouth are in what the recogniser learned from, and how large that is.
const TEMPLATE: [[f32; 2]; 5] =
    [[38.2946, 51.6963], [73.5318, 51.5014], [56.0252, 71.7366], [41.5493, 92.3655], [70.7299, 92.2041]];
const FACE: u32 = 112;

/// A face in a picture. All places are shares of its width and height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seen {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Eyes, nose and corners of the mouth.
    marks: [[f32; 2]; 5],
    sure: f32,
}

/// Cheap to clone.
#[derive(Clone)]
pub struct Faces(Arc<Inner>);

struct Inner {
    detector: Model,
    recogniser: Model,
    threads: Arc<ThreadPool>,
}

impl Faces {
    /// How similar two faces of the same person are at least. The recogniser's makers suggest 0.363, which lets one of
    /// a thousand strangers through. A wrong name is worse than none.
    pub const SAME: f32 = 0.42;
    /// Goes with every vector.
    pub const MODEL: &str = "sface-2021dec";

    /// Downloads what is missing into `folder` (39 MB).
    pub async fn open(folder: &Path) -> Result<Self> {
        tokio::fs::create_dir_all(folder).await?;
        fetch(&RECOGNISER, folder).await?;
        let content = tokio::fs::read(folder.join(RECOGNISER.name)).await?;
        // Of the 39 MB on the disk, a few may have changed since the download.
        if data_encoding::HEXLOWER.encode(digest::digest(&digest::SHA256, &content).as_ref()) != RECOGNISER.sha256 {
            return Err(VisionError::Damaged(RECOGNISER.name));
        }
        tokio::task::spawn_blocking(move || {
            let threads = std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2));
            Ok(Self(Arc::new(Inner {
                detector: Model::load_static_slice(DETECTOR).map_err(failed)?,
                recogniser: Model::load(content).map_err(failed)?,
                threads: Arc::new(ThreadPool::with_num_threads(threads)),
            })))
        })
        .await?
    }

    /// All faces, from left to right.
    pub async fn find(&self, picture: Arc<RgbImage>) -> Result<Vec<Seen>> {
        let this = self.0.clone();
        tokio::task::spawn_blocking(move || this.find(&picture)).await?
    }

    /// What makes a face different from others.
    pub async fn describe(&self, picture: Arc<RgbImage>, face: Seen) -> Result<Vector> {
        let this = self.0.clone();
        tokio::task::spawn_blocking(move || this.describe(&picture, &face)).await?
    }
}

fn failed(error: impl std::fmt::Display) -> VisionError {
    VisionError::Faces(error.to_string())
}

impl Inner {
    fn run(&self, model: &Model, input: NdTensor<f32, 4>, outputs: &[&str]) -> Result<Vec<NdTensor<f32, 3>>> {
        let ids = outputs.iter().map(|name| model.node_id(name)).collect::<Result<Vec<_>, _>>().map_err(failed)?;
        let options = Some(RunOptions::default().with_thread_pool(Some(self.threads.clone())));
        let input = vec![(model.input_ids()[0], input.into())];
        let values = model.run(input, &ids, options).map_err(failed)?;
        values.into_iter().map(|value: Value| value.try_into().map_err(failed)).collect()
    }

    fn find(&self, picture: &RgbImage) -> Result<Vec<Seen>> {
        let mut found = Vec::new();
        let longest = picture.width().max(picture.height());
        for (n, side) in SIDES.into_iter().enumerate() {
            // Making a small picture larger shows nothing new.
            if n > 0 && longest <= side {
                break;
            }
            found.extend(self.find_at(picture, side.min(longest))?);
        }
        found.sort_by(|a: &Seen, b| b.sure.total_cmp(&a.sure));
        let mut faces: Vec<Seen> = Vec::new();
        for face in found {
            if faces.iter().all(|other| overlap(other, &face) < SAME_PLACE) {
                faces.push(face);
            }
        }
        faces.sort_by(|a, b| a.x.total_cmp(&b.x));
        Ok(faces)
    }

    /// Looks at the picture with its longer side this long.
    fn find_at(&self, picture: &RgbImage, side: u32) -> Result<Vec<Seen>> {
        let scale = side as f32 / picture.width().max(picture.height()) as f32;
        let size = |length: u32| ((length as f32 * scale).round() as u32).max(1);
        let small =
            image::imageops::resize(picture, size(picture.width()), size(picture.height()), FilterType::Triangle);
        let (width, height) = small.dimensions();
        // Sides have to be multiples of 32. What is missing stays black.
        let (wide, high) = (width.next_multiple_of(32) as usize, height.next_multiple_of(32) as usize);
        let mut input = NdTensor::<f32, 4>::zeros([1, 3, high, wide]);
        for (x, y, pixel) in small.enumerate_pixels() {
            for channel in 0..3 {
                // It learned from pictures with blue first.
                input[[0, 2 - channel, y as usize, x as usize]] = f32::from(pixel.0[channel]);
            }
        }
        const NAMES: [&str; 12] = [
            "cls_8", "obj_8", "bbox_8", "kps_8", "cls_16", "obj_16", "bbox_16", "kps_16", "cls_32", "obj_32",
            "bbox_32", "kps_32",
        ];
        let outputs = self.run(&self.detector, input, &NAMES)?;
        let mut found = Vec::new();
        for (outputs, stride) in outputs.chunks_exact(4).zip([8_usize, 16, 32]) {
            let [class, object, places, marks] = outputs else { unreachable!("chunks of four") };
            let columns = wide / stride;
            let step = stride as f32;
            for n in 0..class.size(1) {
                let sure = (class[[0, n, 0]].clamp(0., 1.) * object[[0, n, 0]].clamp(0., 1.)).sqrt();
                if sure < SURE {
                    continue;
                }
                let (column, row) = ((n % columns) as f32, (n / columns) as f32);
                let (across, down) = ((column + places[[0, n, 0]]) * step, (row + places[[0, n, 1]]) * step);
                let (w, h) = (places[[0, n, 2]].exp() * step, places[[0, n, 3]].exp() * step);
                let (width, height) = (width as f32, height as f32);
                let left = ((across - w / 2.) / width).clamp(0., 1.);
                let top = ((down - h / 2.) / height).clamp(0., 1.);
                found.push(Seen {
                    x: left,
                    y: top,
                    width: ((across + w / 2.) / width).clamp(0., 1.) - left,
                    height: ((down + h / 2.) / height).clamp(0., 1.) - top,
                    marks: std::array::from_fn(|mark| {
                        [
                            (marks[[0, n, mark * 2]] + column) * step / width,
                            (marks[[0, n, mark * 2 + 1]] + row) * step / height,
                        ]
                    }),
                    sure,
                });
            }
        }
        Ok(found)
    }

    fn describe(&self, picture: &RgbImage, face: &Seen) -> Result<Vector> {
        let (width, height) = (picture.width() as f32, picture.height() as f32);
        let marks = face.marks.map(|[x, y]| [x * width, y * height]);
        let [a, b, dx, dy] = placing(&TEMPLATE, &marks);
        // Large faces are made smaller first, because picking single pixels out of them looks grainy.
        let mut input = NdTensor::<f32, 4>::zeros([1, 3, FACE as usize, FACE as usize]);
        let samples = (a.hypot(b).ceil() as u32).clamp(1, 8);
        for y in 0..FACE {
            for x in 0..FACE {
                let mut sum = [0.0; 3];
                for n in 0..samples * samples {
                    let inside = |n: u32| (n as f32 + 0.5) / samples as f32 - 0.5;
                    let (u, v) = (x as f32 + inside(n % samples), y as f32 + inside(n / samples));
                    let pixel = pixel(picture, a * u - b * v + dx, b * u + a * v + dy);
                    (0..3).for_each(|channel| sum[channel] += pixel[channel]);
                }
                for (channel, sum) in sum.into_iter().enumerate() {
                    input[[0, channel, y as usize, x as usize]] = sum / (samples * samples) as f32;
                }
            }
        }
        let ids = [self.recogniser.output_ids()[0]];
        let options = Some(RunOptions::default().with_thread_pool(Some(self.threads.clone())));
        let input = vec![(self.recogniser.input_ids()[0], input.into())];
        let [numbers] = self.recogniser.run_n(input, ids, options).map_err(failed)?;
        let numbers: NdTensor<f32, 2> = numbers.try_into().map_err(failed)?;
        Ok(Vector::new(&numbers.to_vec()))
    }
}

/// Between four pixels. Outside of the picture it is black.
fn pixel(picture: &RgbImage, x: f32, y: f32) -> [f32; 3] {
    let (left, top) = (x.floor(), y.floor());
    let (right, below) = (x - left, y - top);
    let mut sum = [0.0; 3];
    for (dx, dy, share) in [
        (0., 0., (1. - right) * (1. - below)),
        (1., 0., right * (1. - below)),
        (0., 1., (1. - right) * below),
        (1., 1., right * below),
    ] {
        let (x, y) = (left + dx, top + dy);
        if x >= 0. && y >= 0. && x < picture.width() as f32 && y < picture.height() as f32 {
            let there = picture.get_pixel(x as u32, y as u32).0;
            (0..3).for_each(|channel| sum[channel] += f32::from(there[channel]) * share);
        }
    }
    sum
}

/// The turn, size and shift that bring `from` as close to `to` as possible: `x' = ax - by + dx`, `y' = bx + ay + dy`.
fn placing(from: &[[f32; 2]; 5], to: &[[f32; 2]; 5]) -> [f32; 4] {
    let middle = |points: &[[f32; 2]; 5]| [0, 1].map(|n| points.iter().map(|point| point[n]).sum::<f32>() / 5.);
    let ([fx, fy], [tx, ty]) = (middle(from), middle(to));
    let (mut along, mut across, mut spread) = (0., 0., 0.);
    for (f, t) in from.iter().zip(to) {
        let (x, y, u, v) = (f[0] - fx, f[1] - fy, t[0] - tx, t[1] - ty);
        along += x * u + y * v;
        across += x * v - y * u;
        spread += x * x + y * y;
    }
    let (a, b) = (along / spread, across / spread);
    [a, b, tx - a * fx + b * fy, ty - b * fx - a * fy]
}

/// How much of two faces is shared, between 0 and 1.
fn overlap(a: &Seen, b: &Seen) -> f32 {
    let width = (a.x + a.width).min(b.x + b.width) - a.x.max(b.x);
    let height = (a.y + a.height).min(b.y + b.height) - a.y.max(b.y);
    let shared = width.max(0.) * height.max(0.);
    shared / (a.width * a.height + b.width * b.height - shared).max(f32::MIN_POSITIVE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turned_face_is_put_upright() {
        // Turned by 90 degrees, twice as large, and somewhere else.
        let there = TEMPLATE.map(|[x, y]| [100. - 2. * y, 30. + 2. * x]);
        let [a, b, dx, dy] = placing(&TEMPLATE, &there);
        for ([x, y], [u, v]) in TEMPLATE.into_iter().zip(there) {
            assert!((a * x - b * y + dx - u).abs() < 0.01 && (b * x + a * y + dy - v).abs() < 0.01);
        }
    }
}
