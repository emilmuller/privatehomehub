//! Choosing what others get to see: a whole screen, or only the window of one app.

use std::{collections::HashMap, sync::Arc};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, FontWeight, ObjectFit, Pixels, RenderImage, Role, Window, div, img, px,
};
use hub_calls::{Caller, Image, Offer, glimpse, offers};
use hub_ui::{ActiveStyle, Icon, Notice, StyledText, Tone, close_dialog, open_dialog};
use image::{Frame, RgbaImage};

const WIDTH: Pixels = px(692.);
const EACH: Pixels = px(208.);
const HIGH: Pixels = px(124.);
const GAP: Pixels = px(12.);

/// Opens the window in which somebody chooses. `not` is the window of the call, which would only show itself.
pub fn open_share(caller: Caller, not: Option<String>, window: &mut Window, cx: &mut App) {
    open_dialog("Share your screen", WIDTH, |window, cx| cx.new(|cx| Share::new(caller, not, window, cx)), window, cx);
}

struct Share {
    caller: Caller,
    /// `None` while it looks.
    offers: Option<Vec<Offer>>,
    glimpses: HashMap<String, Arc<RenderImage>>,
}

impl Share {
    fn new(caller: Caller, not: Option<String>, window: &Window, cx: &mut Context<Self>) -> Self {
        let scale = window.scale_factor();
        let [wide, high] = [EACH, HIGH].map(|length| (length.as_f32() * scale).ceil() as u32);
        cx.spawn(async move |this, cx| {
            let all = cx.background_executor().spawn(async move {
                let mut all = offers();
                all.retain(|offer| Some(&offer.id) != not.as_ref());
                all
            });
            let all = all.await;
            let ids: Vec<String> = all.iter().map(|offer| offer.id.clone()).collect();
            let found = this.update(cx, |this: &mut Self, cx| {
                this.offers = Some(all);
                cx.notify();
            });
            if found.is_err() {
                return;
            }
            // One after the other, because a window has to draw itself for it, and a slow one should not hold up the rest.
            for id in ids {
                let asked = id.clone();
                let taken = cx.background_executor().spawn(async move { glimpse(&asked, wide, high).and_then(drawn) });
                let Some(picture) = taken.await else { continue };
                let shown = this.update(cx, |this, cx| {
                    this.glimpses.insert(id, picture);
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
        })
        .detach();
        Self { caller, offers: None, glimpses: HashMap::new() }
    }

    fn offer(&self, offer: &Offer, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let radius = px(9.);
        let picture = match self.glimpses.get(&offer.id) {
            Some(picture) => img(picture.clone()).size_full().object_fit(ObjectFit::Contain).into_any_element(),
            None => Icon::Named(if offer.is_window { "window" } else { "screen-share" })
                .size(px(32.))
                .text_color(c.text_tertiary)
                .into_any_element(),
        };
        let (id, accent) = (offer.id.clone(), c.accent);
        div()
            .id(gpui_kit::SharedString::from(offer.id.clone()))
            .group("offer")
            .role(Role::Button)
            .aria_label(offer.name.clone())
            .flex()
            .flex_col()
            .gap(px(7.))
            .w(EACH)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.caller.share_screen(Some(id.clone()));
                close_dialog(window, cx);
            }))
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w_full()
                    .h(HIGH)
                    .p(px(6.))
                    .rounded(radius)
                    .overflow_hidden()
                    .bg(c.subtle_hover)
                    .child(picture)
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(radius)
                            .border_2()
                            .border_color(gpui_kit::transparent_black())
                            .group_hover("offer", move |this| this.border_color(accent)),
                    ),
            )
            .child(div().text_caption(&style).text_center().truncate().child(offer.name.clone()))
            .into_any_element()
    }

    fn group(&self, name: &'static str, is_window: bool, cx: &mut Context<Self>) -> Option<Div> {
        let all = self.offers.iter().flatten().filter(|offer| offer.is_window == is_window);
        let all: Vec<AnyElement> = all.map(|offer| self.offer(offer, cx)).collect();
        let heading = div().text_body(&cx.style()).font_weight(FontWeight::SEMIBOLD).child(name);
        let tiles = div().flex().flex_wrap().gap(GAP);
        (!all.is_empty()).then(|| div().flex().flex_col().gap(px(10.)).child(heading).child(tiles.children(all)))
    }
}

/// The app draws the same order of colors as pictures come in.
fn drawn(picture: Image) -> Option<Arc<RenderImage>> {
    let pixels = RgbaImage::from_raw(picture.width, picture.height, picture.data)?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(pixels)])))
}

impl Render for Share {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let groups = [self.group("Screens", false, cx), self.group("Windows", true, cx)];
        let is_empty = self.offers.as_ref().is_some_and(Vec::is_empty);
        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .min_h(px(180.))
            .when(is_empty, |this| this.child(Notice::new(Tone::Info, "There's nothing to share")))
            .children(groups.into_iter().flatten())
    }
}
