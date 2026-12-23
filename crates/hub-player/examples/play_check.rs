//! Plays a video from the disk and says in numbers how well that goes.
//!
//! `cargo run --release -p hub-player --example play_check -- film.mp4`

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

use hub_player::{Player, Source};

struct OnDisk(Mutex<File>, u64);

impl Source for OnDisk {
    fn size(&self) -> u64 {
        self.1
    }

    fn read(&self, range: Range<u64>) -> io::Result<Vec<u8>> {
        let mut file = self.0.lock().map_err(|_| io::ErrorKind::Other)?;
        file.seek(SeekFrom::Start(range.start))?;
        let mut data = vec![0; (range.end - range.start) as usize];
        file.read_exact(&mut data)?;
        Ok(data)
    }
}

fn main() -> io::Result<()> {
    for name in std::env::args().skip(1) {
        let file = File::open(&name)?;
        let size = file.metadata()?.len();
        println!("{name}");
        let began = Instant::now();
        let player = Player::open(OnDisk(Mutex::new(file), size), 2560);
        let mut images = player.images();
        while images.borrow().is_none() {
            if player.status().refused || began.elapsed() > Duration::from_secs(10) {
                println!("  it cannot be played here");
                break;
            }
            thread::sleep(Duration::from_millis(1));
        }
        if images.borrow().is_none() {
            continue;
        }
        println!("  the first picture after {:?}, by the graphics card: {}", began.elapsed(), player.status().graphics);
        player.play();
        for (jump, seconds) in [(None, 4.), (Some(0.7), 1.5), (Some(0.2), 1.5)] {
            let began = Instant::now();
            let from = jump.map(|share| player.status().seconds * share);
            if let Some(from) = from {
                player.go_to(from);
            }
            let is_there = |at: f64| from.is_none_or(|from| (at - from).abs() < 0.2);
            while !is_there(images.borrow().as_ref().map_or(-1., |image| image.at)) || player.status().waiting {
                thread::sleep(Duration::from_millis(1));
            }
            println!("  begins after {:?}", began.elapsed());
            let (began, mut count, mut waited, mut late) = (Instant::now(), 0, 0, 0_f64);
            let (mut last, mut longest) = (Instant::now(), Duration::ZERO);
            while began.elapsed().as_secs_f64() < seconds {
                thread::sleep(Duration::from_millis(1));
                let status = player.status();
                waited += u32::from(status.waiting);
                if images.has_changed().unwrap_or(false) {
                    let at = images.borrow_and_update().as_ref().map_or(0., |image| image.at);
                    count += 1;
                    longest = longest.max(last.elapsed());
                    late = late.max(status.at - at);
                    last = Instant::now();
                }
            }
            let pace = f64::from(count) / seconds;
            let late = late * 1000.;
            println!(
                "  {pace:.1} pictures a second, longest gap {longest:?}, {late:.0} ms late at most, waited {waited} times"
            );
        }
    }
    Ok(())
}
