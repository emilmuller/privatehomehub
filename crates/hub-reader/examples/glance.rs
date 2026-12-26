//! Shows what the hub's assistant gets to see of files before it opens them, and how much of each was read:
//! `cargo run -p hub-reader --example glance -- <files>`

use std::{
    env, fs,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    time::Instant,
};

struct Counted(fs::File, u64);

impl Read for Counted {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        self.0.read(into).inspect(|count| self.1 += *count as u64)
    }
}

impl Seek for Counted {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.0.seek(to)
    }
}

fn main() -> io::Result<()> {
    for path in env::args().skip(1) {
        let mut file = Counted(fs::File::open(&path)?, 0);
        let len = file.0.metadata()?.len();
        let start = Instant::now();
        let name = Path::new(&path).file_name().unwrap_or_default().to_string_lossy();
        let glance = hub_reader::glance(&name, "", &mut file)?;
        println!("===== {name}: read {} of {len} bytes in {:?}\n{}", file.1, start.elapsed(), glance.show(4_000));
    }
    Ok(())
}
