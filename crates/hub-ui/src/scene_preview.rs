//! A scene in small, to choose one.

use std::{sync::Arc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{Animation, AnimationExt, Context, Entity, ObjectFit, RenderImage, Task, Window, div, ease_in_out, img};
use hub_protocol::background::Scene;
use hub_scenes::Stage;

use crate::{
    effects::may_move,
    live::{Began, Live},
    outside::scene::{Down, is_here, show},
    picture::for_screen,
};

/// Somebody who only passes by does not want to see all of them move.
const LINGER: Duration = Duration::from_millis(140);

/// Fills whatever it is put in. The scene moves while the pointer is over it, unless nothing moves on this computer or it
/// would have to download the scene for that.
pub struct ScenePreview {
    scene: Scene,
    still: Option<Arc<RenderImage>>,
    live: Option<Entity<Live<Stage>>>,
    /// Whether the scene has been drawn, so that it can take the place of the picture.
    is_live: bool,
    _reading: Task<()>,
    waking: Task<()>,
}

impl ScenePreview {
    pub fn new(scene: Scene, cx: &mut Context<Self>) -> Self {
        let read = cx.background_executor().spawn(async move {
            let picture = image::load_from_memory(hub_scenes::small(scene)).ok()?;
            Some(for_screen(picture.into_rgba8()))
        });
        let reading = cx.spawn(async move |this, cx| {
            let still = read.await;
            this.update(cx, |this, cx| {
                this.still = still;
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
        Self { scene, still: None, live: None, is_live: false, _reading: reading, waking: Task::ready(()) }
    }

    /// Lets the scene move for as long as somebody points at it.
    fn point(&mut self, is_over: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !is_over {
            self.waking = Task::ready(());
            (self.live, self.is_live) = (None, false);
            cx.notify();
        } else if self.live.is_none() && may_move(cx) && is_here(self.scene) {
            self.waking = cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(LINGER).await;
                this.update_in(cx, |this, window, cx| {
                    let live = show(this.scene, Down::default(), window, cx, |live| live);
                    cx.subscribe(&live, |this, _, _: &Began, cx| {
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

impl Render for ScenePreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
            .id("scene")
            .relative()
            .size_full()
            .overflow_hidden()
            .on_hover(cx.listener(|this, is_over: &bool, window, cx| this.point(*is_over, window, cx)))
            .children(still)
            .children(live)
    }
}
