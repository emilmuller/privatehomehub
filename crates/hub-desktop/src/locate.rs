//! Asks where the home is.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Focusable, SharedString, Window, div, px};
use hub_app::{Account, HomeLocation, PlacePicked, PlaceSearch, failure, online};
use hub_client::protocol::Location;
use hub_ui::{ActiveStyle, Asked, Notice, StyledText, Tone, close_dialog, open_dialog, smooth};

struct Locate {
    place: Entity<PlaceSearch>,
    saving: bool,
    trouble: Option<SharedString>,
}

pub fn ask(window: &mut Window, cx: &mut App) {
    let make = |window: &mut Window, cx: &mut App| {
        let locate = cx.new(|cx| Locate::new(window, cx));
        let focus = locate.read(cx).place.focus_handle(cx);
        Asked::focused(locate, focus)
    };
    open_dialog("Where is home?", px(520.), make, window, cx);
}

impl Locate {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let now = HomeLocation::get(cx).cloned();
        let place = cx.new(|cx| PlaceSearch::new("Address", "Storgata 12, Oslo", now, window, cx));
        cx.subscribe_in(&place, window, |this, _, PlacePicked(location), window, cx| {
            if let Some(location) = location {
                this.save(location.clone(), window, cx);
            }
        })
        .detach();
        Self { place, saving: false, trouble: None }
    }

    fn save(&mut self, location: Location, window: &mut Window, cx: &mut Context<Self>) {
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
}

impl Render for Locate {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let words = "The light in the picture of your house, the calendar and the assistant then fit where you live. \
                     It stays on your hub.";
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(words))
            .child(
                smooth("trouble")
                    .in_gap(px(16.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Caution, words))),
            )
            .child(div().min_h(px(140.)).child(self.place.clone()))
            .child(div().text_caption(&style).child("Your hub looks it up with Photon, on the map of OpenStreetMap."))
    }
}
