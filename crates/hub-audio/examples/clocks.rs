//! How well the speakers know what time it is. The echo filter depends on it, see `hub_sound::Timeline`.
//!
//!     cargo run -p hub-audio --example clocks
//!
//! Plays ten seconds of silence, records what the speakers play, and says how old each piece is when it comes, how wrong
//! what the system says about the time is, and how much faster than the computer the clock of the speakers goes. Opens no
//! microphone. On Windows pieces come 10 ms before they are heard, so their age is less than nothing.

use std::{sync::mpsc, thread, time::Duration};

use cpal::{
    BufferSize, InputCallbackInfo, SampleFormat, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use hub_audio::Speakers;

/// What came: how many samples before it, how many in it, when it began and when it came, in milliseconds.
type Piece = (f64, usize, f64, f64);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // As long as a program plays something, even if it is silent, the system hands it over.
    let _speakers = Speakers::open(None)?;
    let device = cpal::default_host().default_output_device().ok_or("there are no speakers")?;
    let usual = device.default_output_config()?;
    let format = usual.sample_format();
    let config = StreamConfig { buffer_size: BufferSize::Default, ..usual.config() };
    let (rate, channels) = (f64::from(config.sample_rate), usize::from(config.channels));
    println!("{rate} samples a second, {channels} channels, {format}");
    if format != SampleFormat::F32 {
        return Err("only speakers that take numbers with 32 bits".into());
    }

    let (to, came) = mpsc::channel::<Piece>();
    let mut before = 0.;
    let hear = move |sound: &[f32], info: &InputCallbackInfo| {
        let [began, came] = [info.timestamp().capture, info.timestamp().callback].map(|at| at.as_nanos() as f64 / 1e6);
        let count = sound.len() / channels;
        _ = to.send((before, count, began, came));
        before += count as f64;
    };
    let stream = device.build_input_stream(config, hear, |error| println!("{error}"), None)?;
    stream.play()?;
    thread::sleep(Duration::from_secs(10));
    drop(stream);

    // The first ones come while the system still begins.
    let all: Vec<Piece> = came.iter().skip(20).collect();
    if all.len() < 100 {
        return Err(format!("only {} pieces came", all.len()).into());
    }
    let mut ages: Vec<f64> = all.iter().map(|(.., began, came)| came - began).collect();
    ages.sort_by(f64::total_cmp);
    let at = |share: f64| ages[((ages.len() - 1) as f64 * share) as usize];
    println!("{} pieces of {} to {} samples", all.len(), least(&all), most(&all));
    println!("age when they come: {:.2} ms at least, usually {:.2}, at most {:.2}", at(0.), at(0.5), at(1.));

    // The line through all points: when a sample was played, by its number.
    let count = all.len() as f64;
    let (x, y) = all.iter().fold((0., 0.), |(x, y), it| (x + it.0 / count, y + it.2 / count));
    let (above, below) = all
        .iter()
        .fold((0., 0.), |(above, below), it| (above + (it.0 - x) * (it.2 - y), below + (it.0 - x) * (it.0 - x)));
    let each = above / below;
    let mut wrong: Vec<f64> = all.iter().map(|it| (it.2 - y - each * (it.0 - x)).abs()).collect();
    wrong.sort_by(f64::total_cmp);
    println!("the clock is {:.1} millionths faster than the computer", (1000. / rate / each - 1.) * 1e6);
    println!("time is wrong by {:.3} ms usually, {:.3} at most", wrong[wrong.len() / 2], wrong[wrong.len() - 1]);
    Ok(())
}

fn least(all: &[Piece]) -> usize {
    all.iter().map(|it| it.1).min().unwrap_or(0)
}

fn most(all: &[Piece]) -> usize {
    all.iter().map(|it| it.1).max().unwrap_or(0)
}
