//! Why a scene stands still. People should not have to guess, so the page where they choose one says it.

use gpui_kit::{App, Global, SharedString};

/// What keeps this computer from drawing a scene that moves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trouble {
    pub title: SharedString,
    pub text: SharedString,
}

#[derive(Default)]
struct Now(Option<Trouble>);

impl Global for Now {}

impl Trouble {
    /// What is the matter right now, if anything is.
    pub fn now(cx: &App) -> Option<Self> {
        cx.try_global::<Now>()?.0.clone()
    }

    /// Calls this whenever something else is the matter, or nothing any more.
    pub fn observe<T: 'static>(
        cx: &mut gpui_kit::Context<T>,
        then: impl FnMut(&mut T, &mut gpui_kit::Context<T>) + 'static,
    ) -> gpui_kit::Subscription {
        cx.default_global::<Now>();
        cx.observe_global::<Now>(then)
    }

    pub(super) fn slow(card: &str, is_real: bool) -> Self {
        let text = match is_real {
            true => format!(
                "{card} is taking too long to draw this background, maybe because another app is using it. The app will keep trying."
            ),
            false => format!(
                "This computer has no graphics card that the app can use, only {card}, so animating the background would slow it down."
            ),
        };
        Self { title: "Moving backgrounds are paused".into(), text: text.into() }
    }

    pub(super) fn failed(card: Option<String>, error: &anyhow::Error) -> Self {
        let card = card.unwrap_or_else(|| "The graphics card".into());
        let text = format!(
            "{card} reported: {error:#}. You see a still picture instead. Update the graphics driver, then restart the app."
        );
        Self { title: "Couldn't draw the background".into(), text: text.into() }
    }
}

/// Something is the matter, or not any more.
pub(super) fn tell(trouble: Option<Trouble>, cx: &mut App) {
    if Trouble::now(cx) != trouble {
        cx.set_global(Now(trouble));
    }
}
