use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, SharedString, Window, div, px};
use hub_app::{Part, Section, go_to};
use hub_client::protocol::front::{ChosenBy, HomeKind, HomeThing, Wish};
use hub_day_ui::Front;
use hub_screens_ui::Screens;
use hub_ui::{ActiveStyle, Button, Card, Icon, Segmented, StyledText, heading, on_desktop, on_off, page, row, switch};
use hub_views::home::why;
use hub_widgets_ui::{SHOW_WIDGETS, WIDGETS, Widgets, for_you};

use uuid::Uuid;

use crate::{desk, look};

/// Windows has a place for widgets, and everything else has Home.
pub const HOME_SCREEN: Section =
    Section::new("home-screen", NAME, ICON, |window, cx| cx.new(|cx| HomeScreenPage::new(window, cx)).into())
        .setting()
        .parts(PARTS);

const NAME: &str = if cfg!(windows) { WIDGETS.name } else { "Home screen" };
const ICON: Icon = if cfg!(windows) { WIDGETS.icon } else { Icon::Named("screen") };
const PARTS: &[Part] = if cfg!(windows) {
    &[Part::of(IN_WIDGET, ICON), Part::of(FULL_SCREEN, Icon::Named("tablet"))]
} else {
    &[Part::of(ON_HOME, Icon::Home)]
};
const FULL_SCREEN: &str = "Full-screen Home";
const ON_HOME: &str = "Show on Home";
const IN_WIDGET: &str = "Show in the For you widget";

/// Whether this computer has widgets on its desktop or Home in full screen, and what is on Home: whether it is chosen
/// automatically, and what of it somebody always or never wants there.
struct HomeScreenPage {
    front: Entity<Front>,
    screens: Entity<Screens>,
    widgets: Entity<Widgets>,
}

/// Something that can be on Home, whether it is there right now or not.
struct Known {
    thing: HomeThing,
    name: String,
    /// Why it is there right now, or why not.
    why: String,
    wish: Wish,
}

impl HomeScreenPage {
    fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let front = Front::of(cx);
        cx.observe(&front, |_, _, cx| cx.notify()).detach();
        let screens = Screens::all(cx);
        cx.observe(&screens, |_, _, cx| cx.notify()).detach();
        let widgets = Widgets::of(cx);
        cx.observe(&widgets, |_, _, cx| cx.notify()).detach();
        Self { front, screens, widgets }
    }

    /// Whether they are there, and the way to choose them.
    fn widgets(&self, cx: &mut Context<Self>) -> Card {
        let is_on = self.widgets.read(cx).is_on();
        let widgets = self.widgets.clone();
        let turn = on_off("show-widgets", SHOW_WIDGETS, is_on, cx, move |is_on, _, cx| {
            widgets.update(cx, |widgets, cx| widgets.turn(is_on, cx));
        });
        let edit = Button::new("widgets", "Edit widgets").on_click(|_, _, cx| go_to(WIDGETS.id, cx));
        let icon = WIDGETS.icon.size(px(24.)).text_color(cx.style().colors.text_secondary);
        let words = "Right-click a widget to change its size or remove it.";
        let actions = vec![edit.into_any_element(), turn.into_any_element()];
        Card::new().flush().child(row(icon, SHOW_WIDGETS, words, actions, true, cx))
    }

    fn full_screen(is_on: bool, cx: &mut Context<Self>) -> Card {
        let turn = on_off("full-screen", FULL_SCREEN, is_on, cx, |is_on, _, cx| {
            look::set_on_wall(is_on, cx);
            desk::stand_on_wall(is_on, cx);
        });
        let icon = Icon::Named("tablet").size(px(24.)).text_color(cx.style().colors.text_secondary);
        let words = "For a tablet on the wall. This computer then shows Home instead of widgets.";
        Card::new().flush().child(row(icon, FULL_SCREEN, words, vec![turn.into_any_element()], true, cx))
    }

    fn automatic(&self, cx: &mut Context<Self>) -> Card {
        let page = self.front.read(cx).page();
        let is_on = page.is_none_or(|page| page.automatic);
        let by_assistant = page.is_some_and(|page| page.things.iter().any(|placed| placed.by == ChosenBy::Assistant));
        let who = if by_assistant { "Your assistant" } else { "Simple rules" };
        let words = match is_on {
            true => format!(
                "Your assistant chooses what's on Home for the morning, the day, the evening and the night, and again \
                 when something important changes. Without AI, simple rules choose. Home doesn't change while you're \
                 looking at it.\n{who} chose what's there now."
            ),
            false => "Home stays the same. Urgent items still show up.".to_owned(),
        };
        let front = self.front.clone();
        let turn = switch("automatic", if is_on { "On" } else { "Off" }, is_on, cx, move |is_on, _, cx| {
            front.update(cx, |front, cx| front.set_automatic(is_on, cx));
        });
        let icon = Icon::Assistant.size(px(24.)).text_color(cx.style().colors.text_secondary);
        let title = "Update automatically";
        Card::new().flush().child(row(icon, title, words, vec![turn.into_any_element()], true, cx))
    }

    /// By name, so that nothing moves when something else is chosen. On a desktop, only what the widget can show.
    fn known(&self, cx: &App) -> Vec<Known> {
        let Some(page) = self.front.read(cx).page() else { return vec![] };
        let is_passing = |thing: &HomeThing| thing.kind == HomeKind::Notice;
        let placed = page.things.iter().filter(|placed| !is_passing(&placed.thing)).map(|placed| Known {
            thing: placed.thing.clone(),
            name: placed.name.clone(),
            why: format!("Shown now. {}", why(placed)),
            wish: placed.wish,
        });
        let others = page.others.iter().filter(|other| !other.passing).map(|other| Known {
            thing: other.thing.clone(),
            name: other.name.clone(),
            why: format!("Not shown now. {}", other.why),
            wish: other.wish,
        });
        let mut known: Vec<Known> = placed.chain(others).collect();
        known.retain(|known| desk::has_home(cx) || for_you::can_show(&known.thing));
        known.sort_by_key(|known| known.name.to_lowercase());
        known
    }

    fn icon_of_screen(&self, thing: &HomeThing, cx: &App) -> Option<Icon> {
        let id = Uuid::parse_str(&thing.id).ok().filter(|_| thing.kind == HomeKind::Screen)?;
        let screen = self.screens.read(cx).get(id)?;
        Some(hub_screens_ui::icon(&screen.icon))
    }

    fn things(&self, cx: &App) -> Card {
        const CHOICES: [Option<bool>; 3] = [None, Some(true), Some(false)];
        let color = cx.style().colors.text_secondary;
        let rows = self.known(cx).into_iter().enumerate().map(|(index, Known { thing, name, why, wish })| {
            let selected = CHOICES.iter().position(|choice| *choice == wish.show).unwrap_or(0);
            let id = SharedString::from(format!("show-{:?}-{}", thing.kind, thing.id));
            let (icon, words) = looks(thing.kind);
            let icon = self.icon_of_screen(&thing, cx).unwrap_or(icon);
            let front = self.front.clone();
            let names = ["Automatic", "Always", "Never"].map(SharedString::from).to_vec();
            let pick = Segmented::of(id, names, selected, move |index, _, cx| {
                front.update(cx, |front, cx| front.want(thing.clone(), CHOICES[index], cx));
            });
            let icon = icon.size(px(24.)).text_color(color);
            let words = format!("{words}\n{why}");
            row(icon, name, words, vec![pick.into_any_element()], index == 0, cx).into_any_element()
        });
        let rows: Vec<AnyElement> = rows.collect();
        rows.into_iter().fold(Card::new().flush(), Card::child)
    }
}

/// What it is recognised by, and what it shows.
fn looks(kind: HomeKind) -> (Icon, &'static str) {
    match kind {
        HomeKind::Day => (Icon::Named("sun"), "Your day in a sentence or two"),
        HomeKind::Upcoming => (Icon::Calendar, "Your next events"),
        HomeKind::Schedule => (Icon::People, "When everyone is busy"),
        HomeKind::Weather => (Icon::Named("weather"), "Current weather and forecast"),
        HomeKind::House => (Icon::Home, "Lights, doors and temperature"),
        HomeKind::Wall => (Icon::Named("pin"), "Notes for everyone at home"),
        HomeKind::Photo => (Icon::Photos, "One of your best photos"),
        HomeKind::Background => (Icon::Named("wallpaper"), "What you chose in Background"),
        HomeKind::SetUp => (Icon::Settings, "Suggestions for setting up your hub"),
        HomeKind::Screen => (Icon::Assistant, "Made by the assistant"),
        HomeKind::Notice | HomeKind::Other => (Icon::Assistant, ""),
    }
}

impl Render for HomeScreenPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let has_home = desk::has_home(cx);
        let words = match has_home {
            true => "Right-click anything on Home to see why it's there, or to hide it.",
            false => "Your calendar, the weather and more on your desktop.",
        };
        let first = if has_home { self.automatic(cx) } else { self.widgets(cx) };
        let has_things = (has_home || for_you::is_there(cx)) && !self.known(cx).is_empty();
        let things = has_things.then(|| {
            let shares = "To choose, your assistant gets a short summary of each item, and nothing private.";
            let title = if has_home { ON_HOME } else { IN_WIDGET };
            div().child(heading(title, shares, cx).pb(px(8.))).child(self.things(cx))
        });
        let full_screen = on_desktop::is_possible().then(|| Self::full_screen(has_home, cx));
        let content = div().flex().flex_col().gap(px(22.)).text_body(&style);
        page("home-screen", NAME, words, content.child(first).children(things).children(full_screen), cx)
    }
}
