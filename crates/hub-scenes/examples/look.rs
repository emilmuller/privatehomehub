//! Draws themes, to look at them.
//!
//! ```sh
//! cargo run -p hub-scenes --example look -- <folder> winter,mars [size] [seconds] [arrived] [down] [moment]
//! ```
//!
//! Instead of the name of a theme, the path of a file with one works too. With `all`, it draws every theme there is.

use std::{fs, path::Path, time::Instant};

use anyhow::{Context, Result};
use hub_gpu::Picture;
use hub_scenes::{Shot, Spot, Stage};
use hub_themes::{Scene, Theme, builtin};
use image::{Rgb, RgbImage};
use jiff::Timestamp;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [folder, names, rest @ ..] = args.as_slice() else { anyhow::bail!("say in which folder, and which themes") };
    let or = |index: usize, usual: f32| rest.get(index).map_or(Ok(usual), |word| word.parse());
    let size = rest.first().map_or("1100x780", String::as_str).split_once('x').context("a size is like 1100x780")?;
    let moment: Timestamp = rest.get(4).map_or(Ok(Timestamp::now()), |moment| moment.parse())?;
    let shot = Shot {
        size: (size.0.parse()?, size.1.parse()?),
        moment,
        home: Spot { latitude: 59.9, longitude: 10.7 },
        life: or(1, 40.)?,
        lean: [0., 0.],
        arrived: or(2, 1.)?,
        down: or(3, 0.)?,
    };
    let themes: Vec<Theme> = match names.as_str() {
        "all" => builtin(),
        names => names.split(',').map(theme).collect::<Result<_>>()?,
    };
    fs::create_dir_all(folder)?;
    for theme in themes.into_iter().filter(|theme| theme.scene != Scene::None) {
        let started = Instant::now();
        let mut stage = match Stage::new(&theme.scene, moment, None) {
            Ok(stage) => stage,
            Err(error) => {
                println!("{}: {error:#}", theme.id);
                continue;
            }
        };
        let ready = started.elapsed();
        let Picture { size: (width, height), bytes, stride } = stage.draw(&shot)?;
        println!("{}: ready after {ready:.0?}, and drawn after {:.0?}", theme.id, started.elapsed() - ready);
        let pixel = |x, y| {
            let at = (y * stride + x * 4) as usize;
            Rgb([bytes[at + 2], bytes[at + 1], bytes[at]])
        };
        RgbImage::from_fn(width, height, pixel).save(Path::new(folder).join(format!("{}.png", theme.id)))?;
    }
    Ok(())
}

fn theme(name: &str) -> Result<Theme> {
    if name.ends_with(".json") {
        return Ok(serde_json::from_slice(&fs::read(name)?)?);
    }
    builtin().into_iter().find(|theme| theme.id == name).with_context(|| format!("there is no theme {name}"))
}
