//! A diagram or a formula in a window of its own, where it can be enlarged and moved around.

use std::{io::Cursor, sync::Arc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    App, ClipboardItem, Context, Hsla, Image, ImageFormat, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, RenderImage, ScrollEvent, SharedString, Size, Task, Window, div, img, point, px, size,
};
use hub_figures::Figure;
use hub_ui::{ActiveStyle, Button, Icon, open_beside};

use crate::figures::{hex, raster};

/// Sharp enough to print.
const COPY: f32 = 3.;
/// No picture has more pixels than this on a side.
const MOST: f32 = 4000.;

#[derive(Clone)]
pub struct Larger {
    pub title: &'static str,
    pub source: SharedString,
    pub figure: Arc<Figure>,
    /// What it lies on, which goes along when it is copied.
    pub ground: Hsla,
}

/// Buttons that copy the picture and the source.
pub fn copies(larger: &Larger) -> [Button; 2] {
    let (picture, source) = (larger.clone(), larger.source.clone());
    [
        Button::icon_only("copy-picture", Icon::Photos, "Copy the picture").on_click(move |_, _, cx| picture.copy(cx)),
        Button::icon_only("copy-source", Icon::Copy, "Copy the source")
            .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(source.to_string()))),
    ]
}

impl Larger {
    fn copy(&self, cx: &mut App) {
        let mut figure = (*self.figure).clone();
        // In front of its ground, because other programs have one of another colour.
        if let Some(end) = figure.svg.find('>') {
            let ground =
                format!("<rect x=\"-50%\" y=\"-50%\" width=\"200%\" height=\"200%\" fill=\"{}\"/>", hex(self.ground));
            figure.svg.insert_str(end + 1, &ground);
        }
        let renderer = cx.svg_renderer();
        let made = cx.background_spawn(async move {
            let scale = COPY.min(MOST / figure.width.max(figure.height));
            png(&*raster(&renderer, &figure, scale)?).ok_or_else(|| "no picture".to_owned())
        });
        cx.spawn(async move |cx| match made.await {
            Ok(png) => cx.update(|cx| {
                cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, png)));
            }),
            Err(error) => tracing::warn!(error, "a figure could not be copied"),
        })
        .detach();
    }

    pub fn open(self, window: &mut Window, cx: &mut App) {
        let screen = window.display(cx).map_or(size(px(1280.), px(800.)), |display| display.visible_bounds().size);
        let Figure { width, height, .. } = *self.figure;
        // As large as it can be, without letters like on a poster.
        let most = size(f32::from(screen.width) * 0.86 - 44., f32::from(screen.height) * 0.86 - 130.);
        let fit = (most.width / width).min(most.height / height).min(2.2);
        let stage = size(px((width * fit).max(420.)), px((height * fit).max(200.)));
        let title = self.title;
        let make = move |_: &mut Window, cx: &mut App| {
            cx.new(|_| Stage {
                larger: self,
                size: stage,
                fit,
                zoom: 1.,
                at: Point::default(),
                from: None,
                sharp: None,
                asked: 0.,
                _task: None,
            })
        };
        open_beside(title, stage.width + px(44.), make, window, cx);
    }
}

fn png(picture: &RenderImage) -> Option<Vec<u8>> {
    let size = picture.size(0);
    let mut pixels = picture.as_bytes(0)?.to_vec();
    pixels.chunks_exact_mut(4).for_each(|pixel| pixel.swap(0, 2));
    let pixels = image::RgbaImage::from_raw(size.width.0.try_into().ok()?, size.height.0.try_into().ok()?, pixels)?;
    let mut out = Cursor::new(Vec::new());
    pixels.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

struct Stage {
    larger: Larger,
    size: Size<Pixels>,
    /// How much it is enlarged to fill the window.
    fit: f32,
    zoom: f32,
    /// How far it was moved from the middle.
    at: Point<Pixels>,
    from: Option<Point<Pixels>>,
    sharp: Option<Arc<RenderImage>>,
    /// The detail that `sharp` has or will have.
    asked: f32,
    _task: Option<Task<()>>,
}

impl Stage {
    /// Draws it again with as much detail as can be seen now.
    fn sharpen(&mut self, detail: f32, cx: &mut Context<Self>) {
        let Figure { width, height, .. } = *self.larger.figure;
        let detail = detail.min(MOST / width.max(height));
        if (self.asked / detail - 1.).abs() < 0.02 {
            return;
        }
        self.asked = detail;
        let (renderer, figure) = (cx.svg_renderer(), self.larger.figure.clone());
        let wait = if self.sharp.is_some() { Duration::from_millis(90) } else { Duration::ZERO };
        self._task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let drawn = cx.background_spawn(async move { raster(&renderer, &figure, detail) }).await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(picture) = drawn
                    && let Some(before) = this.sharp.replace(picture)
                {
                    cx.drop_image(before, None);
                }
                cx.notify();
            });
        }));
    }

    /// Enlarges it around a point, which is measured from the middle.
    fn enlarge(&mut self, by: f32, around: Point<Pixels>, cx: &mut Context<Self>) {
        let zoom = (self.zoom * by).clamp(1., 8.);
        let by = zoom / self.zoom;
        self.zoom = zoom;
        self.at = point(around.x - (around.x - self.at.x) * by, around.y - (around.y - self.at.y) * by);
        self.hold();
        cx.notify();
    }

    /// Keeps it from being pushed out of the window.
    fn hold(&mut self) {
        let Figure { width, height, .. } = *self.larger.figure;
        let room = |length: f32, window: Pixels| ((px(length * self.fit * self.zoom) - window) / 2.).max(px(0.));
        let (x, y) = (room(width, self.size.width), room(height, self.size.height));
        self.at = point(self.at.x.clamp(-x, x), self.at.y.clamp(-y, y));
    }
}

impl Render for Stage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        self.sharpen(self.fit * self.zoom * window.scale_factor(), cx);
        let Figure { width, height, .. } = *self.larger.figure;
        let shown = size(px(width * self.fit * self.zoom), px(height * self.fit * self.zoom));
        let middle = point(self.size.width / 2., self.size.height / 2.);
        let picture = self.sharp.clone().map(|picture| {
            img(picture)
                .absolute()
                .left(middle.x - shown.width / 2. + self.at.x)
                .top(middle.y - shown.height / 2. + self.at.y)
                .w(shown.width)
                .h(shown.height)
        });
        let stage = div()
            .id("stage")
            .relative()
            .w(self.size.width)
            .h(self.size.height)
            .overflow_hidden()
            .rounded(px(8.))
            .when(self.zoom > 1., |this| this.cursor_grab())
            .children(picture)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, _| this.from = Some(event.position)),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let Some(from) = this.from.filter(|_| event.dragging()) else { return };
                this.at += event.position - from;
                this.from = Some(event.position);
                this.hold();
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, _| this.from = None))
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, window, cx| {
                let turned = f32::from(event.delta.pixel_delta(px(40.)).y);
                // Under the title, and in from the edge of the window.
                let corner = point((window.viewport_size().width - this.size.width) / 2., px(50.));
                this.enlarge((turned / 500.).exp(), event.position - corner - middle, cx);
                cx.stop_propagation();
            }));
        let step = |id, icon, name, by: f32| {
            Button::icon_only(id, Icon::Named(icon), name)
                .on_click(cx.listener(move |this, _, _, cx| this.enlarge(by, Point::default(), cx)))
        };
        div().flex().flex_col().gap(px(12.)).font_family(style.text_font.clone()).child(stage).child(
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(step("smaller", "zoom-out", "Smaller", 1. / 1.4))
                .child(step("larger", "zoom-in", "Larger", 1.4))
                .child(div().flex_1())
                .children(copies(&self.larger)),
        )
    }
}
