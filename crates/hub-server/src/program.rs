use std::{panic::resume_unwind, thread};

/// As much as Linux gives the first thread of a program. Windows gives it 1 MB, and a hub that starts needs almost all of
/// it. The other threads would get 2 MB, which a hub that isn't optimized uses up while its assistant works. Only what is
/// used takes memory.
const STACK: usize = 8 << 20;

/// What a hub writes into its log, unless `HOMEHUB_LOG` says something else. The reader of web pages warns of every text
/// that is misplaced in a table, which is in most emails, although it puts it where a browser would. And what speaks with
/// MCP servers calls it fatal when somebody has to sign in, which the connector says itself.
pub const LOG: &str = "info,sqlx=warn,html5ever=error,rmcp=warn,rmcp::transport::worker=off";

/// Runs a whole program, as `#[tokio::main]` does, with enough room on the stack for a hub on every system.
pub fn program<W: Future<Output: Send>>(work: impl FnOnce() -> W + Send) -> W::Output {
    let run = || {
        let runtime = tokio::runtime::Builder::new_multi_thread().thread_stack_size(STACK).enable_all().build();
        runtime.expect("a program can have threads").block_on(work())
    };
    thread::scope(|scope| {
        let main = thread::Builder::new().name("main".into()).stack_size(STACK).spawn_scoped(scope, run);
        main.expect("a program can have threads").join().unwrap_or_else(|panic| resume_unwind(panic))
    })
}
