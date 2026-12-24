//! Compresses and opens made-up pictures on this computer and says how fast and how good that is.
//!
//! It never opens a camera and never looks at the screen.

#[cfg(not(windows))]
fn main() {
    println!("Only Windows can do this so far.");
}

#[cfg(windows)]
fn main() -> hub_video::Result<()> {
    use hub_video::{Compressor, Gpu, Opener, Shape};

    let gpu = Gpu::open()?;
    let (compresses, opens) = (Compressor::can(&gpu), Opener::can(&gpu));
    println!("Compresses {compresses:?}, opens {opens:?}, cameras: {}", hub_video::cameras().len());
    windows::check_colors(&gpu)?;
    let full = Shape { width: 1920, height: 1080, pace: 60 };
    let small = Shape { width: 1280, height: 720, pace: 30 };
    let huge = Shape { width: 3840, height: 2160, pace: 30 };
    for coding in compresses {
        for (shape, bits) in [(small, 1_000_000), (full, 4_000_000), (full, 12_000_000), (huge, 20_000_000)] {
            let name = format!("{coding:?} {}p{} {} Mbit/s", shape.height, shape.pace, bits / 1_000_000);
            match windows::check(&gpu, coding, shape, bits, opens.contains(&coding)) {
                Ok(said) => println!("{name}: {said}"),
                Err(error) => println!("{name}: failed, {error}"),
            }
        }
        match windows::check_paces(&gpu, coding) {
            Ok(said) => println!("{coding:?} at 20, 30, 60 and 30 pictures a second: {said}"),
            Err(error) => println!("{coding:?} in other paces: failed, {error}"),
        }
    }
    Ok(())
}

#[cfg(windows)]
mod windows {
    use std::time::{Duration, Instant};

    use hub_video::{Coding, Compressor, Gpu, Image, Opener, Result, Shape, pretend};

    fn middle_and_worst(mut times: Vec<Duration>) -> String {
        times.sort();
        let ms = |n: usize| times.get(n).map_or(0.0, |time| time.as_secs_f64() * 1000.0);
        format!("{:.1} ms (worst {:.1})", ms(times.len() / 2), ms(times.len().saturating_sub(1)))
    }

    /// How much brighter blue, green and red have become.
    fn bias(one: &Image, other: &Image) -> [f64; 3] {
        [0, 1, 2].map(|color| {
            let pairs = one.data.iter().zip(&other.data).skip(color).step_by(4);
            let sum: i64 = pairs.map(|(a, b)| i64::from(*b) - i64::from(*a)).sum();
            sum as f64 / f64::from(one.width * one.height)
        })
    }

    /// Only there and back, without compressing.
    pub fn check_colors(gpu: &Gpu) -> Result<()> {
        for (name, color) in [("gray", [128, 128, 128]), ("red", [40, 40, 220]), ("blue", [220, 60, 40])] {
            let data = [color[0], color[1], color[2], 255].repeat(640 * 360);
            let picture = Image { width: 640, height: 360, data };
            let shown = gpu.show(&gpu.there(&gpu.take(&picture)?)?, 640, 360)?;
            println!("{name}: colors off by {:.1?}", bias(&picture, &shown));
        }
        let picture = pretend::picture(1280, 720, 7);
        let shown = gpu.show(&gpu.there(&gpu.take(&picture)?)?, 1280, 720)?;
        println!(
            "without compressing: {:.1} dB, off by {:.1?}",
            pretend::likeness(&picture, &shown),
            bias(&picture, &shown)
        );
        Ok(())
    }

    /// A line with room for 2 Mbit/s all the time, and pictures that become more fluid and less fluid again. The size of
    /// each pace should be the same, and only the very first picture a whole one.
    pub fn check_paces(gpu: &Gpu, coding: Coding) -> Result<String> {
        let shape = Shape { width: 1280, height: 720, pace: 60 };
        let bits = 2_000_000;
        let mut compressor = Compressor::new(gpu, coding, shape, bits)?;
        let (mut said, mut whole) = (String::new(), 0);
        for (part, pace) in [20, 30, 60, 30].into_iter().enumerate() {
            let mut sizes = [0; 2];
            for n in (0..120).step_by(60 / pace as usize) {
                let texture = gpu.take(&pretend::picture(shape.width, shape.height, n))?;
                compressor.tune(pace, bits);
                let at = Duration::from_secs(1) * (part as u32 * 120 + n) / 60;
                let Some(compressed) = compressor.compress(&texture, at, part == 0 && n == 0)? else { continue };
                whole += u32::from(compressed.back == 0);
                sizes[n as usize / 60] += compressed.data.len() * 8;
            }
            said += &format!("{:.2} then {:.2} Mbit/s, ", sizes[0] as f64 / 1e6, sizes[1] as f64 / 1e6);
        }
        Ok(format!("{said}{whole} whole"))
    }

    pub fn check(gpu: &Gpu, coding: Coding, shape: Shape, bits: u32, opens: bool) -> Result<String> {
        let mut compressor = Compressor::new(gpu, coding, shape, bits)?;
        let mut opener = opens.then(|| Opener::new(gpu, coding)).transpose()?;
        let (mut compressing, mut opening, mut showing) = (Vec::new(), Vec::new(), Vec::new());
        let (mut late_at, mut biases) = (String::new(), [0.0; 3]);
        let (mut sizes, mut backs, mut likeness, mut late) = (Vec::new(), String::new(), Vec::new(), 0);
        let count = shape.pace * 2;
        for n in 0..count {
            let picture = pretend::picture(shape.width, shape.height, n * 60 / shape.pace);
            let texture = gpu.take(&picture)?;
            let at = Duration::from_secs(1) * n / shape.pace;
            // Half way, somebody lost a picture and needs a whole one. Later the line gets worse.
            let whole = n == 0 || n == count / 2;
            if n == count * 3 / 4 {
                compressor.tune(shape.pace, bits / 2);
            }
            let start = Instant::now();
            let compressed = compressor.compress(&texture, at, whole)?;
            compressing.push(start.elapsed());
            let Some(compressed) = compressed else {
                late += 1;
                late_at += &format!(" c{n}");
                continue;
            };
            sizes.push(compressed.data.len());
            if n < 8 || (n + 1 >= count / 2 && n < count / 2 + 4) {
                backs += &compressed.back.to_string();
            }
            let Some(opener) = &mut opener else { continue };
            let start = Instant::now();
            let Some(opened) = opener.open(&compressed)? else {
                late += 1;
                late_at += &format!(" o{n}");
                continue;
            };
            opening.push(start.elapsed());
            let start = Instant::now();
            let shown = gpu.show(&opened, shape.width, shape.height)?;
            showing.push(start.elapsed());
            if n % 10 == 9 {
                likeness.push(pretend::likeness(&picture, &shown));
                biases = bias(&picture, &shown);
            }
        }
        let rate = |sizes: &[usize]| {
            sizes.iter().sum::<usize>() as f64 * 8.0 * f64::from(shape.pace) / sizes.len().max(1) as f64 / 1e6
        };
        let (before, after) = sizes.split_at(sizes.len() * 3 / 4);
        Ok(format!(
            "{}; compress {}, open {}, show {}; {:.2} then {:.2} Mbit/s, biggest {} kB; {:.1} dB; builds on {backs}; {late} late{late_at}; colors off by {biases:.1?}",
            compressor.name(),
            middle_and_worst(compressing),
            middle_and_worst(opening),
            middle_and_worst(showing),
            rate(before),
            rate(after),
            sizes.iter().max().unwrap_or(&0) / 1000,
            likeness.iter().sum::<f64>() / likeness.len().max(1) as f64,
        ))
    }
}
