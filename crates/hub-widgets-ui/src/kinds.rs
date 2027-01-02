//! What a widget can show, and how large. This is the only list of them: the desktop, Home and the start window have the
//! same ones, and the hub chooses among them, see [`Kind::of_thing`].

use gpui_kit::{App, Pixels, SharedString, size};
use hub_app::{OnDesktop, keep};
use hub_client::protocol::{
    Audience,
    front::{HomeKind, HomeSize, HomeThing},
    screens::{Screen, Widget},
};
use hub_day_ui::Today;
use hub_files_ui::PhotoOfTheDay;
use hub_house_ui::DeviceWidget;
use hub_posts_ui::WallWidget;
use hub_screens_ui::{Brought, Screens};
use hub_ui::{Icon, high, on_desktop::has_place};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::places::GAP;

/// How high all widgets are on Home: three rows of two lines each.
pub const HIGH_ON_HOME: f32 = 188.;

/// A new one is drawn in `face`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
    /// What electricity costs now and in the next hours.
    Electricity,
    /// One device in the house.
    Device(Uuid),
    Photo,
    /// One of those that a program brings, such as a shopping list.
    Brought {
        screen: Uuid,
        id: SharedString,
    },
    /// What a program without a widget of its own says in a few words.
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

    /// What the hub calls it.
    pub fn on_home(self) -> HomeSize {
        match self {
            Self::Small => HomeSize::Small,
            Self::Medium => HomeSize::Medium,
            Self::Large => HomeSize::Large,
        }
    }

    /// How large somebody sees it before they choose it. On Home, all of them are equally high, and the row decides how
    /// wide exactly.
    pub fn sample(self, cx: &App) -> gpui_kit::Size<Pixels> {
        if has_place(cx) {
            return self.room();
        }
        let wide = match self {
            Self::Small => 188.,
            Self::Medium => 290.,
            Self::Large => 440.,
        };
        size(high(wide), high(HIGH_ON_HOME))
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
        if hub_house_ui::has_price(cx) {
            all.push(Self::Electricity);
        }
        let brought = Brought::all(cx);
        let brought = brought.read(cx).list().to_vec();
        let screens = Screens::all(cx).read(cx);
        let has_own = |screen: &Screen| brought.iter().any(|widget| screen.has(widget.screen));
        let glances = screens.glances().into_iter().filter(|(screen, _)| !has_own(screen));
        all.extend(glances.map(|(screen, _)| Self::Screen(screen.id)));
        all.extend(brought.iter().map(Self::brought));
        all.extend(DeviceWidget::all(cx).into_iter().map(Self::Device));
        all
    }

    /// The one that a page puts on the desktop.
    pub fn of(what: &OnDesktop) -> Self {
        match what {
            OnDesktop::Photo => Self::Photo,
            OnDesktop::Wall => Self::Wall,
            OnDesktop::Program { screen, id } => Self::Brought { screen: *screen, id: id.clone().into() },
            OnDesktop::Glance(screen) => Self::Screen(*screen),
            OnDesktop::Device(device) => Self::Device(*device),
            OnDesktop::Electricity => Self::Electricity,
        }
    }

    /// The one that shows what the hub has chosen for Home. None for what is no widget, such as the background.
    pub fn of_thing(thing: &HomeThing) -> Option<Self> {
        Some(match thing.kind {
            HomeKind::Day => Self::Today,
            HomeKind::Upcoming => Self::Events,
            HomeKind::Schedule => Self::Schedule,
            HomeKind::Weather => Self::Weather,
            HomeKind::House => Self::House,
            HomeKind::Electricity => Self::Electricity,
            HomeKind::Device => Self::Device(thing.id.parse().ok()?),
            HomeKind::Photo => Self::Photo,
            HomeKind::Notice => Self::Attention,
            HomeKind::Wall => Self::Wall,
            HomeKind::Screen => match thing.widget()? {
                (screen, Some(id)) => Self::Brought { screen, id: id.to_owned().into() },
                (screen, None) => Self::Screen(screen),
            },
            HomeKind::Background | HomeKind::Other => return None,
        })
    }

    /// What the hub knows it as when it chooses. None for what it never leaves out, and for what shows its choice.
    pub fn thing(&self) -> Option<HomeThing> {
        Some(match self {
            Self::Today => HomeKind::Day.into(),
            Self::Events => HomeKind::Upcoming.into(),
            Self::Schedule => HomeKind::Schedule.into(),
            Self::Weather => HomeKind::Weather.into(),
            Self::House => HomeKind::House.into(),
            Self::Electricity => HomeKind::Electricity.into(),
            Self::Device(device) => HomeThing::new(HomeKind::Device, device),
            Self::Photo => HomeKind::Photo.into(),
            Self::Wall => HomeKind::Wall.into(),
            Self::Brought { screen, id } => HomeThing::of_widget(*screen, id),
            Self::Screen(screen) => HomeThing::new(HomeKind::Screen, screen),
            Self::Attention | Self::ForYou => return None,
        })
    }

    /// Whether there is anything to see in it right now.
    pub fn has_something(&self, cx: &mut App) -> bool {
        let photo = (*self == Self::Photo).then(|| keep(cx, PhotoOfTheDay::new));
        let (today, screens) = (Today::of(cx), Screens::all(cx));
        match self {
            Self::Events => today.read(cx).everybody().read(cx).is_known(),
            Self::Weather => today.read(cx).forecast().is_some_and(|forecast| forecast.at(Timestamp::now()).is_some()),
            Self::Attention => !today.read(cx).for_all_eyes().is_empty(),
            Self::Schedule => !today.read(cx).people(cx).is_empty(),
            Self::Photo => photo.is_some_and(|photo| photo.read(cx).words().is_some()),
            Self::House => hub_house_ui::has_devices(cx),
            Self::Electricity => hub_house_ui::has_price(cx),
            Self::Device(device) => DeviceWidget::name(*device, cx).is_some(),
            Self::Wall => WallWidget::has_notes(cx),
            Self::Screen(id) => screens.read(cx).glances().iter().any(|(screen, _)| screen.id == *id),
            Self::Brought { screen, id } => Brought::all(cx).read(cx).get(*screen, id).is_some(),
            Self::Today => true,
            Self::ForYou => false,
        }
    }

    pub fn brought(widget: &Widget) -> Self {
        Self::Brought { screen: widget.screen, id: widget.id.clone().into() }
    }

    /// None for one that is gone, or that the hub has not told about yet.
    pub fn name(&self, cx: &mut App) -> Option<SharedString> {
        Some(match self {
            Self::Events => "Upcoming events".into(),
            Self::Weather => "Weather".into(),
            Self::Attention => "Needs attention".into(),
            Self::Wall => "Wall".into(),
            Self::ForYou => "For you".into(),
            Self::Today => "Today".into(),
            Self::Schedule => "Family schedule".into(),
            Self::House => "Smart home".into(),
            Self::Electricity => "Electricity price".into(),
            Self::Device(device) => DeviceWidget::name(*device, cx)?,
            Self::Photo => "Photos".into(),
            Self::Brought { screen, id } => Brought::all(cx).read(cx).get(*screen, id)?.name.clone().into(),
            Self::Screen(id) => Screens::all(cx).read(cx).get(*id)?.name.clone().into(),
        })
    }

    /// The same for a list, where several devices can have the same name.
    pub fn full_name(&self, cx: &mut App) -> Option<SharedString> {
        match self {
            Self::Device(device) => DeviceWidget::full_name(*device, cx),
            _ => self.name(cx),
        }
    }

    /// What it is for, in one sentence.
    pub fn about(&self, cx: &mut App) -> SharedString {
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
            Self::Electricity => "See what electricity costs now and when it's cheap.".into(),
            Self::Device(_) => "See how this device is, and control it.".into(),
            Self::Photo => "See one of your best photos, with a new one every day.".into(),
            Self::Brought { screen, id } => {
                let brought = Brought::all(cx).read(cx);
                brought.get(*screen, id).map(|widget| widget.about.clone().into()).unwrap_or_default()
            }
            Self::Screen(id) => {
                Screens::all(cx).read(cx).get(*id).map(|screen| screen.about.clone().into()).unwrap_or_default()
            }
        }
    }

    pub fn icon(&self, cx: &mut App) -> Icon {
        match self {
            Self::Events => Icon::Calendar,
            Self::Weather => Icon::Named("weather"),
            Self::Attention => Icon::Named("bell"),
            Self::Wall => Icon::Named("pin"),
            Self::ForYou => Icon::Assistant,
            Self::Today => Icon::Named("sun"),
            Self::Schedule => Icon::People,
            Self::House => Icon::Named("smart-home"),
            Self::Electricity => Icon::Named("energy"),
            Self::Device(device) => DeviceWidget::icon(*device, cx),
            Self::Photo => Icon::Photos,
            Self::Brought { screen, id } => {
                let brought = Brought::all(cx).read(cx);
                brought.get(*screen, id).map_or(Icon::Assistant, |widget| hub_screens_ui::icon(&widget.icon))
            }
            Self::Screen(id) => {
                let screens = Screens::all(cx).read(cx);
                screens.get(*id).map_or(Icon::Assistant, |screen| hub_screens_ui::icon(&screen.icon))
            }
        }
    }

    /// Whether everybody at home may read its name.
    pub fn is_for_all(&self, cx: &mut App) -> bool {
        match self {
            Self::Brought { screen, id } => {
                Brought::all(cx).read(cx).get(*screen, id).is_some_and(|widget| widget.audience == Audience::Home)
            }
            Self::Screen(id) => {
                Screens::all(cx).read(cx).get(*id).is_some_and(|screen| screen.audience == Audience::Home)
            }
            _ => true,
        }
    }

    pub fn extents(&self, cx: &App) -> &'static [Extent] {
        use Extent::*;
        match self {
            Self::Device(device) => match DeviceWidget::has_more(*device, cx) {
                true => &[Small, Medium, Large],
                false => &[Small, Medium],
            },
            Self::Events | Self::Weather | Self::Wall | Self::Photo | Self::Brought { .. } | Self::Screen(_) => {
                &[Small, Medium, Large]
            }
            Self::Attention | Self::Schedule => &[Medium, Large],
            Self::House | Self::Electricity => &[Small, Medium],
            Self::ForYou | Self::Today => &[Medium],
        }
    }
}
