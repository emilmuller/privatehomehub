//! Moving pictures. Each goes straight to the graphics card, and drawing it again costs next to nothing.

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{
    Bounds, ContentMask, Context, DevicePixels, DynamicTexture, Entity, Pixels, Point, Size, Window, canvas, px, size,
};
use hub_calls::{Caller, Image, Place};

/// How a picture fits into a space of another shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// Fills it. What does not fit is cut off, which is right for faces.
    Fill,
    /// Everything can be seen, which is right for screens.
    Whole,
}

/// What comes from one place, in one window.
pub struct Moving {
    caller: Caller,
    place: Place,
    texture: Option<(DynamicTexture, Size<DevicePixels>)>,
}

impl Moving {
    pub fn new<V: 'static>(caller: &Caller, place: Place, window: &Window, cx: &mut Context<V>) -> Entity<Self> {
        let mut pictures = caller.pictures(place);
        let caller = caller.clone();
        cx.new(|cx| {
            cx.spawn_in(window, async move |this, cx| {
                while pictures.changed().await.is_ok() {
                    let picture = pictures.borrow_and_update().clone();
                    let shown = this.update_in(cx, |this: &mut Self, window, cx| this.show(picture, window, cx));
                    if shown.is_err() {
                        return;
                    }
                }
            })
            .detach();
            cx.on_release(|this: &mut Self, _| this.forget()).detach();
            Self { caller, place, texture: None }
        })
    }

    fn forget(&mut self) {
        if let Some((texture, _)) = self.texture.take() {
            texture.remove();
        }
    }

    fn show(&mut self, picture: Option<Arc<Image>>, window: &mut Window, cx: &mut Context<Self>) {
        let was_there = self.is_there();
        let Some(picture) = picture else {
            self.forget();
            return cx.notify();
        };
        let size = Size { width: DevicePixels(picture.width as i32), height: DevicePixels(picture.height as i32) };
        let row = picture.width * 4;
        let shown = match self.texture {
            Some((texture, before)) if before == size => {
                let whole = Bounds { origin: Point::default(), size };
                window.update_dynamic_texture(texture, whole, &picture.data, row)
            }
            _ => window.create_dynamic_texture(size, &picture.data, row).map(|texture| {
                self.forget();
                self.texture = Some((texture, size));
                cx.notify();
            }),
        };
        if let Err(error) = shown {
            tracing::debug!(%error, "a picture could not be shown");
        }
        if was_there != self.is_there() {
            cx.notify();
        }
    }

    /// Nothing comes any more. The last picture should not stay, as if somebody had frozen.
    pub fn stop_now(&mut self, cx: &mut Context<Self>) {
        if self.is_there() {
            self.forget();
            cx.notify();
        }
    }

    /// Says how much space there is before the first picture comes. `None` if there is none, so that nothing has to be
    /// sent for it.
    pub fn expect(&self, space: Option<Size<Pixels>>, window: &Window) {
        let pixels = |length: Pixels| (length.as_f32() * window.scale_factor()).ceil() as u32;
        match space {
            None => self.caller.drawn_at(self.place, 0, 0),
            Some(space) if !self.is_there() => {
                self.caller.drawn_at(self.place, pixels(space.width), pixels(space.height));
            }
            Some(_) => {}
        }
    }

    pub fn is_there(&self) -> bool {
        self.texture.is_some()
    }

    /// Fills its parent.
    pub fn view(&self, fit: Fit) -> Option<impl IntoElement + use<>> {
        let (texture, whole) = self.texture?;
        let (caller, place) = (self.caller.clone(), self.place);
        let view = canvas(
            |_, _, _| {},
            move |bounds: Bounds<Pixels>, (), window, _| {
                let (wide, high) = (whole.width.0 as f32, whole.height.0 as f32);
                let (across, down) = (bounds.size.width.as_f32() / wide, bounds.size.height.as_f32() / high);
                let zoom = if fit == Fit::Fill { across.max(down) } else { across.min(down) };
                let drawn = size(px(wide * zoom), px(high * zoom));
                // The next pictures come in the size in which they are drawn.
                let pixels = |length: Pixels| (length.as_f32() * window.scale_factor()).ceil() as u32;
                caller.drawn_at(place, pixels(drawn.width), pixels(drawn.height));
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    if let Err(error) =
                        window.paint_dynamic_texture(Bounds::centered_at(bounds.center(), drawn), texture)
                    {
                        tracing::debug!(%error, "a picture is gone");
                    }
                });
            },
        );
        Some(view.absolute().inset_0())
    }
}
