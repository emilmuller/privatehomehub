//! Writes down what is said in files: `listen <folder for the models> <country> <file>...`

use std::{fs::File, io::BufReader, time::Instant};

use hub_hearing::{Hearing, Kind, Sound, Whole};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [folder, country, files @ ..] = &args[..] else { return Err("listen <folder> <country> <file>...".into()) };
    let hearing = Hearing::new(folder, Kind::spoken_in(Some(country)));
    for name in files {
        let file = File::open(name)?;
        let len = file.metadata()?.len();
        let Some(sound) = Sound::open(Whole(BufReader::new(file), len), name) else {
            println!("{name}: no sound");
            continue;
        };
        let (long, start) = (sound.seconds(), Instant::now());
        let heard = hearing.listen(sound, f32::MAX).await?;
        println!("{name}: {long:?} s, listened for {:.1} s", start.elapsed().as_secs_f32());
        for (at, text) in heard.paragraphs() {
            println!("  {at:.1}  {text}");
        }
    }
    Ok(())
}
