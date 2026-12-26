//! Says where everything is, to whoever is on this computer for the first time: what is on the desktop, how the pages
//! open, and what goes on without a window. Later, the search still finds it.

use std::fs;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Hsla, SharedString, Window, div, px, rgb};
use hub_app::{Account, Section, go_to, own_folder};
use hub_colors::Hue;
use hub_ui::{ActiveStyle, Button, Icon, Kind, Scrolls, StyledText, Toolbar, icon_tile, screen};

use crate::{anywhere, at_taskbar, start_by_itself};

pub const INTRO: Section = Section::new("get-started", "Get started", Icon::Info, |_, cx| cx.new(|_| Intro).into())
    .about("Where to find your widgets, apps and assistant")
    .unlisted()
    .size(560., 580.);

/// In the folder of each person.
const SEEN: &str = "get-started.json";

/// Whether whoever is signed in has not seen it on this computer.
pub fn is_new(cx: &App) -> bool {
    own_folder(cx).is_some_and(|folder| !folder.join(SEEN).exists())
}

pub fn open(cx: &mut App) {
    if let Some(folder) = own_folder(cx)
        && let Err(error) = fs::create_dir_all(&folder).and_then(|()| fs::write(folder.join(SEEN), "true"))
    {
        tracing::warn!(%error, "where everything is will be said once more");
    }
    go_to(INTRO.id, cx);
}

struct Intro;

/// One thing and where it is.
struct Place {
    icon: Icon,
    color: Hue,
    name: &'static str,
    words: SharedString,
}

fn places(cx: &App) -> Vec<Place> {
    let mut places = vec![
        Place {
            icon: Icon::Named("computer"),
            color: Hue::Blue,
            name: "Widgets on your desktop",
            words:
                "Your calendar, the weather and what needs attention. Drag a widget to move it, or right-click it for \
                    more."
                    .into(),
        },
        Place {
            icon: Icon::Named("apps"),
            color: Hue::Orange,
            name: "Apps in the Start menu",
            words:
                "Calendar, Messages, Photos and the others each open in their own window. Pin the ones you use most \
                    to the taskbar."
                    .into(),
        },
    ];
    let keys = anywhere::name_now(cx);
    if at_taskbar::is_possible() {
        let asks = keys.map(|keys| format!(" {keys} opens quick add in any program."));
        places.push(Place {
            icon: Icon::Assistant,
            color: Hue::Purple,
            name: "Assistant on the taskbar",
            words: format!("Click it to ask a question or get something done.{}", asks.unwrap_or_default()).into(),
        });
    } else if let Some(keys) = keys {
        places.push(Place {
            icon: Icon::Assistant,
            color: Hue::Purple,
            name: "Quick add",
            words: format!("{keys} adds an event or asks your assistant, in any program.").into(),
        });
    }
    let starts = if start_by_itself::is_possible() { " You can turn on Start with Windows in Settings." } else { "" };
    places.push(Place {
        icon: Icon::Named("bell"),
        color: Hue::Red,
        name: "Notifications without a window",
        words: format!(
            "The app keeps running in the system tray. To stop it, right-click its icon and choose Quit.{starts}"
        )
        .into(),
    });
    places
}

fn line(Place { icon, color, name, words }: Place, cx: &App) -> Div {
    let style = cx.style();
    let color: Hsla = rgb(color.fill(false)).into();
    div().flex().items_start().gap(px(16.)).child(icon_tile(icon, color, px(40.))).child(
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(div().text_strong(&style).child(name))
            .child(div().text_note(&style).child(words)),
    )
}

impl Render for Intro {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let home = cx.global::<Account>().me.hub.name.clone();
        let lines: Vec<_> = places(cx).into_iter().map(|place| line(place, cx)).collect();
        let edit = Button::new("widgets", "Edit widgets").on_click(|_, window, cx| {
            go_to(hub_widgets_ui::WIDGETS.id, cx);
            window.remove_window();
        });
        let done = Button::new("done", "Done").kind(Kind::Primary).on_click(|_, window, _| window.remove_window());
        let page = div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div().id("places").flex_1().min_h_0().scrolls().px(px(44.)).pt(px(12.)).pb(px(24.)).child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(26.))
                        .child(div().text_title(&style).pb(px(2.)).child(format!("Welcome to {home}")))
                        .children(lines),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .gap(px(8.))
                    .px(px(28.))
                    .pb(px(24.))
                    .pt(px(12.))
                    .child(edit)
                    .child(done),
            );
        screen(Toolbar::new("").inner(), page, cx)
    }
}
