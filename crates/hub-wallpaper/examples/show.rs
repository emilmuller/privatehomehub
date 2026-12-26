//! Shows a wallpaper until its input ends, and does what each line of that says:
//!
//! ```sh
//! cargo run -p hub-wallpaper --example show -- snowy-church
//! ```
//!
//! A line is the name of another scene or the path of a photo, `still` or `moves`, or `behind <folder>` for pictures of
//! what glass in front of it shows. `HUB_WALLPAPER_MOVES=1` lets it move without a graphics card as well.

use std::{io::stdin, path::Path, sync::Arc, time::Instant};

use anyhow::{Context, Result};
use hub_protocol::background::Scene;
use hub_scenes::Spot;
use hub_wallpaper::{News, Shows, Wallpaper};
use image::{DynamicImage, RgbaImage, imageops::FilterType};
use tracing::Level;
use tracing_subscriber::{filter::Targets, prelude::*};

fn main() -> Result<()> {
    let ours = Targets::new().with_default(Level::WARN).with_target("hub_wallpaper", Level::DEBUG);
    tracing_subscriber::registry().with(tracing_subscriber::fmt::layer().with_ansi(false).with_filter(ours)).init();
    let began = Instant::now();
    let news = move |news| match news {
        News::Rests(why) => println!("{:.1?} rests: {why:?}", began.elapsed()),
        News::Changed => println!("{:.1?} changed", began.elapsed()),
        News::Failed(error) => println!("{:.1?} failed: {error:#}", began.elapsed()),
    };
    let first = std::env::args().nth(1).context("say which scene or photo")?;
    let wallpaper = Wallpaper::begin(shows(&first)?, true, news)?;
    for line in stdin().lines() {
        let line = line?;
        match line.trim_start_matches('\u{feff}').trim() {
            "still" => wallpaper.may_move(false),
            "moves" => wallpaper.may_move(true),
            line if line.starts_with("behind ") => {
                for (number, behind) in wallpaper.behind().recv()?.into_iter().enumerate() {
                    let mut picture = behind.picture;
                    picture.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
                    let path = Path::new(&line["behind ".len()..]).join(format!("behind-{number}.jpg"));
                    DynamicImage::from(picture).into_rgb8().save(path)?;
                    println!("{:.1?} saved, from {} and {}", began.elapsed(), behind.left, behind.top);
                }
            }
            other => wallpaper.show(shows(other)?),
        }
    }
    drop(wallpaper);
    // It goes softly.
    std::thread::sleep(std::time::Duration::from_secs(1));
    Ok(())
}

fn shows(name: &str) -> Result<Shows> {
    if let Some(scene) = Scene::named(name) {
        return Ok(Shows::Scene { scene, home: Spot { latitude: 59.9, longitude: 10.7 } });
    }
    let photo = image::open(name).with_context(|| format!("{name} is no scene and no photo"))?;
    Ok(Shows::Photo(Arc::new(move |(width, height)| -> RgbaImage {
        let mut picture = photo.resize_to_fill(width, height, FilterType::Triangle).into_rgba8();
        picture.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
        picture
    })))
}
