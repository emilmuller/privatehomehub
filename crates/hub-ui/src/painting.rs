use std::{sync::Arc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, App, Bounds, Context, ObjectFit, Pixels, RenderImage, Size, Task, Window,
    canvas, div, ease_in_out, img, px,
};

use crate::picture::brought;

/// Somebody who changes the size of the window is not done yet.
const STILL_RESIZING: Duration = Duration::from_millis(90);

type Paint = Arc<dyn Fn(f32, f32) -> String + Send + Sync>;

/// A picture that the app draws itself, as SVG and exactly as large as the place it fills. It is drawn in the
/// background, and a new one fades in over the last.
pub struct Painting {
    paint: Option<Paint>,
    /// Counts what there was to paint.
    version: usize,
    size: Size<Pixels>,
    picture: Option<Arc<RenderImage>>,
    before: Option<Arc<RenderImage>>,
    /// Counts the pictures, so that each one fades in once.
    turn: usize,
    /// What the picture shows, or the one that is being painted.
    asked: Option<(usize, Size<Pixels>, f32)>,
    painting: Task<()>,
}

impl Painting {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| {
            for picture in this.before.take().into_iter().chain(this.picture.take()) {
                cx.drop_image(picture, None);
            }
        })
        .detach();
        Self {
            paint: None,
            version: 0,
            size: Size::default(),
            picture: None,
            before: None,
            turn: 0,
            asked: None,
            painting: Task::ready(()),
        }
    }

    /// Paints something else from now on. `paint` gets the width and the height, and answers with an SVG of that size.
    /// Call it only when something has changed.
    pub fn show(&mut self, paint: impl Fn(f32, f32) -> String + Send + Sync + 'static, cx: &mut Context<Self>) {
        self.paint = Some(Arc::new(paint));
        self.version += 1;
        cx.notify();
    }

    /// Nothing until it was laid out once. Whoever draws something on top of it can observe it for that.
    pub fn size(&self) -> Size<Pixels> {
        self.size
    }

    fn paint(&mut self, window: &Window, cx: &mut Context<Self>) {
        let scale = window.scale_factor();
        let asked = (self.version, self.size, scale);
        let Some(paint) = self.paint.clone() else { return };
        if self.size.width < px(1.) || self.size.height < px(1.) || self.asked == Some(asked) {
            return;
        }
        let is_resize = self.asked.is_some_and(|(_, size, _)| size != self.size);
        let wait = if is_resize { STILL_RESIZING } else { Duration::ZERO };
        let (width, height, renderer) = (self.size.width.as_f32(), self.size.height.as_f32(), cx.svg_renderer());
        self.asked = Some(asked);
        self.painting = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let painted = cx.background_executor().spawn(async move {
                let detail = scale / gpui_kit::SMOOTH_SVG_SCALE_FACTOR;
                renderer.render_single_frame(paint(width, height).as_bytes(), detail).map(brought)
            });
            match painted.await {
                Ok(picture) => {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(old) = std::mem::replace(&mut this.before, this.picture.replace(picture)) {
                            cx.drop_image(old, None);
                        }
                        this.turn += 1;
                        cx.notify();
                    });
                }
                Err(error) => tracing::error!(%error, "a picture could not be drawn"),
            }
        });
    }
}

impl Render for Painting {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.paint(window, cx);
        let fill = |picture: Arc<RenderImage>| -> AnyElement {
            div().absolute().inset_0().child(img(picture).size_full().object_fit(ObjectFit::Cover)).into_any_element()
        };
        let now = self.picture.clone().map(|picture| {
            div().absolute().inset_0().child(fill(picture)).with_animation(
                ("painting", self.turn),
                Animation::new(Duration::from_millis(320)).with_easing(ease_in_out),
                |this, t| this.opacity(t),
            )
        });
        // Only the layout knows how large it is.
        let this = cx.entity().downgrade();
        let measure = canvas(
            move |bounds: Bounds<Pixels>, window, cx: &mut App| {
                if this.read_with(cx, |this, _| this.size == bounds.size).unwrap_or(true) {
                    return;
                }
                // Whatever is said in the middle of drawing is not heard.
                window.defer(cx, move |_, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.size = bounds.size;
                        cx.notify();
                    });
                });
            },
            |_, (), _, _| (),
        );
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .children(self.before.clone().map(fill))
            .children(now)
            .child(measure.absolute().inset_0().size_full())
    }
}
