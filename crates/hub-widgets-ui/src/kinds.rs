//! What a widget can show, and how large.

use gpui_kit::{App, Pixels, SharedString, size};
use hub_screens_ui::Screens;
use hub_ui::{Icon, high};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::places::GAP;

/// A new one is drawn in `face`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Events,
    Weather,
    Attention,
    /// The notes for everybody at home.
    Wall,
    /// Whatever of the others matters most right now, see `for_you`.
    ForYou,
    Today,
    Schedule,
    House,
    Photo,
    /// What the assistant made, such as a shopping list.
    Screen(Uuid),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Extent {
    Small,
    Medium,
    Large,
}

impl Extent {
    pub fn name(self) -> &'static str {
        match self {
            Self::Small => "Small",
            Self::Medium => "Medium",
            Self::Large => "Large",
        }
    }

    /// Two small ones with the gap between them are as wide as a medium one, and two medium ones as high as a large one.
    pub fn room(self) -> gpui_kit::Size<Pixels> {
        let one = high(164.);
        let two = one * 2. + GAP;
        match self {
            Self::Small => size(one, one),
            Self::Medium => size(two, one),
            Self::Large => size(two, two),
        }
    }
}

impl Kind {
    /// Everything there is for whoever is signed in, what most people want first.
    pub fn all(cx: &mut App) -> Vec<Self> {
        let mut all = vec![
            Self::Events,
            Self::Weather,
            Self::Attention,
            Self::Wall,
            Self::ForYou,
            Self::Today,
            Self::Schedule,
            Self::Photo,
        ];
        if hub_house_ui::has_devices(cx) {
            all.push(Self::House);
        }
        let screens = Screens::all(cx).read(cx);
        all.extend(screens.glances().into_iter().map(|(screen, _)| Self::Screen(screen.id)));
        all
    }

    /// None for a screen that is gone.
    pub fn name(self, cx: &mut App) -> Option<SharedString> {
        Some(match self {
            Self::Events => "Upcoming events".into(),
            Self::Weather => "Weather".into(),
            Self::Attention => "Needs attention".into(),
            Self::Wall => "Wall".into(),
            Self::ForYou => "For you".into(),
            Self::Today => "Today".into(),
            Self::Schedule => "Family schedule".into(),
            Self::House => "Smart home".into(),
            Self::Photo => "Photos".into(),
            Self::Screen(id) => Screens::all(cx).read(cx).get(id)?.name.clone().into(),
        })
    }

    /// What it is for, in one sentence.
    pub fn about(self, cx: &mut App) -> SharedString {
        match self {
            Self::Events => "See the date and what's next on your calendars.".into(),
            Self::Weather => "See the current weather and the forecast at home.".into(),
            Self::Attention => {
                "See what needs someone, such as a reply or a bill, and deal with it right there.".into()
            }
            Self::Wall => "Read the notes for everyone at home, and add one.".into(),
            Self::ForYou => "See what matters most right now. Your assistant chooses what it shows.".into(),
            Self::Today => "Read your day in a sentence or two.".into(),
            Self::Schedule => "See when everyone at home is busy.".into(),
            Self::House => "See lights, doors and temperature, and turn things on or off.".into(),
            Self::Photo => "See one of your best photos, with a new one every day.".into(),
            Self::Screen(id) => {
                Screens::all(cx).read(cx).get(id).map(|screen| screen.about.clone().into()).unwrap_or_default()
            }
        }
    }

    pub fn icon(self, cx: &mut App) -> Icon {
        match self {
            Self::Events => Icon::Calendar,
            Self::Weather => Icon::Named("weather"),
            Self::Attention => Icon::Named("bell"),
            Self::Wall => Icon::Named("pin"),
            Self::ForYou => Icon::Assistant,
            Self::Today => Icon::Named("sun"),
            Self::Schedule => Icon::People,
            Self::House => Icon::Named("smart-home"),
            Self::Photo => Icon::Photos,
            Self::Screen(id) => {
                let screens = Screens::all(cx).read(cx);
                screens.get(id).map_or(Icon::Assistant, |screen| hub_screens_ui::icon(&screen.icon))
            }
        }
    }

    pub fn extents(self) -> &'static [Extent] {
        use Extent::*;
        match self {
            Self::Events | Self::Weather | Self::Wall | Self::Photo | Self::Screen(_) => &[Small, Medium, Large],
            Self::Attention => &[Medium, Large],
            Self::House => &[Small, Medium],
            Self::ForYou | Self::Today | Self::Schedule => &[Medium],
        }
    }
}
