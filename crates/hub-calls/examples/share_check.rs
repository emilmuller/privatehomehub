//! Shares the windows that have a word in their title, and saves what people see when they choose one and what others would
//! see: `cargo run -p hub-calls --example share_check -- word folder-for-results`. Says how loud the program of the window
//! is for others, and how soon it notices that the window was closed. Nothing leaves this computer, and it neither looks at
//! other windows nor names them.

#[cfg(not(windows))]
fn main() {
    println!("Only Windows can do this so far.");
}

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::{
        path::PathBuf,
        time::{Duration, Instant},
    };

    use hub_audio::{Playback, Plays};
    use hub_video::{Gpu, Image, Screen, VideoError, glimpse, offers};

    let mut words = std::env::args().skip(1);
    let (word, folder) = (words.next().ok_or("which word?")?, PathBuf::from(words.next().ok_or("where to?")?));
    let save = |mut picture: Image, name: String| {
        picture.data.as_chunks_mut::<4>().0.iter_mut().for_each(|pixel| pixel.swap(0, 2));
        let picture = image::RgbaImage::from_raw(picture.width, picture.height, picture.data);
        picture.ok_or("a broken picture")?.save(folder.join(name)).map_err(|error| error.to_string())
    };
    let gpu = Gpu::open()?;
    let began = Instant::now();
    let all = offers(None);
    let windows = all.iter().filter(|offer| offer.is_window).count();
    println!("{} screens and {windows} windows, in {:?}", all.len() - windows, began.elapsed());
    for (n, offer) in all.iter().filter(|offer| offer.is_window && offer.name.contains(&word)).enumerate() {
        println!("{}: sound of process {:?}", offer.name, offer.program);
        let began = Instant::now();
        match glimpse(&offer.id, 416, 252) {
            Some(picture) => {
                println!("  preview: {}x{} in {:?}", picture.width, picture.height, began.elapsed());
                save(picture, format!("{n}-preview.png"))?;
            }
            None => println!("  no preview"),
        }
        let began = Instant::now();
        let mut screen = Screen::open(&gpu, &offer.id)?;
        let first = loop {
            if let Some((_, picture)) = screen.wait(Duration::from_millis(100))? {
                break Some(picture);
            }
            if began.elapsed() > Duration::from_secs(5) {
                break None;
            }
        };
        let Some(first) = first else {
            println!("  nothing to see for others");
            continue;
        };
        println!("  others see {}x{} after {:?}", first.width, first.height, began.elapsed());
        save(gpu.show(&first, first.width, first.height)?, format!("{n}-shared.png"))?;
        drop(first);
        if let Some(program) = offer.program {
            let mut playback = Playback::open(Plays::Program(program))?;
            let (began, mut loudest) = (Instant::now(), 0_f32);
            while began.elapsed() < Duration::from_secs(2) {
                let sound = playback.next()?.into_iter().flatten().flatten();
                loudest = sound.fold(loudest, |loudest, it| loudest.max(it.abs()));
            }
            println!("  loudest sound for others: {loudest:.5} of 1");
        }
        println!("  close it now");
        let began = Instant::now();
        let gone = loop {
            match screen.wait(Duration::from_millis(100)) {
                Err(VideoError::Gone) => break true,
                Err(error) => return Err(error.into()),
                Ok(_) if began.elapsed() > Duration::from_secs(20) => break false,
                Ok(_) => {}
            }
        };
        println!("  closed: {gone}, after {:?}", began.elapsed());
    }
    Ok(())
}
