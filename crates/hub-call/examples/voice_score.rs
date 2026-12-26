//! Sends recordings through a bad network that is the same every time, to give what arrives a score from outside.
//!
//!     cargo run -p hub-call --example voice_score -- <recordings> <results> <bits> <loss %> <burst> <jitter ms> <past> <pieces>
//!
//! Recordings are WAV files with one channel, 16 bits and 48 kHz. `burst` is how many packets get lost in a row, on
//! average, and `past` how much each packet repeats, in pieces of 10 ms.

use std::{collections::BTreeMap, fs, path::PathBuf};

use hub_call::voice::{Listener, Speaker, Way};
use hub_sound::Frame;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let given: Vec<String> = std::env::args().skip(1).collect();
    let [from, to, bits, loss, burst, jitter, past, pieces] = &given[..] else {
        return Err("eight things are needed, see the top of this file".into());
    };
    let (from, to) = (PathBuf::from(from), PathBuf::from(to));
    let (loss, burst, jitter): (f64, f64, f64) = (loss.parse()?, burst.parse()?, jitter.parse()?);
    let way = Way { bits: bits.parse()?, loss: loss as u8, past: past.parse()?, pieces: pieces.parse()? };
    fs::create_dir_all(&to)?;
    let (mut waits, mut made_up, mut files, mut sent, mut seconds) = (0, 0., 0, 0, 0.);
    let mut names =
        fs::read_dir(&from)?.map(|file| file.map(|file| file.file_name())).collect::<Result<Vec<_>, _>>()?;
    names.sort();
    for (n, name) in names.into_iter().enumerate() {
        let mut recording = hound::WavReader::open(from.join(&name))?;
        let samples: Vec<f32> =
            recording.samples::<i16>().map(|x| x.map(|x| f32::from(x) / 32768.)).collect::<Result<_, _>>()?;
        let sound: &[Frame] = samples.as_chunks().0;
        let mut chance = fastrand::Rng::with_seed(n as u64);
        let (mut speaker, mut listener) = (Speaker::new(way)?, Listener::new());
        // By the time of arrival in hundredths of a millisecond.
        let mut on_the_way = BTreeMap::new();
        let mut losing = false;
        let mut writer = hound::WavWriter::create(to.join(&name), recording.spec())?;
        for (now, piece) in sound.iter().enumerate() {
            let now = now as u64 * 1000;
            if let Some(packet) = speaker.say(piece)? {
                // Two states: what gets lost usually gets lost together.
                let change = if losing { 1. / burst } else { loss / 100. / burst / (1. - loss / 100.) };
                losing ^= chance.f64() < change;
                sent += packet.data.len() + 40;
                if !losing {
                    let late = -chance.f64().max(1e-6).ln() * jitter * 100.;
                    on_the_way.insert((now + 3000 + late as u64, packet.number), packet);
                }
            }
            while let Some(packet) = on_the_way.first_entry().filter(|packet| packet.key().0 <= now) {
                listener.arrived(&packet.remove())?;
            }
            for x in listener.hear() {
                writer.write_sample((x * 32767.) as i16)?;
            }
        }
        writer.finalize()?;
        let hearing = listener.hearing();
        waits += hearing.waits;
        made_up += hearing.made_up;
        seconds += sound.len() as f64 / 100.;
        files += 1;
    }
    println!(
        "waits {} ms, made up {:.1} %, {:.0} kbit/s with addresses",
        waits / files,
        made_up * 100. / files as f32,
        sent as f64 * 8. / seconds / 1000.
    );
    Ok(())
}
