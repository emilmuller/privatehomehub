//! Takes documents apart: `take <folder for what is in them> <files…>`.

use std::{path::Path, time::Instant};

use hub_reader::ReadError;

fn main() {
    let mut arguments = std::env::args().skip(1);
    let folder = arguments.next().unwrap();
    for file in arguments {
        let start = Instant::now();
        let bytes = std::fs::read(&file).unwrap();
        let (_, mime) = hub_media::kind("", &file);
        let stem = Path::new(&file).file_stem().unwrap().to_string_lossy().into_owned();
        let mut contents: Vec<Vec<u8>> = Vec::new();
        let taken = hub_reader::enclosed(&file, &mime, &bytes, |content| {
            let number = contents.iter().position(|one| *one == content).unwrap_or_else(|| {
                contents.push(content);
                contents.len() - 1
            });
            Ok::<_, ReadError>(number)
        });
        match taken {
            Ok(taken) => {
                println!("== {file}: {} in {:.1?}, cut: {}", taken.all.len(), start.elapsed(), taken.is_cut);
                for one in &taken.all {
                    let content = &contents[one.content];
                    println!(
                        "-- {} {} {:?} pages {:?} under {:?}, {} kB: {:?} words {:?}",
                        one.name,
                        one.mime,
                        one.size,
                        one.pages,
                        one.under,
                        content.len() / 1000,
                        one.about,
                        one.words.as_deref().map(|words| words.chars().take(60).collect::<String>()),
                    );
                    let page = one.pages.first().unwrap_or(&0);
                    std::fs::write(Path::new(&folder).join(format!("{stem}-{page:03}-{}", one.name)), content).unwrap();
                }
            }
            Err(error) => println!("== {file}: {error}"),
        }
    }
}
