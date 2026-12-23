//! Waking up in time.

/// While this exists, the system wakes the threads of this app within a millisecond instead of sixteen.
pub struct Punctual(());

impl Punctual {
    #[expect(clippy::new_without_default, reason = "it does something")]
    pub fn new() -> Self {
        #[cfg(windows)]
        #[expect(unsafe_code)]
        // SAFETY: only takes a number. It is taken back below.
        unsafe {
            windows::Win32::Media::timeBeginPeriod(1);
        }
        Self(())
    }
}

impl Drop for Punctual {
    fn drop(&mut self) {
        #[cfg(windows)]
        #[expect(unsafe_code)]
        // SAFETY: the same number as above.
        unsafe {
            windows::Win32::Media::timeEndPeriod(1);
        }
    }
}
