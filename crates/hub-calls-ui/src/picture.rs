//! Moving pictures. Each goes straight to the graphics card, and drawing it again costs next to nothing.

use std::{cell::RefCell, rc::Rc, sync::Arc};

use gpui_kit::prelude::*;
use gpui_kit::{Bounds, ContentMask, Context, Entity, Pixels, Size, Window, canvas, px, size};
use hub_calls::{Caller, Image, Place};
use hub_ui::MovingPicture;

/// How a picture fits into a space of another shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// Fills it. What does not fit is cut off, which is right for faces.
    Fill,
    /// The same, but in a space of a very different shape not so much is cut off that a face loses its chin.
    Face,
    /// Everything can be seen, which is right for screens.
    Whole,
}

/// What comes from one place, in one window.
pub struct Moving {
    caller: Caller,
    place: Place,
    shown: Rc<RefCell<Shown>>,
}

impl Fit {
    /// How much larger or smaller a picture of `width` and `height` is drawn in this space.
    fn zoom(self, space: Size<Pixels>, width: f32, height: f32) -> f32 {
        let (across, down) = (space.width.as_f32() / width, space.height.as_f32() / height);
        let (fills, whole) = (across.max(down), across.min(down));
        match self {
            Self::Fill => fills,
            Self::Face => fills.min(whole * 1.4),
            Self::Whole => whole,
        }
    }
}

/// Where a picture with round corners is drawn. The next one may have another size, so this is not in its pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Frame {
    fit: Fit,
    space: Size<Pixels>,
    radius: Pixels,
}

impl Frame {
    fn cut(self, image: &Image) -> Cut {
        let zoom = self.fit.zoom(self.space, image.width as f32, image.height as f32);
        let [width, height, radius] = [self.space.width, self.space.height, self.radius].map(|it| it.as_f32() / zoom);
        Cut { width, height, radius }
    }
}

/// The picture that can be seen, on the graphics card.
#[derive(Default)]
struct Shown {
    picture: Option<MovingPicture>,
    /// As it came, with all its corners, to cut them once more in another space.
    whole: Option<Arc<Image>>,
    /// Where it was drawn last, if its corners are round.
    frame: Option<Frame>,
}

impl Shown {
    fn forget(&mut self) {
        (self.whole, self.picture) = (None, None);
    }

    /// Takes the next picture. Returns whether it is a new one for the window, which has to be painted.
    fn show(&mut self, image: Arc<Image>, window: &mut Window) -> gpui_kit::Result<bool> {
        let cut = self.frame.map(|frame| {
            let mut cut = Image::clone(&image);
            frame.cut(&cut).apply(&mut cut);
            cut
        });
        let data = cut.as_ref().map_or(&image.data, |image| &image.data);
        let (size, row) = ((image.width, image.height), image.width * 4);
        // The graphics card may have been reset, and then it takes a new one.
        let is_written = match &mut self.picture {
            Some(picture) if picture.size() == size => picture.write(data, row, window).is_ok(),
            _ => false,
        };
        if !is_written {
            self.picture = Some(MovingPicture::new(size, data, row, window)?);
        }
        self.whole = Some(image);
        Ok(!is_written)
    }

    /// Gets ready to be drawn here. A tile can change its size between two pictures, and then the corners of the one
    /// that is there have to be cut again. That takes a new one, because a change of the old one comes a frame late.
    fn fit(&mut self, frame: Option<Frame>, window: &mut Window) {
        if self.frame == frame {
            return;
        }
        self.frame = frame;
        let Some(whole) = self.whole.clone() else { return };
        let before = self.picture.take();
        if let Err(error) = self.show(whole, window) {
            tracing::debug!(%error, "the corners could not be cut again");
            self.picture = before;
        }
    }
}

/// The part of a picture that can be seen, in its own pixels, and how round the corners of that are.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Cut {
    width: f32,
    height: f32,
    radius: f32,
}

impl Cut {
    /// Makes the corners see-through. A window can only cut a picture straight.
    fn apply(self, image: &mut Image) {
        let (width, height) = (image.width as usize, image.height as usize);
        let left = ((width as f32 - self.width) / 2.).max(0.);
        let top = ((height as f32 - self.height) / 2.).max(0.);
        let radius = self.radius.min(width.min(height) as f32 / 2.);
        for y in top as usize..(top + radius).ceil() as usize {
            for x in left as usize..(left + radius).ceil() as usize {
                let away = (left + radius - x as f32 - 0.5).hypot(top + radius - y as f32 - 0.5) - radius;
                let inside = x as f32 + 0.5 > left + radius || y as f32 + 0.5 > top + radius;
                if inside || away < -0.5 {
                    continue;
                }
                let alpha = ((0.5 - away).clamp(0., 1.) * 255.) as u8;
                for (x, y) in [(x, y), (width - 1 - x, y), (x, height - 1 - y), (width - 1 - x, height - 1 - y)] {
                    image.data[(y * width + x) * 4 + 3] = alpha;
                }
            }
        }
    }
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
            Self { caller, place, shown: Rc::default() }
        })
    }

    fn forget(&mut self) {
        self.shown.borrow_mut().forget();
    }

    fn show(&mut self, picture: Option<Arc<Image>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picture) = picture else {
            self.forget();
            return cx.notify();
        };
        match self.shown.borrow_mut().show(picture, window) {
            Ok(true) => cx.notify(),
            Ok(false) => {}
            Err(error) => tracing::debug!(%error, "a picture could not be shown"),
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
        self.shown.borrow().picture.is_some()
    }

    /// Fills its parent. The corners can be round.
    pub fn view(&self, fit: Fit, radius: Pixels) -> Option<impl IntoElement + use<>> {
        if !self.is_there() {
            return None;
        }
        let (caller, place, shown) = (self.caller.clone(), self.place, self.shown.clone());
        let view = canvas(
            |_, _, _| {},
            move |bounds: Bounds<Pixels>, (), window, _| {
                let mut shown = shown.borrow_mut();
                shown.fit((radius > px(0.)).then_some(Frame { fit, space: bounds.size, radius }), window);
                let Some(picture) = &shown.picture else { return };
                let (wide, high) = picture.size();
                let (wide, high) = (wide as f32, high as f32);
                let zoom = fit.zoom(bounds.size, wide, high);
                let drawn = size(px(wide * zoom), px(high * zoom));
                // The next pictures come in the size in which they are drawn.
                let pixels = |length: Pixels| (length.as_f32() * window.scale_factor()).ceil() as u32;
                caller.drawn_at(place, pixels(drawn.width), pixels(drawn.height));
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    picture.paint(Bounds::centered_at(bounds.center(), drawn), window);
                });
            },
        );
        Some(view.absolute().inset_0())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_of_another_size_is_cut_at_the_same_place() {
        let frame = Frame { fit: Fit::Fill, space: size(px(200.), px(100.)), radius: px(10.) };
        for (width, height, zoom) in [(200, 100, 1.), (400, 200, 0.5), (100, 100, 2.)] {
            let cut = frame.cut(&Image { width, height, data: Vec::new() });
            assert_eq!(cut, Cut { width: 200. / zoom, height: 100. / zoom, radius: 10. / zoom });
        }
    }

    #[test]
    fn cuts_the_corners_and_nothing_else() {
        let (width, height) = (40, 30);
        let mut image = Image { width, height, data: vec![255; (width * height * 4) as usize] };
        // Two pixels on the left and on the right cannot be seen anyway.
        Cut { width: 36., height: 30., radius: 8. }.apply(&mut image);
        let alpha = |x: u32, y: u32| image.data[((y * width + x) * 4 + 3) as usize];
        assert_eq!([alpha(2, 0), alpha(37, 0), alpha(2, 29), alpha(37, 29)], [0; 4]);
        assert_eq!([alpha(20, 0), alpha(2, 15), alpha(20, 15), alpha(6, 6)], [255; 4]);
        let clear = image.data.iter().skip(3).step_by(4).filter(|alpha| **alpha < 128).count();
        let expected = 4. * 64. * (1. - std::f32::consts::FRAC_PI_4);
        assert!((clear as f32 - expected).abs() < 8., "{clear} and {expected}");
    }
}
