//! Draws scenes, to look at them.
//!
//! ```sh
//! cargo run -p hub-scenes --example look -- <folder> snowy-church,mars [size] [seconds] [arrived] [down] [moment]
//! ```
//!
//! With `all`, it draws every scene there is.

use std::{fs, path::Path, time::Instant};

use anyhow::{Context, Result};
use hub_gpu::{Picture, Scene as _};
use hub_protocol::background::Scene;
use hub_scenes::{Shot, Spot, Stage};
use image::{Rgb, RgbImage};
use jiff::Timestamp;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [folder, names, rest @ ..] = args.as_slice() else { anyhow::bail!("say in which folder, and which scenes") };
    let or = |index: usize, usual: f32| rest.get(index).map_or(Ok(usual), |word| word.parse());
    let size = rest.first().map_or("1100x780", String::as_str).split_once('x').context("a size is like 1100x780")?;
    let moment: Timestamp = rest.get(4).map_or(Ok(Timestamp::now()), |moment| moment.parse())?;
    let shot = Shot {
        size: (size.0.parse()?, size.1.parse()?),
        moment,
        home: Spot { latitude: 59.9, longitude: 10.7 },
        life: or(1, 40.)?.into(),
        lean: [0., 0.],
        arrived: or(2, 1.)?,
        down: or(3, 0.)?,
    };
    let wanted: Vec<Scene> = match names.as_str() {
        "all" => Scene::ALL.to_vec(),
        names => {
            let scene = |name| Scene::named(name).with_context(|| format!("there is no scene {name}"));
            names.split(',').map(scene).collect::<Result<_>>()?
        }
    };
    fs::create_dir_all(folder)?;
    for scene in wanted {
        let name = scene.id();
        let started = Instant::now();
        let mut stage = Stage::new(scene, moment, None).with_context(|| format!("{name} cannot be drawn"))?;
        let ready = started.elapsed();
        let Picture { size: (width, height), bytes, stride } = stage.picture(&shot)?;
        println!("{name}: ready after {ready:.0?}, and drawn after {:.0?}", started.elapsed() - ready);
        let pixel = |x, y| {
            let at = (y * stride + x * 4) as usize;
            Rgb([bytes[at + 2], bytes[at + 1], bytes[at]])
        };
        RgbImage::from_fn(width, height, pixel).save(Path::new(folder).join(format!("{name}.png")))?;
    }
    Ok(())
}
