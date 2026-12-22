use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::{App, Div, Pixels, Window, base::motion::Transition};

/// For what follows the pointer or the keyboard.
pub fn quick() -> Transition {
    Transition::new(Duration::from_millis(140))
}

/// Longer than anything takes to open with [`quick`].
pub const FOLDING: Duration = Duration::from_millis(200);

/// For what moves to another place.
pub fn smooth() -> Transition {
    Transition::new(Duration::from_millis(300))
}

const APPEARING: Duration = Duration::from_millis(240);

/// Lets something that was made at `born` rise into its place. A list forgets what is out of view, so this goes by the
/// time instead of by whether it was drawn before: nothing appears twice because somebody scrolls.
pub fn appear(element: Div, born: Option<Instant>, way: Pixels, window: &Window, cx: &App) -> Div {
    let Some(age) = born.map(|born| born.elapsed()).filter(|age| *age < APPEARING && !cx.reduce_motion()) else {
        return element;
    };
    window.request_animation_frame();
    let left = (1.0 - age.as_secs_f32() / APPEARING.as_secs_f32()).powi(3);
    element.relative().top(way * left).opacity(1.0 - left)
}
