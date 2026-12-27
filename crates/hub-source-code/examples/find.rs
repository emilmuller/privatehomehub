//! Shows what the assistant finds in the source code, how long that takes and how small it gets, from this folder:
//! `cargo run --release -p hub-source-code --example find -- "take turns" repeat`

use std::{env, path::Path, time::Instant};

use hub_source_code::{Source, pack};

fn main() -> anyhow::Result<()> {
    let began = Instant::now();
    let level = env::var("LEVEL").map_or(19, |level| level.parse().expect("a number"));
    let packed = pack(Path::new("."), level)?;
    println!("{} KB, packed in {:.1?}", packed.len() / 1000, began.elapsed());
    let began = Instant::now();
    let code = Source::Packed(packed.leak()).open()?;
    let size: usize = code.files().iter().map(|file| file.text.len()).sum();
    println!("{} files with {} KB, unpacked in {:.1?}", code.files().len(), size / 1000, began.elapsed());
    for words in env::args().skip(1) {
        let began = Instant::now();
        let finds = code.find(&words, "");
        println!("\n# {words}: {} files in {:.1?}", finds.found.len() + finds.others.len(), began.elapsed());
        for found in finds.found {
            println!("{}: {}", found.file.path, found.file.about());
            for (nr, line) in found.places.iter().flat_map(|place| &place.lines) {
                println!("  {nr}: {line}");
            }
        }
    }
    Ok(())
}
