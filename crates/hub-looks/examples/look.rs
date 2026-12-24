//! Tries looks on a picture: `cargo run -p hub-looks --example look -- picture.jpg result.png blurred light soft`.
//! Prints how long one picture takes. With `strong` or `weak`, it does as if the graphics card was that.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use hub_looks::{Behind, Gpu, Look, Scene, Studio, wgpu};

fn main() -> Result<()> {
    let mut words = std::env::args().skip(1);
    let picture = image::open(words.next().context("which picture?")?)?.to_rgba8();
    let result = words.next().context("where to?")?;
    let mut look = Look::default();
    let mut gpu = Gpu::find()?;
    for word in words {
        match &*word {
            "strong" => gpu.is_strong = true,
            "weak" => gpu.is_strong = false,
            "light" => look.light = true,
            "skin" => look.soft = true,
            "middle" => look.middle = true,
            "soft" => look.behind = Behind::Soft,
            "blurred" => look.behind = Behind::Blurred,
            "lamps" => look.behind = Behind::Scene(Scene::Lamps),
            "aurora" => look.behind = Behind::Scene(Scene::Aurora),
            "sea" => look.behind = Behind::Scene(Scene::Sea),
            "snow" => look.behind = Behind::Scene(Scene::Snow),
            "silk" => look.behind = Behind::Scene(Scene::Silk),
            path => look.behind = Behind::Picture(PathBuf::from(path)),
        }
    }
    println!("{}", gpu.name);
    let started = Instant::now();
    let mut studio = Studio::open(gpu, wgpu::TextureFormat::Rgba8Unorm)?;
    println!("ready after {:?}", started.elapsed());
    let gpu = studio.gpu();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let (from, onto) = (gpu.take(&picture, format), gpu.canvas(picture.dimensions(), format));
    for turn in 0..10 {
        let started = Instant::now();
        studio.dress(&from, &onto, &look, Duration::from_millis(400 * turn))?;
        studio.gpu().device.poll(wgpu::PollType::wait_indefinitely())?;
        println!("{:?}", started.elapsed());
    }
    studio.gpu().bring_back(&onto)?.save(result)?;
    Ok(())
}
