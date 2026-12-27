//! Choosing what others get to see: a whole screen, or only the window of one app. Nothing is shared before that.

use std::{collections::HashMap, sync::Arc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, Pixels, RenderImage, Role, SharedString, Size, WeakEntity, Window, div, img,
    px, size,
};
use hub_calls::{Image, Offer};
use hub_ui::{
    ActiveStyle, Icon, Notice, Reachable, StyledText, Tone, blue_first, close_dialog, dialog_content, number_of,
    on_off, open_dialog,
};
use image::RgbaImage;

use crate::Calls;

const TITLE: &str = "Choose what to share";
pub const SOUND: &str = "Share computer sound";
const WIDTH: Pixels = px(692.);
const IN_A_ROW: u16 = 3;
const TILE: Size<Pixels> = size(px(208.), px(126.));
/// Around the picture in a tile.
const EDGE: Pixels = px(8.);
/// How long the pictures stay as they are. Windows have to draw themselves for each.
const PAUSE: Duration = Duration::from_secs(2);

/// Lets somebody choose, for the call in this window.
pub fn open_share(calls: Entity<Calls>, window: &mut Window, cx: &mut App) {
    // The window of the call would only show itself, over and over.
    let not = number_of(window);
    let caller = calls.read(cx).caller.clone();
    let offers = cx.background_executor().spawn(async move { caller.offers(not) });
    window
        .spawn(cx, async move |cx| {
            let offers = offers.await;
            let _ = cx.update(|window, cx| {
                let make =
                    move |window: &mut Window, cx: &mut App| cx.new(|cx| Share::new(&calls, offers, not, window, cx));
                open_dialog(TITLE, WIDTH, make, window, cx);
            });
        })
        .detach();
}

struct Share {
    calls: WeakEntity<Calls>,
    offers: Vec<Offer>,
    /// By the id of the offer.
    glimpses: HashMap<String, Glimpse>,
}

struct Glimpse {
    image: Image,
    drawn: Arc<RenderImage>,
}

impl Share {
    fn new(
        calls: &Entity<Calls>,
        offers: Vec<Offer>,
        not: Option<isize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_in(calls, window, |_, calls, window, cx| {
            if calls.read(cx).active().is_none() {
                window.remove_window();
            }
            cx.notify();
        })
        .detach();
        cx.on_release(|this: &mut Self, cx| {
            this.glimpses.drain().for_each(|(_, glimpse)| cx.drop_image(glimpse.drawn, None));
        })
        .detach();
        let caller = calls.read(cx).caller.clone();
        let scale = window.scale_factor();
        let [wide, high] = [TILE.width, TILE.height].map(|it| ((it - EDGE * 2.).as_f32() * scale).round() as u32);
        let mut ids: Vec<String> = offers.iter().map(|offer| offer.id.clone()).collect();
        // For as long as somebody looks, so that what they open or close meanwhile comes and goes here too.
        cx.spawn(async move |this, cx| {
            loop {
                // One after the other, because a window has to draw itself for it, and a slow one may take a while.
                for id in ids {
                    let (caller, asked) = (caller.clone(), id.clone());
                    let taken = cx.background_executor().spawn(async move { caller.glimpse(&asked, wide, high) });
                    let taken = taken.await;
                    if this.update(cx, |this, cx| this.show(id, taken, cx)).is_err() {
                        return;
                    }
                }
                cx.background_executor().timer(PAUSE).await;
                let caller = caller.clone();
                let now = cx.background_executor().spawn(async move { caller.offers(not) }).await;
                ids = now.iter().map(|offer| offer.id.clone()).collect();
                if this.update(cx, |this, cx| this.offer(now, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
        Self { calls: calls.downgrade(), offers, glimpses: HashMap::new() }
    }

    /// Whatever is there already keeps its place, so that nobody clicks on something that has just moved.
    fn offer(&mut self, mut now: Vec<Offer>, cx: &mut Context<Self>) {
        let place = |offer: &Offer| self.offers.iter().position(|before| before.id == offer.id).unwrap_or(usize::MAX);
        now.sort_by_key(place);
        if now != self.offers {
            self.offers = now;
            cx.notify();
        }
    }

    /// Whoever minimizes a window still sees what was in it.
    fn show(&mut self, id: String, image: Option<Image>, cx: &mut Context<Self>) {
        let Some(image) = image.filter(|image| self.glimpses.get(&id).is_none_or(|before| before.image != *image))
        else {
            return;
        };
        let Some(drawn) = drawn(&image) else { return };
        if let Some(old) = self.glimpses.insert(id, Glimpse { image, drawn }) {
            cx.drop_image(old.drawn, None);
        }
        cx.notify();
    }

    fn tile(&self, offer: &Offer, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let (radius, accent) = (px(9.), c.accent);
        let picture = match self.glimpses.get(&offer.id) {
            Some(Glimpse { image, drawn }) => {
                let [width, height] = [image.width, image.height].map(|it| px(it as f32 / window.scale_factor()));
                img(drawn.clone()).w(width).h(height).rounded(px(4.)).into_any_element()
            }
            None => {
                let icon = if offer.is_window { Icon::Window } else { Icon::Named("screen-share") };
                icon.size(px(32.)).into_any_element()
            }
        };
        let (name, chosen) = (SharedString::from(offer.name.clone()), offer.clone());
        let frame = div()
            .absolute()
            .inset_0()
            .rounded(radius)
            .border_2()
            .border_color(gpui_kit::transparent_black())
            .group_hover("offer", move |this| this.border_color(accent));
        div()
            .id(SharedString::from(offer.id.clone()))
            .group("offer")
            .role(Role::Button)
            .aria_label(name.clone())
            .flex()
            .flex_col()
            .gap(px(6.))
            .min_w_0()
            .cursor_pointer()
            .reachable(cx)
            .on_click(cx.listener(move |this, _, window, cx| {
                let _ = this.calls.update(cx, |calls, _| calls.caller.share(Some(chosen.clone())));
                close_dialog(window, cx);
            }))
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w_full()
                    .h(TILE.height)
                    .rounded(radius)
                    .bg(c.subtle_hover)
                    .child(picture)
                    .child(frame),
            )
            .child(div().text_caption(&style).text_center().truncate().child(name))
            .into_any_element()
    }

    fn group(&self, are_windows: bool, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let all: Vec<&Offer> = self.offers.iter().filter(|offer| offer.is_window == are_windows).collect();
        let name = match all.len() {
            0 => return None,
            _ if are_windows => "Windows",
            1 => "Screen",
            _ => "Screens",
        };
        let tiles: Vec<AnyElement> = all.into_iter().map(|offer| self.tile(offer, window, cx)).collect();
        let heading = div().text_strong(&cx.style()).child(name);
        let tiles = div().grid().grid_cols(IN_A_ROW).gap_x(px(12.)).gap_y(px(14.)).children(tiles);
        Some(div().flex().flex_col().gap(px(8.)).child(heading).child(tiles))
    }

    fn sound(&self, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let is_on = self.calls.read_with(cx, |calls, _| !calls.devices.mute_screen).unwrap_or_default();
        let this = cx.weak_entity();
        let turn = move |on: bool, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                let _ = this.calls.update(cx, |calls, cx| calls.use_devices(|devices| devices.mute_screen = !on, cx));
                cx.notify();
            });
        };
        let more = "If you share a window, others only hear that app.";
        let words = div()
            .flex_1()
            .flex()
            .flex_col()
            .child(SOUND)
            .child(div().text_caption(&style).text_color(style.colors.text_secondary).child(more));
        div().flex().items_center().child(words).child(on_off("sound", SOUND, is_on, cx, turn))
    }
}

/// The app draws the same order of colors as pictures come in.
fn drawn(image: &Image) -> Option<Arc<RenderImage>> {
    let pixels = RgbaImage::from_raw(image.width, image.height, image.data.clone())?;
    Some(blue_first(pixels))
}

impl Render for Share {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let groups: Vec<Div> =
            [false, true].into_iter().filter_map(|are_windows| self.group(are_windows, window, cx)).collect();
        if groups.is_empty() {
            return div().child(Notice::new(Tone::Info, "No screens or windows to share"));
        }
        let groups = div().flex().flex_col().gap(px(20.)).children(groups);
        div().flex().flex_col().gap(px(18.)).child(dialog_content(groups, window, cx)).child(self.sound(cx))
    }
}
