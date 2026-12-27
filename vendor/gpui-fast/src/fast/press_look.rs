//! What can be clicked shows that it is pressed, also where nobody said how.
//!
//! Upstream only shows a press on an element with an `active` style. Most rows, tiles and links of
//! an app say how they look under the pointer and forget the press, so a click on them seems to do
//! nothing until its result is there. Here such an element goes one step further in the direction
//! of its hover style while it is pressed:
//!
//! - a ground that lets something through gets stronger. One that doesn't gets darker, or lighter
//!   where it is dark already,
//! - without a ground of its own, all of it lets a bit through. A control without a hover style, such
//!   as a checkbox, does that too.
//!
//! An `active` style takes its place. An empty one, as in `.active(|this| this)`, says that a press
//! doesn't show.
//!
//! Only one thing is pressed at a time: the front one of everything at the pointer that takes the
//! press. A button on a row that can be clicked too doesn't press the row.

use accesskit::Role;

use crate::{Fill, Hitbox, Hsla, Interactivity, StyleRefinement, Window};

/// How much stronger a ground gets that lets something through.
const STRONGER: f32 = 1.7;
/// What is left of the lightness of a bright ground that doesn't.
const DARKER: f32 = 0.88;
/// How much lightness a dark one gets.
const LIGHTER: f32 = 0.07;
/// How much is left to see of what has no ground.
const FAINTER: f32 = 0.65;

/// Gives an element that can be clicked an `active` style, if it has none.
pub(crate) fn fill_in(interactivity: &mut Interactivity) {
    if interactivity.active_style.is_some()
        || interactivity.group_active_style.is_some()
        || interactivity.click_listeners.is_empty()
    {
        return;
    }
    let look = match interactivity.hover_style.as_deref() {
        Some(hover) => further(hover),
        None if is_a_click(interactivity) => further(&StyleRefinement::default()),
        None => return,
    };
    interactivity.active_style = Some(Box::new(look));
}

/// Whether people click this and let go, going by its role. A slider is held.
fn is_a_click(interactivity: &Interactivity) -> bool {
    let is_held = matches!(
        interactivity.override_role,
        Some(Role::Slider | Role::ScrollBar | Role::SpinButton)
    );
    let is_written_in = matches!(
        interactivity.override_role,
        Some(
            Role::TextInput
                | Role::MultilineTextInput
                | Role::SearchInput
                | Role::PasswordInput
                | Role::ComboBox
        )
    );
    interactivity.is_control() && !is_held && !is_written_in
}

/// One step further than under the pointer.
fn further(hover: &StyleRefinement) -> StyleRefinement {
    let mut look = StyleRefinement::default();
    match hover.background.as_ref().and_then(Fill::color) {
        Some(mut ground) if ground.solid.a > 0. => {
            ground.solid = stronger(ground.solid);
            look.background = Some(Fill::Color(ground));
        }
        _ => {
            look.opacity = Some(match hover.opacity {
                Some(opacity) => opacity * FAINTER.sqrt(),
                None => FAINTER,
            });
        }
    }
    look
}

fn stronger(ground: Hsla) -> Hsla {
    if ground.a < 0.6 {
        return Hsla { a: ground.a * STRONGER, ..ground };
    }
    let l = if ground.l > 0.4 { ground.l * DARKER } else { ground.l + LIGHTER };
    Hsla { l, ..ground }
}

/// Whether a press at the pointer presses what has this hitbox.
pub(crate) fn is_pressed(hitbox: &Hitbox, window: &Window) -> bool {
    hitbox.is_hovered(window)
        && (!hitbox.takes_press
            || window.listens_at_pointer().is_none_or(|front| front == hitbox.id))
}
