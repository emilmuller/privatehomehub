//! Cleans recordings of a microphone that also heard the speakers, to give the result a score from outside.
//!
//!     cargo run -p hub-sound --example clean_score -- <microphone> <speakers> <folder for results>
//!
//! The first two are folders with files of the same names: WAV with one channel, 16 bits and 48 kHz.

use std::{fs, path::PathBuf};

use hub_sound::{Cleaner, Frame, SILENCE};

fn read(path: PathBuf) -> Result<Vec<Frame>, Box<dyn std::error::Error>> {
    let samples = hound::WavReader::open(path)?.into_samples::<i16>();
    let samples: Vec<f32> = samples.map(|x| x.map(|x| f32::from(x) / 32768.)).collect::<Result<_, _>>()?;
    Ok(samples.as_chunks().0.to_vec())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folders: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [microphone, speakers, to] = &folders[..] else { return Err("three folders are needed".into()) };
    let format = hound::WavSpec {
        channels: 1,
        sample_rate: 48_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    for file in fs::read_dir(microphone)? {
        let name = file?.file_name();
        let mut cleaner = Cleaner::new()?;
        let (mut voices, mut plain) = (Vec::new(), Vec::new());
        for (heard, played) in read(microphone.join(&name))?.iter().zip(read(speakers.join(&name))?) {
            cleaner.played(&played)?;
            let clean = cleaner.clean(heard)?;
            voices.push(clean.voice);
            plain.push(clean.plain);
        }
        voices.push(cleaner.clean(&SILENCE)?.voice);
        // One piece later than it was heard.
        voices.remove(0);
        for (kind, result) in [("voice", voices), ("plain", plain)] {
            fs::create_dir_all(to.join(kind))?;
            let mut writer = hound::WavWriter::create(to.join(kind).join(&name), format)?;
            for x in result.concat() {
                writer.write_sample((x.clamp(-1., 1.) * 32767.) as i16)?;
            }
            writer.finalize()?;
        }
    }
    Ok(())
}
