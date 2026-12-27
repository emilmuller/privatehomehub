use gpui_kit::{App, Bounds, CursorStyle, Pixels, Point, ScrollEvent, Size, Window, point, px, size};
use hub_ui::motion::{Moving, USUAL};

/// So many times as large as it is when all of it is shown.
pub const NEAREST: f32 = 6.;

/// How close somebody looks at something, and which part of it they see.
pub struct Zoom {
    share: Moving,
    /// How far it is moved, while it is larger than its room.
    moved: Point<Pixels>,
    held: Option<Point<Pixels>>,
}

impl Default for Zoom {
    fn default() -> Self {
        Self { share: Moving::at_rest(1.), moved: Point::default(), held: None }
    }
}

impl Zoom {
    /// Whether it is larger than its room, or is about to be.
    pub fn is_near(&self) -> bool {
        self.share.target() > 1.
    }

    /// Zooms so that what is under the pointer stays there. `at` counts from the middle of its room.
    pub fn by(&mut self, by: f32, at: Option<Point<Pixels>>, cx: &App) {
        let before = self.share.target();
        let after = (before * by).clamp(1., NEAREST);
        let at = at.unwrap_or_default();
        self.moved = if after == 1. {
            Point::default()
        } else {
            point(at.x - (at.x - self.moved.x) * (after / before), at.y - (at.y - self.moved.y) * (after / before))
        };
        self.share.send(after, USUAL, cx);
    }

    /// Shows all of it again.
    pub fn leave(&mut self, cx: &App) {
        self.by(1. / NEAREST, None, cx);
    }

    /// Follows the wheel. `middle` is that of its room. False if nothing changes.
    pub fn follow_wheel(&mut self, event: &ScrollEvent, middle: Point<Pixels>, cx: &App) -> bool {
        let delta = event.delta.pixel_delta(px(20.)).y.as_f32();
        if delta != 0. {
            self.by((delta / 160.).clamp(-0.4, 0.4).exp(), Some(event.position - middle), cx);
        }
        delta != 0.
    }

    /// Where it goes, and how many times as large it is than when all of it is shown, which takes `fitted`. Its edges never
    /// come further in than those of its room.
    pub fn place(
        &mut self,
        fitted: Size<Pixels>,
        room: Bounds<Pixels>,
        window: &Window,
        cx: &App,
    ) -> (Bounds<Pixels>, f32) {
        let zoom = self.share.at(window, cx);
        let large = size(fitted.width * zoom, fitted.height * zoom);
        let limit = |moved: Pixels, large: Pixels, room: Pixels| {
            let most = ((large - room) / 2.).max(px(0.));
            moved.clamp(-most, most)
        };
        if zoom == self.share.target() {
            self.moved = point(
                limit(self.moved.x, large.width, room.size.width),
                limit(self.moved.y, large.height, room.size.height),
            );
        }
        let to = self.share.target();
        let share = if to == 1. { 0. } else { ((zoom - 1.) / (to - 1.)).clamp(0., 1.) };
        let shift = point(self.moved.x * share, self.moved.y * share);
        (Bounds::new(room.center() - point(large.width / 2., large.height / 2.) + shift, large), zoom)
    }

    /// Takes hold of it, to move it. Only what is larger than its room can be moved.
    pub fn hold(&mut self, at: Point<Pixels>) {
        self.held = self.is_near().then(|| at - self.moved);
    }

    /// Moves it along with the pointer. False if nobody holds it.
    pub fn drag(&mut self, at: Point<Pixels>, is_pressed: bool) -> bool {
        let Some(held) = self.held else { return false };
        if is_pressed {
            self.moved = at - held;
        } else {
            self.held = None;
        }
        true
    }

    pub fn let_go(&mut self) {
        self.held = None;
    }

    pub fn cursor(&self) -> CursorStyle {
        match (self.is_near(), self.held.is_some()) {
            (true, true) => CursorStyle::ClosedHand,
            (true, false) => CursorStyle::OpenHand,
            _ => CursorStyle::Arrow,
        }
    }
}
