//! Turning, straightening and cropping a photo. It shows the photo as it was taken, and what will be left of it.

use std::{sync::Arc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Bounds, Context, CursorStyle, EventEmitter, FocusHandle, Hsla, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels, Point, RenderImage, Role, SharedString, Window,
    black, canvas, div, img, point, px, size, white,
};
use hub_app::{Account, failure, online};
use hub_client::{
    Error, Session,
    protocol::{Crop, Edit, Edited, File, MOST_TILT, PreviewSize},
};
use hub_ui::{ActiveStyle, Button, Icon, Kind, Segmented, StyledText, TitleBar, on_photo, page_bounds};
use image::DynamicImage;
use uuid::Uuid;

use crate::pictures::for_screen;

/// Below the photo, in pixels.
const CONTROLS: f32 = 128.;
/// The picture to work with is this large at most, so that it follows the hand.
const SIDE: u32 = 1280;
/// How wide the ruler for straightening is.
const RULER: f32 = 360.;
/// Less than that cannot be cropped by hand.
const LEAST: f32 = 0.05;
/// How far from the edge of the frame it can still be taken, in pixels.
const NEAR: f32 = 18.;

const SHAPES: [(&str, Option<f32>); 6] = [
    ("Free", None),
    // Whatever the photo has.
    ("As it is", Some(0.)),
    ("Square", Some(1.)),
    ("4:3", Some(4. / 3.)),
    ("3:2", Some(3. / 2.)),
    ("16:9", Some(16. / 9.)),
];

pub enum EditorEvent {
    /// The photo is different now, and these are its previews.
    Saved(Box<File>, [(PreviewSize, Arc<RenderImage>); 2]),
    Closed,
}

/// What somebody holds.
#[derive(Clone, Copy)]
enum Held {
    /// Sides of the frame: -1 for the left or the top one, 1 for the right or the bottom one. All of it if both are 0.
    Frame {
        x: i8,
        y: i8,
        from: Point<Pixels>,
        crop: Crop,
    },
    Ruler {
        from: Pixels,
        tilt: f32,
    },
}

pub struct Editor {
    photo: Uuid,
    /// How it is saved now.
    before: Option<Edit>,
    edit: Edit,
    /// Which of [`SHAPES`].
    shape: usize,
    taken: Option<Arc<DynamicImage>>,
    /// The photo turned and tilted, but whole, and for which turns and tilt that is.
    shown: Option<(Arc<RenderImage>, u8, f32)>,
    drawing: bool,
    held: Option<Held>,
    /// Where the photo is in the window.
    stage: Bounds<Pixels>,
    saving: bool,
    trouble: Option<SharedString>,
    focus: FocusHandle,
}

impl EventEmitter<EditorEvent> for Editor {}

impl Editor {
    pub fn new(photo: Uuid, edited: Option<Edited>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let session = Account::session(cx);
        let from = edited.map_or(photo, |edited| edited.from);
        let answer = online(cx, async move {
            let jpeg = session.preview(from, PreviewSize::Large).await?;
            let decoded = tokio::task::spawn_blocking(move || {
                let picture = image::load_from_memory(&jpeg).ok()?;
                Some(if picture.width().max(picture.height()) > SIDE { picture.thumbnail(SIDE, SIDE) } else { picture })
            });
            Ok::<_, Error>(decoded.await.ok().flatten())
        });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(Some(taken)) => this.taken = Some(Arc::new(taken)),
                    Ok(None) => this.trouble = Some("This photo cannot be edited".into()),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                this.draw(cx);
                cx.notify();
            })
        })
        .detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let before = edited.map(|edited| edited.edit);
        Self {
            photo,
            before,
            edit: before.unwrap_or_default(),
            shape: 0,
            taken: None,
            shown: None,
            drawing: false,
            held: None,
            stage: Bounds::default(),
            saving: false,
            trouble: None,
            focus,
        }
    }

    /// Turns and tilts the picture in the background. While that goes on, only the latest wish is remembered.
    fn draw(&mut self, cx: &mut Context<Self>) {
        let (turns, tilt) = (self.edit.turns, self.edit.tilt);
        let Some(taken) = self.taken.clone() else { return };
        if self.drawing || self.shown.as_ref().is_some_and(|(_, t, d)| (*t, *d) == (turns, tilt)) {
            return;
        }
        self.drawing = true;
        let made = cx.background_executor().spawn(async move {
            let edit = Edit { turns, tilt, crop: Crop::default() };
            for_screen(hub_media::apply(&taken, &edit).into_rgba8())
        });
        cx.spawn(async move |this, cx| {
            let made = made.await;
            this.update(cx, |this, cx| {
                this.drawing = false;
                if let Some((old, ..)) = this.shown.replace((made, turns, tilt)) {
                    cx.drop_image(old, None);
                }
                this.draw(cx);
                cx.notify();
            })
        })
        .detach();
    }

    /// Width by height of the whole photo after the quarters.
    fn aspect(&self) -> f32 {
        let aspect = self.taken.as_ref().map_or(1.5, |taken| taken.width() as f32 / taken.height().max(1) as f32);
        if self.edit.turns.is_multiple_of(2) { aspect } else { 1. / aspect }
    }

    /// The shape that the frame has to keep, as its width by its height in shares of the photo.
    fn kept_shape(&self) -> Option<f32> {
        let aspect = self.aspect();
        let wanted = match SHAPES[self.shape].1? {
            0. => aspect,
            // They lie or stand like the photo.
            shape if aspect < 1. => 1. / shape,
            shape => shape,
        };
        Some(wanted / aspect)
    }

    fn turn(&mut self, cx: &mut Context<Self>) {
        self.edit.turns = (self.edit.turns + 1) % 4;
        let Crop { x, y, width, height } = self.edit.crop;
        self.edit.crop = Crop { x: (1. - y - height).max(0.), y: x, width: height, height: width };
        // What was tilted stays as straight as it was.
        self.draw(cx);
        cx.notify();
    }

    fn tilt(&mut self, tilt: f32, cx: &mut Context<Self>) {
        // Tenths of a degree are as much as anybody can see, and straight is easy to find.
        let tilt = (tilt.clamp(-MOST_TILT, MOST_TILT) * 10.).round() / 10.;
        self.edit.tilt = if tilt.abs() < 0.35 { 0. } else { tilt };
        self.draw(cx);
        cx.notify();
    }

    fn choose_shape(&mut self, shape: usize, cx: &mut Context<Self>) {
        self.shape = shape;
        if let Some(kept) = self.kept_shape() {
            // As much as possible around the same middle.
            let old = self.edit.crop;
            let (width, height) = if kept > 1. { (1., 1. / kept) } else { (kept, 1.) };
            let share = (old.width / width).max(old.height / height).min(1.);
            let (width, height) = (width * share, height * share);
            let x = (old.x + (old.width - width) / 2.).clamp(0., 1. - width);
            let y = (old.y + (old.height - height) / 2.).clamp(0., 1. - height);
            self.edit.crop = Crop { x, y, width, height };
        }
        cx.notify();
    }

    /// Takes the frame where the pointer is: at a corner, a side, or in the middle.
    fn grip(&self, at: Point<Pixels>) -> Option<(i8, i8)> {
        let frame = self.frame();
        let near = Bounds::new(
            frame.origin - point(px(NEAR), px(NEAR)),
            size(frame.size.width + px(2. * NEAR), frame.size.height + px(2. * NEAR)),
        );
        if !near.contains(&at) {
            return None;
        }
        let side = |at: Pixels, from: Pixels, to: Pixels| {
            // A small frame can be taken in the middle too.
            let reach = px(NEAR).min((to - from) / 4.);
            if at < from + reach {
                -1
            } else if at > to - reach {
                1
            } else {
                0
            }
        };
        Some((side(at.x, frame.left(), frame.right()), side(at.y, frame.top(), frame.bottom())))
    }

    /// Where the frame is in the window.
    fn frame(&self) -> Bounds<Pixels> {
        let (stage, crop) = (self.stage, self.edit.crop);
        Bounds::new(
            stage.origin + point(stage.size.width * crop.x, stage.size.height * crop.y),
            size(stage.size.width * crop.width, stage.size.height * crop.height),
        )
    }

    fn drag(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        match self.held {
            Some(Held::Frame { x, y, from, crop }) => {
                let by = at - from;
                let by = (by.x / self.stage.size.width, by.y / self.stage.size.height);
                self.edit.crop = dragged(crop, (x, y), by, self.kept_shape());
            }
            // The ruler moves under the mark, as if one took hold of it.
            Some(Held::Ruler { from, tilt }) => {
                self.tilt(tilt - (at.x - from).as_f32() / RULER * 2. * RULER_SHOWS, cx);
            }
            None => return,
        }
        cx.notify();
    }

    fn save(&mut self, edit: Edit, cx: &mut Context<Self>) {
        if self.saving || self.taken.is_none() {
            return;
        }
        if edit == self.before.unwrap_or_default() {
            cx.emit(EditorEvent::Closed);
            return;
        }
        self.saving = true;
        self.trouble = None;
        let (session, photo) = (Account::session(cx), self.photo);
        let answer = online(cx, async move {
            let file = session.edit_photo(photo, &edit).await?;
            let (large, small) =
                tokio::try_join!(now(&session, photo, PreviewSize::Large), now(&session, photo, PreviewSize::Small))?;
            Ok::<_, Error>((file, [(PreviewSize::Large, large), (PreviewSize::Small, small)]))
        });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.saving = false;
                match answer {
                    Ok((file, previews)) => cx.emit(EditorEvent::Saved(Box::new(file), previews)),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        // Nothing of it is for the photo behind.
        cx.stop_propagation();
        let step = if event.keystroke.modifiers.shift { 2. } else { 0.5 };
        match event.keystroke.key.as_str() {
            "escape" => cx.emit(EditorEvent::Closed),
            "enter" => self.save(self.edit, cx),
            "r" => self.turn(cx),
            "left" => self.tilt(self.edit.tilt - step, cx),
            "right" => self.tilt(self.edit.tilt + step, cx),
            "0" => self.tilt(0., cx),
            _ => {}
        }
    }

    /// The part that stays, with everything around it in the dark.
    fn framed(&self, width: Pixels, height: Pixels) -> AnyElement {
        let crop = self.edit.crop;
        let (left, top) = (width * crop.x, height * crop.y);
        let (right, bottom) = (width * (1. - crop.x - crop.width), height * (1. - crop.y - crop.height));
        let shade = || div().absolute().bg(black().opacity(0.62));
        let line = || div().absolute().bg(white().opacity(if self.held.is_some() { 0.5 } else { 0.22 }));
        let third = |n: f32| gpui_kit::relative(n / 3.);
        // Two short strokes at each corner show that it can be taken there.
        let corner = |is_right: bool, is_low: bool| {
            let stroke = |long: bool| {
                let stroke = div().absolute().bg(white());
                let stroke = if long { stroke.w(px(22.)).h(px(3.)) } else { stroke.w(px(3.)).h(px(22.)) };
                let stroke = if is_right { stroke.right(px(-3.)) } else { stroke.left(px(-3.)) };
                if is_low { stroke.bottom(px(-3.)) } else { stroke.top(px(-3.)) }
            };
            [stroke(true), stroke(false)]
        };
        div()
            .absolute()
            .inset_0()
            .child(shade().top_0().left_0().right_0().h(top))
            .child(shade().bottom_0().left_0().right_0().h(bottom))
            .child(shade().top(top).bottom(bottom).left_0().w(left))
            .child(shade().top(top).bottom(bottom).right_0().w(right))
            .child(
                div()
                    .absolute()
                    .top(top)
                    .bottom(bottom)
                    .left(left)
                    .right(right)
                    .border_1()
                    .border_color(white().opacity(0.85))
                    .children([1., 2.].map(|n| line().top_0().bottom_0().w(px(1.)).left(third(n))))
                    .children([1., 2.].map(|n| line().left_0().right_0().h(px(1.)).top(third(n))))
                    .children(
                        [(false, false), (true, false), (false, true), (true, true)]
                            .map(|(x, y)| div().absolute().inset_0().children(corner(x, y))),
                    ),
            )
            .into_any_element()
    }

    /// A piece of a ruler that shows by how many degrees the photo is tilted.
    fn ruler(&self, cx: &mut Context<Self>) -> AnyElement {
        let tilt = self.edit.tilt;
        let marks = (-(MOST_TILT as i32)..=MOST_TILT as i32).filter_map(|degree| {
            let from_middle = (degree as f32 - tilt) / RULER_SHOWS;
            (from_middle.abs() < 1.).then(|| {
                let is_long = degree % 5 == 0;
                let height = if degree == 0 {
                    18.
                } else if is_long {
                    12.
                } else {
                    7.
                };
                let clear = (1. - from_middle.abs()).powf(0.6) * if is_long { 0.9 } else { 0.5 };
                div()
                    .absolute()
                    .left(px(RULER / 2. * (1. + from_middle)))
                    .bottom(px(4.))
                    .w(px(1.))
                    .h(px(height))
                    .bg(Hsla { a: clear, ..white() })
            })
        });
        div()
            .id("ruler")
            .role(Role::Slider)
            .aria_label("Put it straight, with the arrow keys too")
            .relative()
            .w(px(RULER))
            .h(px(44.))
            .cursor(CursorStyle::ResizeLeftRight)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    if event.click_count == 2 {
                        this.tilt(0., cx);
                    } else {
                        this.held = Some(Held::Ruler { from: event.position.x, tilt: this.edit.tilt });
                    }
                    cx.stop_propagation();
                }),
            )
            .children(marks)
            .child(
                div()
                    .absolute()
                    .left(px(RULER / 2. - 0.5))
                    .bottom(px(0.))
                    .w(px(2.))
                    .h(px(24.))
                    .rounded_full()
                    .bg(white()),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .text_size(px(12.))
                    .line_height(px(14.))
                    .text_color(white().opacity(0.86))
                    .child(if tilt == 0. { "0°".to_owned() } else { format!("{tilt:+.1}°") }),
            )
            .into_any_element()
    }

    fn controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let this = cx.weak_entity();
        let shapes = SHAPES.iter().map(|(name, _)| SharedString::from(*name)).collect();
        let shapes = Segmented::of("shapes", shapes, self.shape, move |shape, _, cx| {
            let _ = this.update(cx, |this, cx| this.choose_shape(shape, cx));
        });
        let edit = self.edit;
        let row = || div().flex().items_center().justify_center().gap(px(12.));
        let content = div()
            .flex()
            .flex_col()
            .items_center()
            .justify_end()
            .size_full()
            .gap(px(12.))
            .pb(px(16.))
            .children(
                self.trouble
                    .clone()
                    .map(|words| div().text_body(&style).text_color(style.colors.critical).child(words)),
            )
            .child(self.ruler(cx))
            .child(
                row()
                    .child(
                        Button::new("turn", "Turn")
                            .icon(Icon::Named("rotate"))
                            .kind(Kind::Subtle)
                            .on_click(cx.listener(|this, _, _, cx| this.turn(cx))),
                    )
                    .child(shapes)
                    // For what was saved before, this is the way back. Nothing happens before somebody saves it.
                    // It always has its place, so that the others stay where they are.
                    .child(div().when(self.edit.is_nothing(), |this| this.invisible()).child(
                        Button::new("as-taken", "As it was taken").icon(Icon::Undo).kind(Kind::Subtle).on_click(
                            cx.listener(|this, _, _, cx| {
                                (this.edit, this.shape) = (Edit::default(), 0);
                                this.draw(cx);
                                cx.notify();
                            }),
                        ),
                    ))
                    .child(div().w(px(12.)))
                    .child(
                        Button::new("leave", "Cancel")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(EditorEvent::Closed))),
                    )
                    .child(
                        Button::new("keep", "Save")
                            .kind(Kind::Primary)
                            .busy(self.saving)
                            .on_click(cx.listener(move |this, _, _, cx| this.save(edit, cx))),
                    ),
            );
        on_photo(content).into_any_element()
    }
}

/// So many degrees are to be seen on each side of the mark.
const RULER_SHOWS: f32 = 20.;

/// The preview as it is now, which may take a moment to be there.
async fn now(session: &Session, photo: Uuid, size: PreviewSize) -> Result<Arc<RenderImage>, Error> {
    let mut tries = 0;
    let jpeg = loop {
        match session.preview(photo, size).await {
            Err(_) if tries < 20 => {
                tries += 1;
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            answer => break answer?,
        }
    };
    let decoded = tokio::task::spawn_blocking(move || {
        image::load_from_memory(&jpeg)
            .map(|picture| for_screen(picture.into_rgba8()))
            .unwrap_or_else(|_| for_screen(image::RgbaImage::new(1, 1)))
    });
    Ok(decoded.await.expect("decoding does not panic"))
}

/// The frame after somebody pulled at one of its sides or corners. `shape` is its width by its height if it keeps that.
fn dragged(crop: Crop, (x, y): (i8, i8), by: (f32, f32), shape: Option<f32>) -> Crop {
    let Crop { x: left, y: top, width, height } = crop;
    if (x, y) == (0, 0) {
        return Crop { x: (left + by.0).clamp(0., 1. - width), y: (top + by.1).clamp(0., 1. - height), ..crop };
    }
    // How large it wants to be, and how large it can be with the other side where it is.
    let wish = |side: i8, by: f32, size: f32| size + by * f32::from(side);
    let most = |side: i8, from: f32, size: f32| match side {
        -1 => from + size,
        1 => 1. - from,
        // It grows on both sides.
        _ => 2. * (from + size / 2.).min(1. - from - size / 2.),
    };
    let (most_wide, most_high) = (most(x, left, width), most(y, top, height));
    let (mut wide, mut high) = (wish(x, by.0, width), wish(y, by.1, height));
    match shape {
        Some(shape) => {
            // The side that moved decides, and at a corner the one that moved further.
            let by_height = x == 0 || (y != 0 && (high / height - 1.).abs() > (wide / width - 1.).abs());
            let wanted = if by_height { high * shape } else { wide };
            let least = LEAST.max(LEAST * shape);
            let most = most_wide.min(most_high * shape);
            wide = wanted.clamp(least.min(most), most);
            high = wide / shape;
        }
        None => {
            wide = if x == 0 { width } else { wide.clamp(LEAST.min(most_wide), most_wide) };
            high = if y == 0 { height } else { high.clamp(LEAST.min(most_high), most_high) };
        }
    }
    let place = |side: i8, from: f32, before: f32, after: f32| match side {
        -1 => from + before - after,
        1 => from,
        _ => from + (before - after) / 2.,
    };
    Crop { x: place(x, left, width, wide).max(0.), y: place(y, top, height, high).max(0.), width: wide, height: high }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let top = cx.style().metrics.title_bar_height;
        let this = cx.entity();
        // The photo gets as much of the room as its shape allows.
        let aspect = self.aspect();
        let shown = self.shown.as_ref().map(|(shown, ..)| shown.clone());
        let whole = page_bounds(window, cx);
        let whole = if window.is_fullscreen() { window.viewport_size() } else { whole.size };
        let room = size(whole.width - px(96.), whole.height - top - px(CONTROLS + 40.));
        let scale = (room.width.as_f32() / aspect).min(room.height.as_f32()).max(1.);
        let (width, height) = (px(scale * aspect), px(scale));
        let left = (whole.width - width) / 2.;
        let above = top + px(8.) + (room.height - height) / 2.;

        let cursor = match self.held {
            Some(Held::Ruler { .. }) => CursorStyle::ResizeLeftRight,
            Some(Held::Frame { x, y, .. }) => cursor((x, y)),
            None => self.grip(window.mouse_position()).map_or(CursorStyle::Arrow, cursor),
        };
        let follow = canvas(
            {
                let this = this.clone();
                move |bounds, _, cx| this.update(cx, |this, _| this.stage = bounds)
            },
            move |_, (), window, _| {
                // Also when the pointer leaves the photo.
                let moves = this.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase.capture() {
                        moves.update(cx, |this, cx| {
                            if this.held.is_some() && !event.dragging() {
                                this.held = None;
                            }
                            this.drag(event.position, cx);
                            // For the shape of the pointer.
                            cx.notify();
                        });
                    }
                });
                let lets_go = this.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                    lets_go.update(cx, |this, cx| {
                        if this.held.take().is_some() {
                            cx.notify();
                        }
                    });
                });
            },
        );
        div()
            .id("editor")
            .occlude()
            .absolute()
            .inset_0()
            .bg(gpui_kit::hsla(0., 0., 0.05, 1.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .cursor(cursor)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    if let Some((x, y)) = this.grip(event.position) {
                        this.held = Some(Held::Frame { x, y, from: event.position, crop: this.edit.crop });
                        cx.notify();
                    }
                }),
            )
            .child(
                div()
                    .absolute()
                    .left(left)
                    .top(above)
                    .w(width)
                    .h(height)
                    .child(follow.absolute().size_full())
                    .when_some(shown, |this, shown| {
                        this.child(img(shown).absolute().size_full().object_fit(ObjectFit::Fill))
                            .child(self.framed(width, height))
                    }),
            )
            // The window can still be moved and closed.
            .child(div().absolute().top_0().left_0().right_0().child(TitleBar::new().in_the_dark()))
            .child(div().absolute().left_0().right_0().bottom_0().h(px(CONTROLS)).child(self.controls(cx)))
    }
}

fn cursor((x, y): (i8, i8)) -> CursorStyle {
    match (x, y) {
        (0, 0) => CursorStyle::OpenHand,
        (_, 0) => CursorStyle::ResizeLeftRight,
        (0, _) => CursorStyle::ResizeUpDown,
        _ if x == y => CursorStyle::ResizeUpLeftDownRight,
        _ => CursorStyle::ResizeUpRightDownLeft,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_stay_inside_and_keep_their_shape() {
        let crop = Crop { x: 0.2, y: 0.2, width: 0.4, height: 0.4 };
        for side in [(-1, -1), (0, -1), (1, 0), (1, 1), (-1, 1), (0, 0)] {
            for by in [(0.9, 0.9), (-0.9, 0.3), (0.05, -0.02), (-2., -2.)] {
                for shape in [None, Some(1.), Some(1.5), Some(0.4)] {
                    let start = shape.map_or(crop, |shape: f32| Crop {
                        height: 0.4 / shape.max(1.),
                        width: 0.4 * shape.min(1.),
                        ..crop
                    });
                    let new = dragged(start, side, by, shape);
                    let inside =
                        new.x >= 0. && new.y >= 0. && new.x + new.width <= 1.0001 && new.y + new.height <= 1.0001;
                    assert!(inside && new.width > 0.01 && new.height > 0.01, "{side:?} {by:?} {shape:?}: {new:?}");
                    if let Some(shape) = shape {
                        assert!(
                            (new.width / new.height / shape - 1.).abs() < 0.001,
                            "{side:?} {by:?} {shape}: {new:?}"
                        );
                    }
                }
            }
        }
    }
}
