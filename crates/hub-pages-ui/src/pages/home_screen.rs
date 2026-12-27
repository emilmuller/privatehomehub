use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Window, div, px};
use hub_app::{Part, Section, Seen};
use hub_client::protocol::front::{ChosenBy, HomeKind};
use hub_day_ui::Front;
use hub_ui::{ActiveStyle, Button, Card, Icon, StyledText, on_desktop, on_off, page, row};
use hub_widgets_ui::{SHOW_WIDGETS, WIDGETS, Widgets, show_gallery, wanted};

use crate::{device::device, look};

/// Windows has a place for widgets, and everything else has Home.
pub const HOME_SCREEN: Section =
    Section::new("home-screen", NAME, ICON, |window, cx| cx.new(|cx| HomeScreenPage::new(window, cx)).into())
        .seen(Seen::App)
        .setting()
        .also("start page, change home page, what is on home, desktop, hjemskjerm")
        .parts(PARTS);

const NAME: &str = if cfg!(windows) { WIDGETS.name } else { "Home screen" };
const ICON: Icon = if cfg!(windows) { WIDGETS.icon } else { Icon::Named("screen") };
const PARTS: &[Part] = if cfg!(windows) {
    &[Part::of(FULL_SCREEN, Icon::Named("tablet"))]
} else {
    &[Part::of(AUTOMATIC, Icon::Assistant)]
};
const FULL_SCREEN: &str = "Full-screen Home";
const AUTOMATIC: &str = "Update automatically";

/// Whether this computer has widgets on its desktop or Home in full screen, and whether what is on Home is chosen
/// automatically. The widgets themselves are chosen in their own window.
struct HomeScreenPage {
    front: Entity<Front>,
    widgets: Entity<Widgets>,
}

impl HomeScreenPage {
    fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let front = Front::of(cx);
        cx.observe(&front, |_, _, cx| cx.notify()).detach();
        let widgets = Widgets::of(cx);
        cx.observe(&widgets, |_, _, cx| cx.notify()).detach();
        Self { front, widgets }
    }

    /// The way to choose them and, on a desktop, whether they are there.
    fn widgets(&self, has_home: bool, cx: &mut Context<Self>) -> Card {
        let edit = Button::new("widgets", "Edit widgets").on_click(|_, _, cx| show_gallery(cx)).into_any_element();
        let icon = WIDGETS.icon.size(px(24.)).text_color(cx.style().colors.text_secondary);
        if has_home {
            let words = "Right-click a widget to change its size, see why it's there or hide it.";
            return Card::new().flush().child(row(icon, WIDGETS.name, words, vec![edit], true, cx));
        }
        let is_on = self.widgets.read(cx).is_on();
        let widgets = self.widgets.clone();
        let turn = on_off("show-widgets", SHOW_WIDGETS, is_on, cx, move |is_on, _, cx| {
            widgets.update(cx, |widgets, cx| widgets.turn(is_on, cx));
        });
        let words = "Right-click a widget to change its size or remove it.";
        Card::new().flush().child(row(icon, SHOW_WIDGETS, words, vec![edit, turn.into_any_element()], true, cx))
    }

    fn full_screen(is_on: bool, stand_on_wall: fn(bool, &mut App), cx: &mut Context<Self>) -> Card {
        let turn = on_off("full-screen", FULL_SCREEN, is_on, cx, move |is_on, _, cx| {
            look::set_on_wall(is_on, cx);
            stand_on_wall(is_on, cx);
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
                 when something important changes. It gets a short summary of each item, and nothing private. Without \
                 AI, simple rules choose. Home doesn't change while you're looking at it.\n{who} chose what's there \
                 now."
            ),
            false => "Home stays the same. Urgent items still show up.".to_owned(),
        };
        let front = self.front.clone();
        let turn = on_off("automatic", AUTOMATIC, is_on, cx, move |is_on, _, cx| {
            front.update(cx, |front, cx| front.set_automatic(is_on, cx));
        });
        let icon = Icon::Assistant.size(px(24.)).text_color(cx.style().colors.text_secondary);
        Card::new().flush().child(row(icon, AUTOMATIC, words, vec![turn.into_any_element()], true, cx))
    }
}

impl Render for HomeScreenPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let has_home = (device().has_home)(cx);
        let stand_on_wall = device().stand_on_wall.filter(|_| on_desktop::is_possible());
        let words = match has_home {
            true => "What you see when you open the app.",
            false => "Your calendar, the weather and more on your desktop.",
        };
        let content = div()
            .flex()
            .flex_col()
            .gap(px(22.))
            .text_body(&style)
            .children(has_home.then(|| self.automatic(cx)))
            .child(self.widgets(has_home, cx))
            .children(has_home.then(|| {
                let icon = Icon::Named("wallpaper");
                Card::new().flush().child(wanted(HomeKind::Background.into(), icon, "Background", cx))
            }))
            .children(stand_on_wall.map(|stand| Self::full_screen(has_home, stand, cx)));
        page("home-screen", NAME, words, content, cx)
    }
}
