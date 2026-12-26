//! A field of ours in the free part of the taskbar of Windows, like the one that Windows has there for its search.
//!
//! Windows offers no place there to other programs, so it is a small window that belongs to the taskbar. Programs that show
//! how busy the computer is do the same. Nothing of Windows is changed for it, no other window moves, and it goes away
//! with the app. It takes only room that nobody needs: with many programs open it gets small, and then it hides.
//!
//! The window has a thread of its own that never waits for anything, because the taskbar has to share what comes from the
//! mouse and the keyboard with it. Another one looks for room whenever windows open and close, and paints.

use std::time::{Duration, Instant};

use gpui_kit::{Bounds, Pixels, SvgRenderer};

use crate::Icon;

/// What the field shows.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldLook {
    pub icon: Icon,
    pub words: String,
    /// Something is going on behind it, so it glows a little.
    pub is_busy: bool,
    /// It waits for somebody, so it has a dot.
    pub calls: bool,
}

/// What somebody did with it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FieldDeed {
    /// They clicked it. This is where it is on the screen, and when they pressed the button of the mouse.
    Clicked(Bounds<Pixels>, Instant),
    /// They chose the entry with this number from its menu.
    Chosen(usize),
}

/// The field, for as long as this is there.
pub struct TaskbarField(imp::Field);

impl TaskbarField {
    /// Whether this system has such a taskbar.
    pub fn is_possible() -> bool {
        imp::is_possible()
    }

    /// Shows it as soon as there is room. `menu` is what a click with the right button offers. `does` hears of everything on
    /// another thread, and must not take long.
    pub fn show(
        look: FieldLook,
        menu: Vec<String>,
        painter: SvgRenderer,
        does: impl Fn(FieldDeed) + Send + 'static,
    ) -> Option<Self> {
        imp::Field::show(look, menu, painter, Box::new(does)).map(Self)
    }

    pub fn set(&self, look: FieldLook) {
        self.0.set(look);
    }
}

/// How wide it is with words, and how much air it leaves on both sides.
const WIDE: (f32, f32) = (176., 10.);
/// The same with only its icon. Whoever has the names of all windows on the taskbar has very little room there.
const NARROW: (f32, f32) = (36., 4.);
/// The same height as the search of Windows, on a taskbar that is high enough.
const HEIGHT: f32 = 32.;

/// A place for the field on the taskbar, from its left end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Room {
    left: i32,
    width: i32,
    is_wide: bool,
}

/// Finds a place beside the clock, or whatever comes before it there. `taken` are the left and the right ends of what is
/// there already. It never goes to another place: with many programs Windows keeps a little room free there, while the
/// buttons spread over all the rest as soon as another one opens. `before` is where it was.
fn find_room(taken: &[(i32, i32)], scale: f32, before: Option<Room>) -> Option<Room> {
    let length = |length: f32| (length * scale).round() as i32;
    let [wide, narrow] = [WIDE, NARROW].map(|(width, air)| (length(width), length(air)));
    let mut taken: Vec<_> = taken.iter().copied().filter(|(left, right)| left < right).collect();
    taken.sort_unstable();
    // What is between two things. Behind the last one is a click that shows the desktop.
    let mut things = taken.into_iter();
    let (mut gaps, mut end) = (Vec::new(), things.next()?.1);
    for (left, right) in things {
        gaps.push((end, left));
        end = end.max(right);
    }
    let fits = |(left, right): (i32, i32), (width, air): (i32, i32)| right - left >= width + 2 * air;
    let gap = gaps.into_iter().rev().find(|gap| fits(*gap, narrow))?;
    // Whoever opens and closes one program does not want to see it grow and shrink each time.
    let needs = if before.is_none_or(|before| before.is_wide) { wide.0 } else { wide.0 + 2 * narrow.0 };
    let is_wide = fits(gap, (needs, wide.1));
    let (width, air) = if is_wide { wide } else { narrow };
    Some(Room { left: gap.1 - air - width, width, is_wide })
}

/// Until the taskbar has begun to make room for a program that opens, and until it is done with that.
const SETTLES: Duration = Duration::from_millis(150);
const SETTLED: Duration = Duration::from_millis(700);
/// How long a button may have another name, which can make it wider. Some programs change it all the time.
const RENAMED: Duration = Duration::from_secs(1);
/// How often to look for what nobody tells about, such as another icon beside the clock.
const LOOK_AGAIN: Duration = Duration::from_secs(4);

/// When to look at the taskbar again. However much changes there, it neither waits forever nor looks all the time.
#[derive(Debug, Clone, Copy)]
struct Looks {
    next: Instant,
    /// Once more when everything has stopped moving.
    after: Option<Instant>,
}

impl Looks {
    fn at(now: Instant) -> Self {
        Self { next: now, after: None }
    }

    /// A window has opened, closed, or come to the front.
    fn changed(&mut self, now: Instant) {
        self.next = self.next.min(now + SETTLES);
        self.after = Some(now + SETTLED);
    }

    fn renamed(&mut self, now: Instant) {
        self.next = self.next.min(now + RENAMED);
    }

    fn looked(&mut self, now: Instant) {
        self.after = self.after.filter(|after| *after > now);
        self.next = self.after.unwrap_or(now + LOOK_AGAIN);
    }
}

/// How it is drawn. The taskbar has its own colors, whatever the app has.
fn picture(look: &FieldLook, (width, height): (u32, u32), scale: f32, is_dark: bool, is_lit: bool) -> Option<String> {
    let (wide, high) = (width as f32, height as f32);
    let (ground, ink, words) = if is_dark { ("white", "white", 0.82) } else { ("white", "black", 0.74) };
    let (fill, edge) = match (is_dark, is_lit) {
        (true, false) => (0.07, 0.08),
        (true, true) => (0.14, 0.12),
        (false, false) => (0.6, 0.08),
        (false, true) => (0.92, 0.12),
    };
    let side = (18. * scale).round();
    let has_words = wide > high * 2.;
    let left = if has_words { 9. * scale } else { (wide - side) / 2. };
    let icon = hub_icons::svg(look.icon.name(), side as u32, hub_icons::Layer::Colors)?;
    let icon = icon.replacen("<svg ", &format!(r#"<svg x="{left}" y="{}" "#, (high - side) / 2.), 1);
    let size = 13. * scale;
    let text = has_words.then(|| {
        let safe = look.words.replace('&', "&amp;").replace('<', "&lt;");
        format!(
            r#"<text x="{}" y="{}" font-family="Segoe UI Variable Text, Segoe UI, Onest, sans-serif" font-size="{size}" fill="{ink}" fill-opacity="{words}">{safe}</text>"#,
            left + side + 8. * scale,
            high / 2. + size * 0.355,
        )
    });
    let dot = look.calls.then(|| {
        let (radius, inset) = (3.5 * scale, if has_words { high / 2. } else { 10. * scale });
        let y = if has_words { high / 2. } else { 10. * scale };
        format!(r##"<circle cx="{}" cy="{y}" r="{radius}" fill="#e8590c"/>"##, wide - inset)
    });
    Some(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}"><rect x="0.5" y="0.5" width="{}" height="{}" rx="{}" fill="{ground}" fill-opacity="{fill}" stroke="{ink}" stroke-opacity="{edge}"/>{icon}{}{}</svg>"#,
        wide - 1.,
        high - 1.,
        (high - 1.) / 2.,
        text.unwrap_or_default(),
        dot.unwrap_or_default(),
    ))
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use gpui_kit::SvgRenderer;

    use super::{FieldDeed, FieldLook};

    pub enum Field {}

    pub fn is_possible() -> bool {
        false
    }

    impl Field {
        pub fn show(_: FieldLook, _: Vec<String>, _: SvgRenderer, _: Box<dyn Fn(FieldDeed) + Send>) -> Option<Self> {
            None
        }

        pub fn set(&self, _: FieldLook) {
            match *self {}
        }
    }
}

#[cfg(target_os = "windows")]
#[path = "taskbar_field/windows.rs"]
mod imp;

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::window_icon::paint_wide;

    /// Start and some programs in the middle, and the clock on the right.
    const MIDDLE: [(i32, i32); 3] = [(700, 744), (744, 788), (788, 1200)];
    const CLOCK: [(i32, i32); 3] = [(1700, 1740), (1744, 1880), (1880, 1908)];

    fn room(taken: &[(i32, i32)], before: Option<Room>) -> Option<(i32, i32)> {
        find_room(taken, 1., before).map(|room| (room.left, room.width))
    }

    fn with(more: &[(i32, i32)]) -> Vec<(i32, i32)> {
        [&MIDDLE[..], &CLOCK[..], more].concat()
    }

    #[test]
    fn it_goes_beside_the_clock() {
        assert_eq!(room(&with(&[]), None), Some((1514, 176)));
        // With so many programs there is only room for its icon, also if there is more in front of Start.
        assert_eq!(room(&with(&[(1200, 1600)]), None), Some((1660, 36)));
        assert_eq!(room(&with(&[(1200, 1670)]), None), None);
        assert_eq!(room(&with(&[(0, 1700)]), None), None);
        assert_eq!(room(&[], None), None);
        // 24 windows with their names, on a screen at 150 %.
        let full = [(0, 3423), (3510, 3558), (3558, 3840)];
        assert_eq!(find_room(&full, 1.5, None), Some(Room { left: 3450, width: 54, is_wide: false }));
    }

    #[test]
    fn it_does_not_jump() {
        let wide = find_room(&with(&[]), 1., None);
        assert_eq!(room(&with(&[(1200, 1500)]), wide), Some((1514, 176)));
        let small = find_room(&with(&[(1200, 1600)]), 1., wide);
        assert_eq!(room(&with(&[(1200, 1500)]), small), Some((1660, 36)));
        assert_eq!(room(&with(&[(1200, 1400)]), small), Some((1514, 176)));
    }

    #[test]
    fn it_looks_when_something_changes() {
        let start = Instant::now();
        let at = |millis: u64| start + Duration::from_millis(millis);
        let mut looks = Looks::at(start);
        looks.looked(start);
        assert_eq!(looks.next, start + LOOK_AGAIN);
        // Twice: while the buttons move, and when they are done.
        looks.changed(at(1000));
        assert_eq!(looks.next, at(1150));
        looks.looked(at(1150));
        assert_eq!(looks.next, at(1700));
        looks.looked(at(1700));
        assert_eq!(looks.next, at(5700));
        // Windows that open one after the other cannot put it off.
        (0..10).for_each(|number| looks.changed(at(2000 + number * 50)));
        assert_eq!(looks.next, at(2150));
        // A program that counts in its title does not make it look all the time.
        looks.looked(at(4000));
        (0..10).for_each(|number| looks.renamed(at(4000 + number * 50)));
        assert_eq!(looks.next, at(5000));
    }

    #[test]
    fn it_can_be_painted() {
        let look = FieldLook { icon: Icon::Assistant, words: "Q&A <now>".into(), is_busy: false, calls: true };
        let painter = SvgRenderer::new(Arc::new(()));
        for (width, is_dark) in [(264, true), (60, false)] {
            let svg = picture(&look, (width, 48), 1.5, is_dark, false).unwrap();
            let image = paint_wide(&svg, (width, 48), &painter).unwrap();
            assert_eq!(image.dimensions(), (width, 48));
            assert!(image.get_pixel(width / 2, 4)[3] > 0 && image.get_pixel(0, 0)[3] < 40);
        }
    }
}
