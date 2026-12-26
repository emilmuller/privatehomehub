//! How much other windows hide, so that nothing is drawn where nobody can see it. Windows tells an app when its window is
//! minimized, but not this.

/// Whether nothing of the window with this number can be seen. Ask in the background, because it looks at every window
/// that is open. Where the system does not tell, the answer is no.
pub fn is_covered(window: isize) -> bool {
    #[cfg(windows)]
    return windows_11::is_covered(window);
    #[cfg(not(windows))]
    {
        let _ = window;
        false
    }
}

/// A part of the screen, in pixels.
#[cfg_attr(not(windows), allow(dead_code, reason = "only Windows lets an app ask"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Part {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// How much of a screen shows the desktop, from 0 to 1.
#[cfg(windows)]
pub(crate) use windows_11::seen_of_desktop;

#[cfg_attr(not(windows), allow(dead_code, reason = "only Windows lets an app ask"))]
impl Part {
    fn is_empty(self) -> bool {
        self.left >= self.right || self.top >= self.bottom
    }

    /// How many pixels it has.
    pub fn area(self) -> i64 {
        i64::from(self.right - self.left) * i64::from(self.bottom - self.top)
    }

    fn within(self, other: Self) -> Self {
        Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        }
    }

    /// What is left of it around something that lies in front.
    fn without(self, front: Self) -> impl Iterator<Item = Self> {
        let hidden = self.within(front);
        let rest = if hidden.is_empty() {
            [Some(self), None, None, None]
        } else {
            [
                Some(Self { bottom: hidden.top, ..self }),
                Some(Self { top: hidden.bottom, ..self }),
                Some(Self { right: hidden.left, top: hidden.top, bottom: hidden.bottom, ..self }),
                Some(Self { left: hidden.right, top: hidden.top, bottom: hidden.bottom, ..self }),
            ]
        };
        rest.into_iter().flatten().filter(|part| !part.is_empty())
    }
}

#[cfg(windows)]
mod windows_11 {
    use windows::{
        Win32::{
            Foundation::{COLORREF, HWND, LPARAM, RECT},
            Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DWMWINDOWATTRIBUTE, DwmGetWindowAttribute},
            UI::WindowsAndMessaging::{
                EnumWindows, GWL_EXSTYLE, GetLayeredWindowAttributes, GetSystemMetrics, GetWindowLongPtrW, IsIconic,
                IsWindowVisible, LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA, LWA_COLORKEY, SM_CXVIRTUALSCREEN,
                SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WS_EX_LAYERED, WS_EX_NOREDIRECTIONBITMAP,
                WS_EX_TOPMOST, WS_EX_TRANSPARENT,
            },
        },
        core::BOOL,
    };

    use super::Part;
    use crate::desktop::has_icons;

    /// A window in this many pieces can be seen.
    const MANY: usize = 40;

    struct Search<'a> {
        is_it: &'a dyn Fn(HWND) -> bool,
        /// What can be seen of it.
        left: Vec<Part>,
        /// It comes behind all of those that lie in front of it.
        is_there: bool,
    }

    /// What can be seen of a window that takes up this part, if the window is there.
    fn seen(whole: Part, is_it: &dyn Fn(HWND) -> bool) -> Option<Vec<Part>> {
        let mut search = Search { is_it, left: vec![whole], is_there: false };
        // SAFETY: Windows calls `look` with this pointer before it comes back from here, and at no other time.
        #[allow(unsafe_code)]
        unsafe {
            // It also says that something went wrong when `look` has seen enough.
            _ = EnumWindows(Some(look), LPARAM(&raw mut search as isize));
        }
        // In many pieces it has not got that far.
        (search.is_there || search.left.len() >= MANY).then_some(search.left)
    }

    pub fn seen_of_desktop(screen: Part) -> f32 {
        let area = |seen: Vec<Part>| seen.into_iter().map(Part::area).sum::<i64>() as f32 / screen.area().max(1) as f32;
        seen(screen, &has_icons).map_or(1., area)
    }

    pub fn is_covered(window: isize) -> bool {
        let window = HWND(window as *mut _);
        let Some(whole) = bounds(window) else { return false };
        // SAFETY: these only ask Windows for numbers.
        #[allow(unsafe_code)]
        let screens = unsafe {
            let (left, top) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
            let (width, height) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
            Part { left, top, right: left + width, bottom: top + height }
        };
        seen(whole.within(screens), &|other| other == window)
            .is_some_and(|seen| seen.iter().all(|part| part.is_empty()))
    }

    /// Gets every window, from the one in front to the last one.
    #[allow(unsafe_code)]
    unsafe extern "system" fn look(window: HWND, search: LPARAM) -> BOOL {
        // SAFETY: it is the one that `seen` passes on, and nobody else has it meanwhile.
        let search = unsafe { &mut *(search.0 as *mut Search<'_>) };
        if (search.is_it)(window) {
            search.is_there = true;
            return false.into();
        }
        if let Some(front) = bounds(window).filter(|_| hides(window)) {
            search.left = search.left.iter().flat_map(|part| part.without(front)).collect();
        }
        (search.left.len() < MANY).into()
    }

    /// Whether nothing can be seen through this window.
    fn hides(window: HWND) -> bool {
        // SAFETY: all of them only read, also when the window has just been closed.
        #[allow(unsafe_code)]
        unsafe {
            if !IsWindowVisible(window).as_bool() || IsIconic(window).as_bool() {
                return false;
            }
            // Such as on another desktop, or an app from the Store that is asleep.
            if ask::<u32>(window, DWMWA_CLOAKED).is_none_or(|cloaked| cloaked != 0) {
                return false;
            }
            let style = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32;
            // Things that lie over the whole screen for a game or a recorder let everything through.
            let lies_over = WS_EX_NOREDIRECTIONBITMAP.0 | WS_EX_TOPMOST.0;
            if style & WS_EX_TRANSPARENT.0 != 0 || style & lies_over == lies_over {
                return false;
            }
            if style & WS_EX_LAYERED.0 == 0 {
                return true;
            }
            let (mut key, mut alpha, mut flags) = (COLORREF(0), 0, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
            GetLayeredWindowAttributes(window, Some(&mut key), Some(&mut alpha), Some(&mut flags)).is_ok()
                && !flags.contains(LWA_COLORKEY)
                && (!flags.contains(LWA_ALPHA) || alpha == 255)
        }
    }

    /// Without the shadow around it.
    fn bounds(window: HWND) -> Option<Part> {
        let RECT { left, top, right, bottom } = ask(window, DWMWA_EXTENDED_FRAME_BOUNDS)?;
        Some(Part { left, top, right, bottom })
    }

    fn ask<T: Default>(window: HWND, what: DWMWINDOWATTRIBUTE) -> Option<T> {
        let mut answer = T::default();
        // SAFETY: Windows writes no more than the size that it is told.
        #[allow(unsafe_code)]
        let done = unsafe { DwmGetWindowAttribute(window, what, (&raw mut answer).cast(), size_of::<T>() as u32) };
        done.is_ok().then_some(answer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn left_of(whole: Part, front: &[Part]) -> Vec<Part> {
        front.iter().fold(vec![whole], |left, front| left.iter().flat_map(|part| part.without(*front)).collect())
    }

    fn part(left: i32, top: i32, right: i32, bottom: i32) -> Part {
        Part { left, top, right, bottom }
    }

    #[test]
    fn several_windows_can_hide_one() {
        let whole = part(100, 100, 900, 700);
        assert_eq!(left_of(whole, &[]), [whole]);
        assert_eq!(left_of(whole, &[part(0, 0, 1920, 1080)]), []);
        // Side by side.
        assert_eq!(left_of(whole, &[part(0, 0, 500, 1080), part(500, 0, 1920, 1080)]), []);
        assert_eq!(left_of(whole, &[part(0, 0, 500, 1080), part(510, 0, 1920, 1080)]), [part(500, 100, 510, 700)]);
        // One that lies in the middle hides no more than itself.
        let around = left_of(whole, &[part(300, 300, 400, 400)]);
        assert_eq!(around.into_iter().map(Part::area).sum::<i64>(), whole.area() - 100 * 100);
    }
}
