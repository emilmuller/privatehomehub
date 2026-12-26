//! Filters recordings, to compare noise filters with a score from outside.
//!
//!     cargo run -p hub-sound --example noise_score -- <folder with recordings> <folder for results>
//!
//! Recordings are WAV files with one channel, 16 bits and 48 kHz.

use std::{fs, path::PathBuf, time::Instant};

use hub_extras::Extra;
use hub_sound::{FRAME, Noise, SILENCE};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folders: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [from, to] = &folders[..] else { return Err("two folders are needed".into()) };
    fs::create_dir_all(to)?;
    let mut noise = Noise::new(Extra::NOISE_CANCELLATION.files().ok_or("no filter")?.read("noise.onnx")?)?;
    let (mut spent, mut pieces) = (0., 0);
    for file in fs::read_dir(from)? {
        let file = file?;
        let mut recording = hound::WavReader::open(file.path())?;
        let samples: Vec<f32> =
            recording.samples::<i16>().map(|x| x.map(|x| f32::from(x) / 32768.)).collect::<Result<_, _>>()?;
        noise.forget();
        let mut result = Vec::with_capacity(samples.len());
        let began = Instant::now();
        // Silence at the end brings out the piece that is still inside.
        for piece in samples.chunks(FRAME).chain([&SILENCE[..]]) {
            let mut sound = SILENCE;
            sound[..piece.len()].copy_from_slice(piece);
            noise.filter(&mut sound)?;
            result.extend(sound);
            pieces += 1;
        }
        spent += began.elapsed().as_secs_f64();
        let mut writer = hound::WavWriter::create(to.join(file.file_name()), recording.spec())?;
        for x in &result[FRAME..FRAME + samples.len()] {
            writer.write_sample((x.clamp(-1., 1.) * 32767.) as i16)?;
        }
        writer.finalize()?;
    }
    println!("{:.2} ms for each 10 ms of sound", spent * 1000. / f64::from(pieces));
    Ok(())
}
