//! What nobody waits for, such as reading everything for the search. It can keep a small computer busy for hours, and
//! whatever somebody does meanwhile should be as fast as ever.

/// Runs this on a thread that only gets what the others leave of the processor. On Linux, that is also so for all threads
/// that it starts, such as those of a pool.
pub fn in_background<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    let done = std::thread::scope(|scope| {
        let work = || {
            comes_last();
            work()
        };
        scope.spawn(work).join()
    });
    done.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

/// From now on, this thread only gets what the others leave of the processor.
pub fn comes_last() {
    /// As low as it gets. Nobody may go back up from there.
    #[cfg(unix)]
    const LAST: i32 = 19;

    // If it doesn't work, everything is only a bit slower.
    #[cfg(unix)]
    let _ = rustix::process::setpriority_process(None, LAST);
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};

        #[expect(unsafe_code, reason = "no safe crate does this")]
        // SAFETY: the handle always means the thread that asks.
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST) };
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use rustix::process::getpriority_process;

    use super::*;

    #[test]
    fn everything_else_comes_first() {
        let ours = || getpriority_process(None).unwrap();
        let before = ours();
        let (itself, started) = in_background(|| (ours(), std::thread::spawn(ours_there).join().unwrap()));
        assert_eq!((itself, started), (19, 19));
        assert_eq!(ours(), before);
    }

    fn ours_there() -> i32 {
        getpriority_process(None).unwrap()
    }
}
