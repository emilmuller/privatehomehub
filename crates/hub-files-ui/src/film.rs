//! A video that plays where its first picture was, with what one needs to stop it or to look for a moment in it.

use std::{cell::Cell, io, ops::Range, rc::Rc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Context, DevicePixels, DynamicTexture, Entity, EventEmitter, Hsla, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Role, SharedString, Size, Task, Window, black, canvas,
    div, point, px, white,
};
use hub_app::{Account, runtime};
use hub_client::{Session, protocol::File};
use hub_player::{Image, Player, Source, Status};
use hub_ui::{ActiveStyle, Icon, StyledText, on_photo, progress_ring_on};
use keepawake::KeepAwake;
use tokio::runtime::Handle;
use uuid::Uuid;

use crate::{files::habits::Habits, motion::Glide};

/// How long the pointer rests before only the video is there.
const PATIENCE: Duration = Duration::from_millis(2200);
/// How often the clock and the line below the video move.
const BEAT: Duration = Duration::from_millis(40);
/// How far one key press goes, in seconds.
pub const STEP: f64 = 10.;
const BAR: f32 = 44.;
const LINE: f32 = 4.;
const KNOB: f32 = 12.;
const LOUDNESS: f32 = 64.;

pub enum FilmEvent {
    /// Somebody would rather have another program play it.
    Elsewhere,
}

impl EventEmitter<FilmEvent> for Film {}

/// A file at the hub.
struct AtTheHub {
    session: Session,
    online: Handle,
    file: Uuid,
    size: u64,
}

impl Source for AtTheHub {
    fn size(&self) -> u64 {
        self.size
    }

    fn read(&self, range: Range<u64>) -> io::Result<Vec<u8>> {
        let read = self.online.block_on(self.session.content(self.file, range));
        read.map(|bytes| bytes.to_vec()).map_err(io::Error::other)
    }
}

/// What the pointer holds.
#[derive(Clone, Copy, PartialEq)]
enum Held {
    /// Whether it played before somebody took the line.
    Place(bool),
    Loudness,
}

pub struct Film {
    pub file: Uuid,
    player: Player,
    status: Status,
    texture: Option<(DynamicTexture, Size<DevicePixels>)>,
    habits: Entity<Habits>,
    held: Option<Held>,
    /// Where the lines are in the window.
    line: Rc<Cell<Bounds<Pixels>>>,
    loudness: Rc<Cell<Bounds<Pixels>>>,
    tools: Glide,
    pointer: Option<Point<Pixels>>,
    resting: Option<Task<()>>,
    /// The screen stays on while it plays.
    awake: Option<KeepAwake>,
    _follow: [Task<()>; 2],
}

impl Film {
    /// Plays a video. `most` is about how many pixels its longer side has on the screen.
    pub fn new(file: &File, most: u32, window: &Window, cx: &mut Context<Self>) -> Self {
        let source = AtTheHub { session: Account::session(cx), online: runtime(cx), file: file.id, size: file.size };
        let player = Player::open(source, most);
        let habits = Habits::of(cx);
        player.set_loudness(heard(habits.read(cx)));
        player.play();
        let mut images = player.images();
        let pictures = cx.spawn_in(window, async move |this, cx| {
            while images.changed().await.is_ok() {
                let Some(image) = images.borrow_and_update().clone() else { continue };
                if this.update_in(cx, |this, window, cx| this.show(&image, window, cx)).is_err() {
                    return;
                }
            }
        });
        let clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(BEAT).await;
                if this.update(cx, Self::look).is_err() {
                    return;
                }
            }
        });
        cx.on_release(|this: &mut Self, _| this.forget()).detach();
        let mut this = Self {
            file: file.id,
            status: player.status(),
            player,
            texture: None,
            habits,
            held: None,
            line: Rc::default(),
            loudness: Rc::default(),
            tools: Glide::still(1.),
            pointer: None,
            resting: None,
            awake: None,
            _follow: [pictures, clock],
        };
        this.rest(cx);
        this
    }

    fn forget(&mut self) {
        if let Some((texture, _)) = self.texture.take() {
            texture.remove();
        }
    }

    fn show(&mut self, image: &Image, window: &mut Window, cx: &mut Context<Self>) {
        let size = Size { width: DevicePixels(image.width as i32), height: DevicePixels(image.height as i32) };
        let row = image.width * 4;
        let shown = match self.texture {
            Some((texture, before)) if before == size => {
                let whole = Bounds { origin: Point::default(), size };
                window.update_dynamic_texture(texture, whole, &image.data, row)
            }
            _ => window.create_dynamic_texture(size, &image.data, row).map(|texture| {
                self.forget();
                self.texture = Some((texture, size));
                cx.notify();
            }),
        };
        if let Err(error) = shown {
            tracing::debug!(%error, "a picture could not be shown");
        }
    }

    /// Sees how far it is.
    fn look(&mut self, cx: &mut Context<Self>) {
        let status = self.player.status();
        if status == self.status {
            return;
        }
        let before = std::mem::replace(&mut self.status, status);
        let runs = self.runs();
        if runs != self.awake.is_some() {
            // Without it, the screen goes dark after a while, as always.
            self.awake = runs.then(|| keep_awake().ok()).flatten();
        }
        if (before.playing, before.refused) != (self.status.playing, self.status.refused) {
            self.wake(cx);
        }
        // Nobody sees the clock while the buttons are away.
        if self.tools.target() > 0. || before.waiting != self.status.waiting {
            cx.notify();
        }
    }

    pub fn runs(&self) -> bool {
        self.status.playing && !self.status.refused
    }

    /// It cannot be played here.
    pub fn is_refused(&self) -> bool {
        self.status.refused
    }

    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.status.playing {
            self.player.pause()
        } else {
            self.player.play()
        }
        self.look(cx);
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.player.pause();
        self.look(cx);
    }

    /// Goes that many seconds on, or back.
    pub fn go_by(&mut self, seconds: f64, cx: &mut Context<Self>) {
        let status = self.player.status();
        self.player.go_to((status.at + seconds).clamp(0., status.seconds));
        self.wake(cx);
        self.look(cx);
    }

    pub fn mute(&mut self, cx: &mut Context<Self>) {
        self.habits.update(cx, |habits, cx| {
            let (loudness, muted) = habits.loudness();
            // There must be something to hear afterwards.
            habits.set_loudness(if loudness < 0.05 { 0.5 } else { loudness }, !muted && loudness >= 0.05, cx);
        });
        self.follow_loudness(cx);
    }

    pub fn louder(&mut self, by: f32, cx: &mut Context<Self>) {
        self.set_loudness(self.habits.read(cx).loudness().0 + by, cx);
    }

    fn set_loudness(&mut self, loudness: f32, cx: &mut Context<Self>) {
        self.habits.update(cx, |habits, cx| habits.set_loudness(loudness.clamp(0., 1.), false, cx));
        self.follow_loudness(cx);
    }

    fn follow_loudness(&mut self, cx: &mut Context<Self>) {
        self.player.set_loudness(heard(self.habits.read(cx)));
        self.wake(cx);
        cx.notify();
    }

    /// The buttons are there again for a while.
    pub fn wake(&mut self, cx: &mut Context<Self>) {
        if self.tools.target() < 1. {
            self.tools.send(1., 160, cx);
            cx.notify();
        }
        self.rest(cx);
    }

    /// The pointer is somewhere. Systems also say so when something else moved below it.
    pub fn point(&mut self, pointer: Point<Pixels>, cx: &mut Context<Self>) {
        if self.pointer.replace(pointer) != Some(pointer) {
            self.wake(cx);
        }
    }

    fn rest(&mut self, cx: &mut Context<Self>) {
        self.resting = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PATIENCE).await;
            let _ = this.update(cx, |this, cx| {
                if this.runs() && !this.status.waiting && this.held.is_none() {
                    this.tools.send(0., 420, cx);
                    cx.notify();
                }
            });
        }));
    }

    /// Follows the pointer that holds something.
    fn drag(&mut self, pointer: Point<Pixels>, cx: &mut Context<Self>) {
        let share = |line: Bounds<Pixels>| {
            ((pointer.x - line.origin.x).as_f32() / line.size.width.as_f32().max(1.)).clamp(0., 1.)
        };
        match self.held {
            Some(Held::Place(_)) => {
                // Not quite to the end, or there would be nothing left to see.
                let end = (self.status.seconds - 0.05).max(0.);
                self.player.go_to((f64::from(share(self.line.get())) * self.status.seconds).min(end));
                self.look(cx);
            }
            Some(Held::Loudness) => self.set_loudness(share(self.loudness.get()), cx),
            None => {}
        }
    }

    fn take(&mut self, held: Held, pointer: Point<Pixels>, cx: &mut Context<Self>) {
        self.held = Some(held);
        if let Held::Place(true) = held {
            self.player.pause();
        }
        self.drag(pointer, cx);
        cx.notify();
    }

    fn let_go(&mut self, cx: &mut Context<Self>) {
        if let Some(Held::Place(true)) = self.held.take() {
            self.player.play();
        }
        self.wake(cx);
        cx.notify();
    }

    fn button(
        id: &'static str,
        icon: &'static str,
        name: &'static str,
        cx: &mut Context<Self>,
        does: fn(&mut Self, &mut Context<Self>),
    ) -> AnyElement {
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(name)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(32.))
            .rounded(px(7.))
            .hover(|this| this.bg(clear(0.14)))
            .active(|this| this.bg(clear(0.2)))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                does(this, cx);
            }))
            .child(Icon::Named(icon).size(px(16.)).plain().text_color(white()))
            .into_any_element()
    }

    /// A line with a knob on it. `known` is a paler part, such as what is loaded.
    fn line(
        &self,
        (id, name): (&'static str, &'static str),
        (share, known): (f32, f32),
        place: &Rc<Cell<Bounds<Pixels>>>,
        held: fn(&Self) -> Held,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let place = place.clone();
        let is_held = self.held.is_some_and(|it| std::mem::discriminant(&it) == std::mem::discriminant(&held(self)));
        let part = |share: f32, color: Hsla| {
            div().absolute().left_0().top_0().h_full().w(gpui_kit::relative(share)).rounded_full().bg(color)
        };
        div()
            .id(id)
            .group(id)
            .role(Role::Slider)
            .aria_label(name)
            .relative()
            .flex()
            .items_center()
            .h(px(32.))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.take(held(this), event.position, cx);
                }),
            )
            .child(canvas(move |bounds, _, _| place.set(bounds), |_, (), _, _| {}).absolute().size_full())
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(LINE))
                    .rounded_full()
                    .bg(clear(0.22))
                    .child(part(known, clear(0.24)))
                    .child(part(share, white()))
                    .child(
                        div()
                            .absolute()
                            .left(gpui_kit::relative(share))
                            .ml(px(-KNOB / 2.))
                            .top(px((LINE - KNOB) / 2.))
                            .size(px(KNOB))
                            .rounded_full()
                            .bg(white())
                            .opacity(f32::from(is_held))
                            .group_hover(id, |this| this.opacity(1.)),
                    ),
            )
    }

    /// Where it is, how loud it is, and what one can do about that.
    pub fn bar(&self, width: Pixels, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let shown = self.tools.at(window, cx);
        if shown < 0.02 {
            return div().into_any_element();
        }
        let style = cx.style();
        let status = &self.status;
        let share = |at: f64| if status.seconds > 0. { (at / status.seconds).clamp(0., 1.) as f32 } else { 0. };
        let (icon, name) = match status {
            Status { playing: true, .. } => ("pause", "Pause"),
            Status { ended: true, .. } => ("play", "Play again"),
            _ => ("play", "Play"),
        };
        // It keeps its place while somebody holds the line.
        let (icon, name) = if self.held == Some(Held::Place(true)) { ("pause", "Pause") } else { (icon, name) };
        let (loudness, muted) = self.habits.read(cx).loudness();
        let loudness = if muted { 0. } else { loudness };
        // As wide as the longest one, so that nothing moves while it counts.
        let digits = clock(status.seconds, status.seconds).len() as f32;
        let time = |at: f64, seconds: f64| {
            div()
                .flex_none()
                .w(px(digits * 7.5))
                .text_caption(&style)
                .text_color(clear(0.86))
                .whitespace_nowrap()
                .child(clock(at, seconds))
        };
        let place = |this: &Self| Held::Place(this.status.playing);
        let speaker = if loudness > 0. { ("volume", "Mute") } else { ("mute", "Sound on") };
        let line =
            self.line(("line", "Place in the video"), (share(status.at), share(status.loaded)), &self.line, place, cx);
        let loud = self.line(("loudness", "Loudness"), (loudness, 0.), &self.loudness, |_| Held::Loudness, cx);
        let bar = div()
            .occlude()
            .flex()
            .items_center()
            .gap(px(8.))
            .w(width)
            .h(px(BAR))
            .px(px(6.))
            .rounded(px(12.))
            .bg(Hsla { a: 0.62, ..black() })
            .border_1()
            .border_color(clear(0.1))
            .child(Self::button("toggle", icon, name, cx, Self::toggle))
            .child(time(status.at, status.seconds).text_right())
            .child(line.flex_1().mx(px(4.)))
            .child(time(status.seconds, status.seconds))
            .child(Self::button("mute", speaker.0, speaker.1, cx, Self::mute))
            .when(width > px(420.), |this| this.child(loud.flex_none().w(px(LOUDNESS)).mr(px(4.))))
            .child(Self::button("elsewhere", "apart", "Open in another player", cx, |this, cx| {
                this.stop(cx);
                cx.emit(FilmEvent::Elsewhere);
            }));
        div().opacity(shown).child(on_photo(bar)).children(self.follow_pointer(cx)).into_any_element()
    }

    /// While somebody holds something, the pointer may leave it.
    fn follow_pointer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.held?;
        let this = cx.entity();
        let hear = move |_, (), window: &mut Window, _: &mut App| {
            let there = this.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase.capture() {
                    there.update(cx, |this, cx| {
                        // It was let go outside of the window.
                        if event.dragging() { this.drag(event.position, cx) } else { this.let_go(cx) }
                    });
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase.capture() {
                    this.update(cx, |this, cx| this.let_go(cx));
                }
            });
        };
        Some(canvas(|_, _, _| {}, hear).absolute().size_0().into_any_element())
    }

    /// The picture, which fills its parent.
    pub fn picture(&self) -> Option<AnyElement> {
        let (texture, _) = self.texture?;
        let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
            if let Err(error) = window.paint_dynamic_texture(bounds, texture) {
                tracing::debug!(%error, "a picture is gone");
            }
        };
        Some(canvas(|_, _, _| {}, paint).absolute().inset_0().into_any_element())
    }

    /// What it is waiting for, if that takes a moment.
    pub fn waits(&self) -> Option<AnyElement> {
        let status = &self.status;
        let words = status.trouble.is_some().then(|| SharedString::from("The hub does not answer. Trying again."));
        (status.waiting && self.held.is_none()).then(|| {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(14.))
                .child(progress_ring_on("film", px(38.), white()))
                .children(words.map(|words| div().text_color(white()).child(words)))
                .into_any_element()
        })
    }
}

impl Drop for Film {
    fn drop(&mut self) {
        self.player.pause();
    }
}

fn keep_awake() -> Result<KeepAwake, keepawake::Error> {
    keepawake::Builder::default()
        .display(true)
        .reason("A video plays")
        .app_name("Home Hub")
        .app_reverse_domain("com.privatehomehub.desktop")
        .create()
}

fn heard(habits: &Habits) -> f32 {
    let (loudness, muted) = habits.loudness();
    // Ears hear half as loud where there is much less than half.
    if muted { 0. } else { loudness * loudness }
}

fn clear(opacity: f32) -> Hsla {
    Hsla { a: opacity, ..white() }
}

/// A moment the way people write it, as long as the last one of the video.
fn clock(at: f64, seconds: f64) -> String {
    let at = at as u64;
    let (hours, minutes, rest) = (at / 3600, at / 60 % 60, at % 60);
    match seconds as u64 {
        0..3600 => format!("{minutes}:{rest:02}"),
        _ => format!("{hours}:{minutes:02}:{rest:02}"),
    }
}

/// Where the bar goes over a video at `place`.
pub fn place_of_bar(place: Bounds<Pixels>, room: Bounds<Pixels>) -> (Point<Pixels>, Pixels) {
    let width = (place.size.width - px(32.)).min(px(720.)).max(px(300.)).min(room.size.width);
    let bottom = (place.origin.y + place.size.height).min(room.origin.y + room.size.height);
    (point(room.center().x - width / 2., bottom - px(BAR + 16.)), width)
}

#[cfg(test)]
mod tests {
    use super::clock;

    #[test]
    fn moments_as_people_write_them() {
        assert_eq!(clock(7.9, 65.), "0:07");
        assert_eq!(clock(65., 65.), "1:05");
        assert_eq!(clock(65., 3700.), "0:01:05");
    }
}
