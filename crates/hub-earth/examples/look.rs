//! Draws one picture, to look at it.
//!
//! ```sh
//! cargo run -p hub-earth --example look -- out.png 59.9 10.7 2026-12-23T17:00:00Z [size] [radius] [right] [up] [roll] [tilt] [lens]
//! ```
//!
//! A radius below zero is the height above the ground instead, where 1 is as far as the middle of the earth.

use std::time::Instant;

use anyhow::{Context, Result};
use hub_earth::{Camera, Earth, Picture, Shot, Spot};
use hub_gpu::Scene;
use image::{Rgba, RgbaImage};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [out, latitude, longitude, moment, rest @ ..] = args.as_slice() else {
        anyhow::bail!("say where to put it, the latitude, the longitude and the moment");
    };
    let or = |index: usize, usual: f32| rest.get(index).map_or(Ok(usual), |word| word.parse());
    let size = rest.first().map_or("1100x780", String::as_str).split_once('x').context("a size is like 1100x780")?;
    let lens = or(6, 0.2126)?;
    let camera = Camera {
        over: Spot { latitude: latitude.parse()?, longitude: longitude.parse()? },
        distance: match or(1, 1.25)? {
            radius if radius < 0. => 1. - radius,
            radius => Camera::distance_for(radius, lens),
        },
        middle: [or(2, 0.42)?, or(3, -0.35)?],
        roll: or(4, 12.)?,
        tilt: or(5, 0.)?,
        lens,
    };
    let shot = Shot { size: (size.0.parse()?, size.1.parse()?), moment: moment.parse()?, camera, life: 40. };
    let started = Instant::now();
    let mut earth = Earth::new(shot.moment, None)?;
    let ready = started.elapsed();
    let Picture { size: (width, height), bytes, stride } = earth.picture(&shot)?;
    let first = started.elapsed() - ready;
    let mut fastest = first;
    for _ in 0..6 {
        let started = Instant::now();
        earth.picture(&shot)?;
        fastest = fastest.min(started.elapsed());
    }
    println!("ready after {ready:.0?}, the first picture after {first:.0?}, and later ones after {fastest:.1?}");
    RgbaImage::from_fn(width, height, |x, y| {
        let at = (y * stride + x * 4) as usize;
        Rgba([bytes[at + 2], bytes[at + 1], bytes[at], 255])
    })
    .save(out)?;
    Ok(())
}
