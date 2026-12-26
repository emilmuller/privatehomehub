//! Whether somebody should not be disturbed.

/// True while something fills the whole screen, such as a game, a film or a presentation, and while the system keeps
/// notifications to itself.
pub fn is_quiet() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::{
            QUNS_ACCEPTS_NOTIFICATIONS, QUNS_APP, QUNS_NOT_PRESENT, SHQueryUserNotificationState,
        };
        // SAFETY: only asks.
        #[allow(unsafe_code)]
        let state = unsafe { SHQueryUserNotificationState() };
        // Nobody at the computer, or a locked one, is no reason to be quiet: whoever is near hears it.
        state.is_ok_and(|state| ![QUNS_ACCEPTS_NOTIFICATIONS, QUNS_APP, QUNS_NOT_PRESENT].contains(&state))
    }
    #[cfg(not(windows))]
    false
}
