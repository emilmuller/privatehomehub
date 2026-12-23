//! Asks where the home is.

use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Focusable, SharedString, Task, Window, div, px};
use hub_app::{Account, HomeLocation, failure, online};
use hub_client::protocol::Location;
use hub_ui::{ActiveStyle, Asked, Field, Icon, Notice, StyledText, Tone, close_dialog, open_dialog, progress_ring};

/// Somebody who stops typing for this long wants to see what there is.
const PAUSE: Duration = Duration::from_millis(600);

struct Locate {
    words: Entity<InputState>,
    found: Option<Vec<Location>>,
    searching: Option<Task<()>>,
    saving: bool,
    trouble: Option<SharedString>,
}

pub fn ask(window: &mut Window, cx: &mut App) {
    let make = |window: &mut Window, cx: &mut App| {
        let locate = cx.new(|cx| Locate::new(window, cx));
        let focus = locate.read(cx).words.focus_handle(cx);
        Asked::focused(locate, focus)
    };
    open_dialog("Where is home?", px(520.), make, window, cx);
}

impl Locate {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let words = cx.new(|cx| InputState::new(window, cx).placeholder("Storgata 12, Oslo"));
        cx.subscribe_in(&words, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => match this.found.as_deref() {
                Some([only]) => this.choose(only.clone(), window, cx),
                _ => this.search(Duration::ZERO, cx),
            },
            InputEvent::Change => this.search(PAUSE, cx),
            _ => {}
        })
        .detach();
        Self { words, found: None, searching: None, saving: false, trouble: None }
    }

    fn search(&mut self, pause: Duration, cx: &mut Context<Self>) {
        self.trouble = None;
        let words = self.words.read(cx).value().trim().to_owned();
        if words.chars().count() < 3 {
            (self.found, self.searching) = (None, None);
            return cx.notify();
        }
        // Another search takes the place of this one.
        self.searching = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(pause).await;
            let Ok(call) = this.update(cx, |_, cx| {
                let session = Account::session(cx);
                online(cx, async move { session.find_locations(&words).await })
            }) else {
                return;
            };
            let answer = call.await;
            let _ = this.update(cx, |this, cx| {
                this.searching = None;
                match answer {
                    Ok(found) => this.found = Some(found),
                    Err(error) => {
                        failure(&error, cx);
                        let words = "The map doesn't answer right now. Coordinates such as 59.91, 10.75 always work.";
                        (this.found, this.trouble) = (None, Some(words.into()));
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn choose(&mut self, location: Location, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.saving = true;
        let session = Account::session(cx);
        let call = online(cx, async move { session.set_location(&location).await });
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match answer {
                    Ok(()) => close_dialog(window, cx),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn results(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = style.colors.clone();
        let now = HomeLocation::get(cx).cloned();
        let found = self.found.as_deref().unwrap_or(now.as_slice());
        let rows = found.iter().enumerate().map(|(index, location)| {
            let whole = (location.address.as_str(), "");
            let is_words = |(first, _): &(&str, &str)| first.chars().any(char::is_alphabetic);
            let (first, others) = location.address.split_once(", ").filter(is_words).unwrap_or(whole);
            let choice = location.clone();
            div()
                .id(("location", index))
                .flex()
                .items_center()
                .gap(px(14.))
                .px(px(14.))
                .py(px(10.))
                .rounded(style.metrics.control_radius)
                .cursor_pointer()
                .hover(|this| this.bg(c.subtle_hover))
                .active(|this| this.bg(c.subtle_pressed))
                .on_click(cx.listener(move |this, _, window, cx| this.choose(choice.clone(), window, cx)))
                .child(Icon::Place.size(px(20.)).text_color(c.accent_text))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_strong(&style).truncate().child(first.to_owned()))
                        .when(!others.is_empty(), |this| {
                            this.child(div().text_caption(&style).truncate().child(others.to_owned()))
                        }),
                )
        });
        div().flex().flex_col().children(rows.collect::<Vec<_>>())
    }
}

impl Render for Locate {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let nothing = self.found.as_ref().is_some_and(Vec::is_empty);
        let words = "The light in the picture of your house, the calendar and the assistant then fit where you live. \
                     It stays on your hub.";
        let below = if self.searching.is_some() || self.saving {
            div().flex().justify_center().py(px(18.)).child(progress_ring("searching", px(24.), cx)).into_any_element()
        } else if nothing {
            let words = "Nothing found. Try the street and the town, or coordinates such as 59.91, 10.75.";
            div().text_body(&style).text_color(style.colors.text_secondary).child(words).into_any_element()
        } else {
            self.results(cx).into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(words))
            .child(Field::new(&self.words, "Address").icon(Icon::Search))
            .children(self.trouble.clone().map(|words| Notice::new(Tone::Caution, words)))
            .child(div().min_h(px(76.)).child(below))
            .child(div().text_caption(&style).child("Your hub looks it up with Photon, on the map of OpenStreetMap."))
    }
}
