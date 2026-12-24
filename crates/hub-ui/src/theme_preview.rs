//! What the app looks like in a theme, in small.

use std::{sync::Arc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, Context, Entity, ObjectFit, Pixels, RenderImage, Task, Window, div, ease_in_out, img, px,
};
use hub_scenes::{Shot, Spot, Stage, small};
use hub_themes::{Scene, Theme};
use image::Frame;
use jiff::Timestamp;

use crate::{
    ActiveStyle, Style, home_place,
    live::{Live, NewStill, picture_of},
    outside::Place,
    scene::{Down, show},
};

/// Somebody who only passes by does not want to see all of them move.
const LINGER: Duration = Duration::from_millis(140);
/// Large enough for a screen with small pixels.
const DRAWN: (u32, u32) = (640, 360);

/// A small window in front of the scene of a theme. The scene moves while the pointer is over it.
pub struct ThemePreview {
    theme: Arc<Theme>,
    still: Option<Arc<RenderImage>>,
    live: Option<Entity<Live<Stage>>>,
    /// Whether the scene has been drawn, so that it can take the place of the picture.
    is_live: bool,
    _drawing: Task<()>,
    waking: Task<()>,
}

impl ThemePreview {
    pub fn new(theme: Arc<Theme>, cx: &mut Context<Self>) -> Self {
        let home = home_place(cx).unwrap_or_else(Place::of_this_computer);
        let wanted = theme.clone();
        let drawn = cx.background_executor().spawn(async move { picture(&wanted, home) });
        let drawing = cx.spawn(async move |this, cx| {
            let Some(still) = drawn.await else { return };
            this.update(cx, |this, cx| {
                this.still = Some(still);
                cx.notify();
            })
            .ok();
        });
        cx.on_release(|this, cx| {
            if let Some(still) = this.still.take() {
                cx.drop_image(still, None);
            }
        })
        .detach();
        Self { theme, still: None, live: None, is_live: false, _drawing: drawing, waking: Task::ready(()) }
    }

    pub fn theme(&self) -> &Arc<Theme> {
        &self.theme
    }

    /// Lets the scene move for as long as somebody points at it.
    fn point(&mut self, is_over: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !is_over {
            self.waking = Task::ready(());
            (self.live, self.is_live) = (None, false);
            cx.notify();
        } else if self.live.is_none() && self.theme.scene != Scene::None {
            self.waking = cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(LINGER).await;
                this.update_in(cx, |this, window, cx| {
                    let live = show(this.theme.scene.clone(), Down::default(), window, cx);
                    cx.subscribe(&live, |this, _, _: &NewStill, cx| {
                        this.is_live = true;
                        cx.notify();
                    })
                    .detach();
                    this.live = Some(live);
                    cx.notify();
                })
                .ok();
            });
        }
    }
}

/// The scene as a picture: a ready one for the themes that come with the app, and otherwise it is drawn now.
fn picture(theme: &Theme, home: Place) -> Option<Arc<RenderImage>> {
    if theme.scene == Scene::None {
        return None;
    }
    if let Some(ready) = small(&theme.id) {
        let mut picture = image::load_from_memory(ready).ok()?.into_rgba8();
        // gpui wants blue first.
        picture.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
        return Some(Arc::new(RenderImage::new(vec![Frame::new(picture)])));
    }
    let shot = Shot {
        size: DRAWN,
        moment: Timestamp::now(),
        home: Spot { latitude: home.latitude, longitude: home.longitude },
        life: 30.,
        lean: [0.; 2],
        arrived: 1.,
        down: 0.,
    };
    let drawn = Stage::new(&theme.scene, shot.moment, None).and_then(|mut stage| stage.draw(&shot));
    drawn.inspect_err(|error| tracing::warn!(%error, "a theme has no preview")).ok().and_then(picture_of)
}

impl Render for ThemePreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let own = cx.style();
        let style = own.wearing(self.theme.clone(), own.dark, cx);
        let still = self.still.clone().map(|still| {
            div().absolute().inset_0().child(img(still).size_full().object_fit(ObjectFit::Cover)).with_animation(
                "still",
                Animation::new(Duration::from_millis(180)).with_easing(ease_in_out),
                |this, t| this.opacity(t),
            )
        });
        let live = self.live.clone().map(|live| {
            let layer = div().absolute().inset_0().child(live);
            if self.is_live {
                let fade = Animation::new(Duration::from_millis(320)).with_easing(ease_in_out);
                layer.with_animation("live", fade, |this, t| this.opacity(t)).into_any_element()
            } else {
                // It has to be there to be drawn at all.
                layer.opacity(0.).into_any_element()
            }
        });
        div()
            .id("theme")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(style.colors.window)
            .on_hover(cx.listener(|this, is_over: &bool, window, cx| this.point(*is_over, window, cx)))
            .children(still)
            .children(live)
            .child(small_window(&style, self.theme.scene == Scene::None))
    }
}

/// A window of the app with nothing to read in it: a list, a page with some lines, and a button.
fn small_window(style: &Style, is_alone: bool) -> impl IntoElement + use<> {
    let c = &style.colors;
    let line = |width: f32, height: f32, color| div().h(px(height)).w(px(width)).rounded_full().bg(color);
    let list = div()
        .flex()
        .flex_col()
        .flex_none()
        .w(px(34.))
        .pt(px(12.))
        .pl(px(7.))
        .gap(px(6.))
        .child(line(20., 4., c.accent))
        .child(line(16., 4., c.text_disabled))
        .child(line(20., 4., c.text_disabled))
        .child(line(13., 4., c.text_disabled));
    let page = div()
        .flex()
        .flex_col()
        .flex_1()
        .mt(px(7.))
        .p(px(8.))
        .gap(px(6.))
        .bg(c.pane)
        .rounded_tl(px(5.))
        .child(line(44., 6., c.text))
        .child(line(66., 3.5, c.text_tertiary))
        .child(line(54., 3.5, c.text_tertiary))
        .child(div().mt(px(2.)).h(px(11.)).w(px(30.)).rounded(px(3.)).bg(c.accent));
    let radius: Pixels = px(7.);
    div()
        .absolute()
        .bottom_0()
        .map(|this| if is_alone { this.left(px(22.)).right(px(22.)).top(px(20.)) } else { this.left(px(14.)).w(px(128.)).h(px(74.)) })
        .flex()
        .overflow_hidden()
        .rounded_t(radius)
        .bg(style.ground())
        .border_1()
        .border_b_0()
        .border_color(c.flyout_border)
        .shadow_lg()
        .child(list)
        .child(page)
}
