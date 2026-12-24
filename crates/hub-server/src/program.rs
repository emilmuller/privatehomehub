use std::{panic::resume_unwind, thread};

/// As much as Linux gives. Windows gives the first thread of a program 1 MB, and a hub that starts needs almost all of it.
const STACK: usize = 8 << 20;

/// Runs a whole program, as `#[tokio::main]` does, with enough room on the stack for a hub on every system.
pub fn program<W: Future<Output: Send>>(work: impl FnOnce() -> W + Send) -> W::Output {
    let run = || {
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build();
        runtime.expect("a program can have threads").block_on(work())
    };
    thread::scope(|scope| {
        let main = thread::Builder::new().name("main".into()).stack_size(STACK).spawn_scoped(scope, run);
        main.expect("a program can have threads").join().unwrap_or_else(|panic| resume_unwind(panic))
    })
}
