//! How good a password is, while somebody chooses it.

use gpui_kit::prelude::*;
use gpui_kit::{App, div, px};
use hub_ui::{ActiveStyle, StyledText};
use zxcvbn::{Score, zxcvbn};

/// How long a password would hold out against somebody who guesses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Strength {
    Weak,
    Fair,
    Good,
    Strong,
}

impl Strength {
    /// `known` are words an attacker would try first, such as the user's own name.
    pub fn of(password: &str, known: &[&str]) -> Self {
        match zxcvbn(password, known).score() {
            Score::Zero | Score::One => Self::Weak,
            Score::Two => Self::Fair,
            Score::Three => Self::Good,
            _ => Self::Strong,
        }
    }

    fn words(self) -> &'static str {
        match self {
            Self::Weak => "Weak. Try a few random words.",
            Self::Fair => "Good. Longer is better.",
            Self::Good => "Strong password.",
            Self::Strong => "Very strong password.",
        }
    }
}

/// Four bars that fill up as the password gets better.
pub fn meter(strength: Strength, cx: &App) -> impl IntoElement + use<> {
    let style = cx.style();
    let c = &style.colors;
    let color = match strength {
        Strength::Weak => c.critical,
        Strength::Fair => c.waiting_text,
        Strength::Good | Strength::Strong => c.text_secondary,
    };
    let filled = strength as usize + 1;
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(div().flex().gap(px(4.)).children(
            (0..4).map(|i| div().flex_1().h(px(3.)).rounded_full().bg(if i < filled { color } else { c.divider })),
        ))
        .child(div().text_caption(&style).child(strength.words()))
}

#[cfg(test)]
mod tests {
    use super::Strength;

    #[test]
    fn names_make_weak_passwords() {
        assert_eq!(Strength::of("password123", &[]), Strength::Weak);
        assert_eq!(Strength::of("emilmuller", &["emil", "muller"]), Strength::Weak);
        assert_eq!(Strength::of("violin gravel sunday teapot", &[]), Strength::Strong);
    }
}
