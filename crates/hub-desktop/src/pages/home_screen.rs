use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, SharedString, Window, div, px};
use hub_app::Section;
use hub_client::protocol::front::{HomeKind, HomeThing, Wish};
use hub_files_ui::PhotoOfTheDay;
use hub_ui::{ActiveStyle, Card, Icon, Segmented, StyledText, page, row, switch};

use crate::home::front::Front;

pub const HOME_SCREEN: Section = Section::new("home-screen", "Home screen", Icon::Home, |window, cx| {
    cx.new(|cx| HomeScreenPage::new(window, cx)).into()
})
.setting();

/// What is on Home: whether it is chosen automatically, what of it somebody always or never wants there, and the photo.
struct HomeScreenPage {
    front: Entity<Front>,
    photo: Entity<PhotoOfTheDay>,
}

/// Something that can be on Home, whether it is there right now or not.
struct Known {
    thing: HomeThing,
    name: String,
    wish: Wish,
}

impl HomeScreenPage {
    fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let front = Front::of(cx);
        cx.observe(&front, |_, _, cx| cx.notify()).detach();
        let photo = cx.new(PhotoOfTheDay::new);
        cx.observe(&photo, |_, _, cx| cx.notify()).detach();
        Self { front, photo }
    }

    fn automatic(&self, cx: &mut Context<Self>) -> Card {
        let is_on = self.front.read(cx).page().is_none_or(|page| page.automatic);
        let words = match is_on {
            true => "Home shows what matters at the moment. It doesn't change while you're looking at it.",
            false => "Home stays the same. Urgent items still show up.",
        };
        let front = self.front.clone();
        let turn = switch("automatic", if is_on { "On" } else { "Off" }, is_on, cx, move |is_on, _, cx| {
            front.update(cx, |front, cx| front.set_automatic(is_on, cx));
        });
        let icon = Icon::Sparkle.size(px(24.)).text_color(cx.style().colors.text_secondary);
        let title = "Update automatically";
        Card::new().flush().child(row(icon, title, words, vec![turn.into_any_element()], true, cx))
    }

    /// By name, so that nothing moves when something else is chosen.
    fn known(&self, cx: &App) -> Vec<Known> {
        let Some(page) = self.front.read(cx).page() else { return vec![] };
        let is_passing = |thing: &HomeThing| matches!(thing.kind, HomeKind::Notice | HomeKind::Private);
        let placed = page.things.iter().filter(|placed| !is_passing(&placed.thing)).map(|placed| Known {
            thing: placed.thing.clone(),
            name: placed.name.clone(),
            wish: placed.wish,
        });
        let others = page.others.iter().filter(|other| !other.passing).map(|other| Known {
            thing: other.thing.clone(),
            name: other.name.clone(),
            wish: other.wish,
        });
        let mut known: Vec<Known> = placed.chain(others).collect();
        known.sort_by_key(|known| known.name.to_lowercase());
        known
    }

    fn things(&self, cx: &App) -> Card {
        const CHOICES: [Option<bool>; 3] = [None, Some(true), Some(false)];
        let color = cx.style().colors.text_secondary;
        let rows = self.known(cx).into_iter().enumerate().map(|(index, Known { thing, name, wish })| {
            let selected = CHOICES.iter().position(|choice| *choice == wish.show).unwrap_or(0);
            let id = SharedString::from(format!("show-{:?}-{}", thing.kind, thing.id));
            let (icon, words) = looks(thing.kind);
            let front = self.front.clone();
            let names = ["Automatic", "Always", "Never"].map(SharedString::from).to_vec();
            let pick = Segmented::of(id, names, selected, move |index, _, cx| {
                front.update(cx, |front, cx| front.want(thing.clone(), |wish| wish.show = CHOICES[index], cx));
            });
            let icon = icon.size(px(24.)).text_color(color);
            row(icon, name, words, vec![pick.into_any_element()], index == 0, cx).into_any_element()
        });
        let rows: Vec<AnyElement> = rows.collect();
        rows.into_iter().fold(Card::new().flush(), Card::child)
    }

    fn photo(&self, cx: &App) -> Card {
        const ROWS: [(Icon, &str, &str); 2] = [
            (Icon::Photos, "Photos on Home", "Private photos aren't used unless you select them."),
            (Icon::Clock, "Change photo", "To skip a photo, right-click it and select “Next photo”."),
        ];
        let color = cx.style().colors.text_secondary;
        let choices = PhotoOfTheDay::choices(&self.photo, cx).into_iter().zip(ROWS).enumerate();
        choices.fold(Card::new().flush(), |card, (index, (choice, (icon, title, words)))| {
            card.child(row(icon.size(px(24.)).text_color(color), title, words, vec![choice], index == 0, cx))
        })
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
        HomeKind::Photo => (Icon::Photos, "One of your best photos, in the background or as a picture"),
        HomeKind::Theme => (Icon::Named("art"), "The background of your theme"),
        HomeKind::SetUp => (Icon::Settings, "Suggestions for setting up your hub"),
        HomeKind::Screen => (Icon::Sparkle, "Made by the assistant"),
        HomeKind::Notice | HomeKind::Private | HomeKind::Other => (Icon::Sparkle, ""),
    }
}

impl Render for HomeScreenPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let heading = |words: &'static str| div().pb(px(8.)).text_strong(&style).child(words);
        let has_things = !self.known(cx).is_empty();
        let automatic = self.automatic(cx);
        page(
            "home-screen",
            "Home screen",
            "Right-click anything on Home to change its size or hide it. Drag it to move it.",
            div()
                .flex()
                .flex_col()
                .gap(px(22.))
                .text_body(&style)
                .child(automatic)
                .when(has_things, |this| {
                    this.child(div().child(heading("Show on Home")).child(self.things(cx)))
                })
                .child(div().child(heading("Photos")).child(self.photo(cx))),
            cx,
        )
    }
}
