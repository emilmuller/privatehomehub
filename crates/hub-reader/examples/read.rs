//! Prints the words of files: `read <folder with models, or -> <files…>`.

use std::{path::Path, time::Instant};

use hub_vision::Words;

#[tokio::main]
async fn main() {
    let mut arguments = std::env::args().skip(1);
    let models = arguments.next().unwrap_or("-".into());
    let words = if models == "-" { None } else { Some(Words::open(Path::new(&models)).await.unwrap()) };
    for file in arguments {
        let start = Instant::now();
        let bytes = std::fs::read(&file).unwrap();
        let (_, mime) = hub_media::kind("", &file);
        match hub_reader::read(&file, &mime, &bytes, words.as_ref()) {
            Ok(reading) => {
                println!(
                    "== {file}: {} pages in {:.1?}, cut: {}",
                    reading.pages.len(),
                    start.elapsed(),
                    reading.is_cut
                );
                for (number, page) in reading.pages.iter().enumerate() {
                    println!("-- {} {:?} seen: {}\n{}", number + 1, page.name, page.seen, page.text);
                }
            }
            Err(error) => println!("== {file}: {error}"),
        }
    }
}
