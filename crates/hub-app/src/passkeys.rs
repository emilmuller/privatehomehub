//! Asks the system for passkeys: Windows Hello, a phone or a security key.

use std::sync::{Arc, LazyLock};

use gpui_kit::{App, Task, Window};
use hub_client::{
    Error, Session,
    passkey::{self, Authenticator},
};

use crate::online;

#[cfg(all(feature = "pretend-passkeys", not(debug_assertions)))]
compile_error!("Passkeys without a person are only for trying things out.");

/// Whether this system has them for an app like this one.
pub fn are_possible() -> bool {
    static POSSIBLE: LazyLock<bool> = LazyLock::new(|| of_window(0).is_some());
    *POSSIBLE
}

/// What asks the person, in front of this window.
pub fn keeper(window: &Window) -> Option<Arc<dyn Authenticator>> {
    #[cfg(windows)]
    let handle = {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => handle.hwnd.get(),
            _ => return None,
        }
    };
    #[cfg(not(windows))]
    let handle = {
        let _ = window;
        0
    };
    of_window(handle)
}

#[cfg(not(feature = "pretend-passkeys"))]
fn of_window(handle: isize) -> Option<Arc<dyn Authenticator>> {
    passkey::of_the_system(handle)
}

/// Some that agree to everything, to try the pages where there is no Windows Hello.
#[cfg(feature = "pretend-passkeys")]
fn of_window(_: isize) -> Option<Arc<dyn Authenticator>> {
    use passkey::pretend::Pretend;
    static PRETEND: LazyLock<Pretend> = LazyLock::new(|| Pretend { has_all: true, ..Pretend::default() });
    Some(Arc::new(PRETEND.clone()))
}

/// Makes sure that whoever is signed in has one to use on this computer.
pub fn have_one(session: &Session, window: &Window, cx: &App) -> Task<Result<(), Error>> {
    let (session, keeper) = (session.clone(), keeper(window));
    online(cx, async move {
        if session.passkey_here().is_some() {
            return Ok(());
        }
        let keeper = keeper.ok_or_else(|| passkey::Error::Failed("this system has no passkeys".into()))?;
        match session.add_passkey(keeper).await {
            // Only this app has forgotten about it, and Windows still offers it.
            Ok(_) | Err(Error::Passkey(passkey::Error::AlreadyThere)) => Ok(()),
            Err(error) => Err(error),
        }
    })
}

/// Whether somebody only closed the window of the system. They know that, so nobody has to tell them.
pub fn is_cancelled(error: &Error) -> bool {
    matches!(error, Error::Passkey(passkey::Error::Cancelled))
}
