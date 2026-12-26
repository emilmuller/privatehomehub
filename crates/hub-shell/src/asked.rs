//! Asking a program for something.

use std::{
    process::Command,
    time::{Duration, Instant},
};

/// What a program prints, if it ends well and soon enough.
pub fn output_within(command: &mut Command, longest: Duration) -> Option<Vec<u8>> {
    let mut child = command.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let read = std::thread::spawn(move || {
        let mut said = Vec::new();
        std::io::Read::read_to_end(&mut stdout, &mut said).map(|_| said)
    });
    let begun = Instant::now();
    let ended = loop {
        match child.try_wait().ok()? {
            Some(ended) => break ended,
            None if begun.elapsed() > longest => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    ended.success().then_some(())?;
    read.join().ok()?.ok()
}
