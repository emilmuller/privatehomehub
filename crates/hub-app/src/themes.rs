use std::{sync::Arc, time::Duration};

use gpui_kit::{App, Global};
use hub_themes::{Choice, Themes};
use hub_ui::{Place, first_theme, home_place, wear};
use jiff::ZonedDateTime;

use crate::{Account, failure, online};

/// The themes that whoever uses the app can choose from, and what they chose. Before somebody has signed in, it is what
/// the last one had, so that the sign-in looks like their app.
#[derive(Debug, Clone, PartialEq)]
pub struct HomeThemes(Themes);

impl Global for HomeThemes {}

/// How often the app looks whether it is time for another theme.
const NEXT: Duration = Duration::from_secs(60);

impl HomeThemes {
    /// Begins with what the app knew the last time it ran.
    pub fn init(known: Option<Themes>, cx: &mut App) {
        cx.set_global(Self(known.unwrap_or_else(Themes::first)));
        dress(cx);
        // A holiday can begin at midnight.
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(NEXT).await;
                cx.update(dress);
            }
        })
        .detach();
    }

    pub fn get(cx: &App) -> &Themes {
        &cx.global::<Self>().0
    }

    /// The hub said something new.
    pub(crate) fn learn(themes: Themes, cx: &mut App) {
        if cx.global::<Self>().0 != themes {
            cx.set_global(Self(themes));
            dress(cx);
        }
    }

    /// Changes at once how the app looks, and tells the hub, which tells the other devices of this person.
    pub fn choose(choice: Choice, trouble: impl FnOnce(String, &mut App) + 'static, cx: &mut App) {
        let before = Self::get(cx).choice.clone();
        if choice == before {
            return;
        }
        Self::learn(Themes { choice: choice.clone(), ..Self::get(cx).clone() }, cx);
        let session = Account::session(cx);
        let sent = choice.clone();
        let call = online(cx, async move { session.choose_theme(&sent).await });
        cx.spawn(async move |cx| {
            if let Err(error) = call.await {
                cx.update(|cx| {
                    // Somebody may have chosen another one since.
                    if Self::get(cx).choice == choice {
                        Self::learn(Themes { choice: before, ..Self::get(cx).clone() }, cx);
                    }
                    let words = failure(&error, cx).to_string();
                    trouble(words, cx);
                });
            }
        })
        .detach();
    }
}

/// Gives the app the theme that it has today. It depends on where the home is, too.
pub(crate) fn dress(cx: &mut App) {
    let home = home_place(cx).unwrap_or_else(Place::of_this_computer);
    let theme = HomeThemes::get(cx).on(ZonedDateTime::now().date(), home.latitude).cloned();
    wear(theme.map_or_else(first_theme, Arc::new), cx);
}
