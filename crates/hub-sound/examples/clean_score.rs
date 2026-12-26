//! Cleans recordings of a microphone that also heard the speakers, to give the result a score from outside.
//!
//!     cargo run -p hub-sound --example clean_score -- <microphone> <speakers> <folder for results> [drift] [late] [wrong]
//!
//! The first two are folders with files of the same names: WAV with one channel, 16 bits and 48 kHz. The last three make
//! it as hard as on a real computer: by how many millionths the clock of the speakers is faster, how many milliseconds
//! late the system hands sound over at most, and how many milliseconds what it says about the time is wrong.
//!
//! The settings of the echo filter come from the recordings of the AEC Challenge of 2023 by Microsoft and its score,
//! AECMOS.

use std::{env, ffi::OsStr, fs, path::PathBuf, thread};

use hub_extras::Extra;
use hub_sound::{Cleaner, FRAME, Frame, Noise, RATE, SILENCE, Timeline};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

struct Try {
    folders: [PathBuf; 3],
    drift: f64,
    late: f64,
    wrong: f64,
}

fn read(path: PathBuf) -> Result<Vec<f32>> {
    let samples = hound::WavReader::open(path)?.into_samples::<i16>();
    Ok(samples.map(|x| x.map(|x| f32::from(x) / 32768.)).collect::<std::result::Result<_, _>>()?)
}

/// Chance that is the same every time, from 0 to 1.
struct Chance(u32);

impl Chance {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        f64::from(self.0 >> 8) / f64::from(1 << 24)
    }
}

/// What a device hands over: 10 ms of sound, when they began, and when they came.
struct Piece {
    sound: Frame,
    began: f64,
    came: f64,
}

impl Try {
    /// `faster` is how many seconds of the recording the device takes for one.
    fn device(&self, sound: &[f32], faster: f64, chance: &mut Chance) -> Vec<Piece> {
        let shift = chance.next() * 0.01;
        let mut last = 0f64;
        let pieces = (sound.len() as f64 * faster) as usize / FRAME;
        let piece = |n: usize| {
            let began = shift + 0.01 * n as f64 / faster;
            last = last.max(began + 0.011 + chance.next() * self.late / 1000.);
            let place = |k: usize| (n * FRAME + k) as f64 / faster;
            // Half of a wave of the highest tone is two samples long, so this is only good enough for a voice.
            let at = |x: f64| {
                let near = |n: usize| sound.get(n).copied().unwrap_or(0.);
                let (n, part) = (x as usize, x.fract() as f32);
                let [a, b, c, d] = [near(n.saturating_sub(1)), near(n), near(n + 1), near(n + 2)];
                b + 0.5 * part * (c - a + part * (2. * a - 5. * b + 4. * c - d + part * (3. * (b - c) + d - a)))
            };
            let wrong = (chance.next() + chance.next() - 1.) * self.wrong / 1000.;
            Piece { sound: std::array::from_fn(|k| at(place(k))), began: began + wrong, came: last }
        };
        (0..pieces).map(piece).collect()
    }

    fn clean(&self, name: &OsStr) -> Result<()> {
        let [microphone, speakers, to] = &self.folders;
        let mut chance = Chance(name.as_encoded_bytes().iter().map(|x| u32::from(*x)).sum());
        let heard = self.device(&read(microphone.join(name))?, 1., &mut chance);
        let mut played =
            self.device(&read(speakers.join(name))?, 1. + self.drift / 1e6, &mut chance).into_iter().peekable();

        let (mut cleaner, mut timeline) = (Cleaner::new(), Timeline::default());
        let filter = Extra::NOISE_CANCELLATION.files().ok_or("no filter")?;
        cleaner.filter_with(Noise::new(filter.read("noise.onnx")?)?);
        let (mut voices, mut plain) = (Vec::new(), Vec::new());
        for heard in heard {
            while let Some(played) = played.next_if(|played| played.came <= heard.came) {
                timeline.played(&played.sound, played.began, played.came);
            }
            cleaner.played(&timeline.during(heard.began, heard.came))?;
            let clean = cleaner.clean(&heard.sound)?;
            voices.push(clean.voice);
            plain.push(clean.plain);
        }
        voices.push(cleaner.clean(&SILENCE)?.voice);
        // One piece later than it was heard.
        voices.remove(0);

        let format = hound::WavSpec {
            channels: 1,
            sample_rate: RATE as u32,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        for (kind, result) in [("voice", voices), ("plain", plain)] {
            fs::create_dir_all(to.join(kind))?;
            let mut writer = hound::WavWriter::create(to.join(kind).join(name), format)?;
            for x in result.concat() {
                writer.write_sample((x.clamp(-1., 1.) * 32767.) as i16)?;
            }
            writer.finalize()?;
        }
        Ok(())
    }
}

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let mut folder = || args.next().map(PathBuf::from).ok_or("three folders are needed");
    let folders = [folder()?, folder()?, folder()?];
    let numbers: Vec<f64> = args.map(|x| x.to_string_lossy().parse()).collect::<std::result::Result<_, _>>()?;
    let number = |n: usize| numbers.get(n).copied().unwrap_or(0.);
    let it = Try { drift: number(0), late: number(1), wrong: number(2), folders };
    let names: Vec<_> = fs::read_dir(&it.folders[0])?.map(|file| Ok(file?.file_name())).collect::<Result<_>>()?;
    let at_once = thread::available_parallelism()?.get();
    thread::scope(|all| {
        let (it, names) = (&it, &names);
        let part =
            |n: usize| all.spawn(move || names.iter().skip(n).step_by(at_once).try_for_each(|name| it.clean(name)));
        let parts: Vec<_> = (0..at_once).map(part).collect();
        parts.into_iter().try_for_each(|part| part.join().expect("no part panics"))
    })
}
