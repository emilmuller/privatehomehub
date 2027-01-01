//! Draws one picture for each line that it reads, to look at them.
//!
//! ```sh
//! # With `rounds=4` nothing moves, and the clouds get so many rounds for each picture.
//! echo "noon 59.9 10.7 2026-06-21T11:00:00Z low=0.4 wind=4" | cargo run -p hub-sky --example look -- folder 1100x700
//! ```

use std::{io::stdin, time::Instant};

use anyhow::{Context, Result};
use hub_gpu::Scene;
use hub_sky::{Glass, Picture, Shot, Sky, Weather};
use image::{Rgb, RgbImage};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let folder = args.first().context("say where to put them")?;
    let size = args.get(1).map_or("1100x700", String::as_str).split_once('x').context("a size is like 1100x700")?;
    let size: (u32, u32) = (size.0.parse()?, size.1.parse()?);
    let started = Instant::now();
    let mut sky = Sky::new(None)?;
    println!("ready after {:.0?} on {}", started.elapsed(), sky.gpu().name);
    for line in stdin().lines() {
        let line = line?;
        let mut words = line.split_whitespace();
        let mut next = || words.next().context("a line is a name, latitude, longitude, moment and the weather");
        let (name, latitude, longitude, moment) = (next()?, next()?.parse()?, next()?.parse()?, next()?.parse()?);
        let mut shot = Shot {
            size,
            scale: 1.,
            place: (latitude, longitude),
            moment,
            weather: Weather { wind_from: 270., ..Weather::default() },
            life: 40.,
            drift: [0., 0.],
            horizon: 0.765,
            glass: Glass::default(),
            words: None,
            rounds: 1,
        };
        let (mut pictures, mut is_still) = (24, false);
        for word in words {
            let (what, much) = word.split_once('=').context("weather is like rain=2")?;
            let much: f32 = much.parse()?;
            let weather = &mut shot.weather;
            match what {
                "low" => weather.low = much,
                "middle" => weather.middle = much,
                "high" => weather.high = much,
                "rain" => weather.rain = much,
                "snow" => weather.snow = much,
                "fog" => weather.fog = much,
                "thunder" => weather.thunder = much,
                "wind" => weather.wind = much,
                "from" => weather.wind_from = much,
                "aurora" => weather.aurora = much,
                "life" => shot.life = much,
                "drift" => shot.drift[0] = much,
                "pictures" => pictures = much as u32,
                "rounds" => (shot.rounds, is_still) = (much as u32, true),
                "glass" => {
                    let (width, height) = (size.0 as f32, size.1 as f32);
                    let (left, right) = (16., width - 16.);
                    shot.glass = Glass { left, top: height * (1. - much), right, bottom: height - 16., round: 14. };
                    shot.words = Some([0.5, 0.6]);
                }
                _ => anyhow::bail!("there is no {what} in the weather"),
            }
        }
        // Each picture makes the clouds of the last one finer.
        let mut picture = sky.picture(&shot)?;
        let started = Instant::now();
        for _ in 1..pictures {
            shot.life += if is_still { 0. } else { 0.017 };
            picture = sky.picture(&shot)?;
        }
        println!("{name}: {:.1?} for each picture", started.elapsed() / (pictures - 1).max(1));
        let Picture { size: (width, height), bytes, stride } = picture;
        RgbImage::from_fn(width, height, |x, y| {
            let at = (y * stride + x * 4) as usize;
            Rgb([bytes[at + 2], bytes[at + 1], bytes[at]])
        })
        .save(format!("{folder}/{name}.png"))?;
    }
    Ok(())
}
