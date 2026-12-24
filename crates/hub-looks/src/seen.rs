//! What a picture looks like from far away: where heads are, and how much light there is. From this follow the light that
//! somebody gets and the part of the picture that is shown. It comes one or two pictures late, which nobody notices,
//! because both change slowly.

use std::time::Duration;

/// A picture as a coarse grid.
#[derive(Clone, Debug)]
pub(crate) struct Seen {
    pub width: usize,
    pub height: usize,
    pub cells: Vec<Cell>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Cell {
    /// The colour of the people here.
    pub people: [f32; 3],
    /// How much of the cell they fill.
    pub share: f32,
    pub room: f32,
}

/// Part of a picture, with 0 and 1 at its edges.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Area {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Area {
    pub const ALL: Self = Self { left: 0.0, top: 0.0, right: 1.0, bottom: 1.0 };

    fn width(self) -> f32 {
        self.right - self.left
    }

    fn height(self) -> f32 {
        self.bottom - self.top
    }

    fn with(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }
}

fn brightness([red, green, blue]: [f32; 3]) -> f32 {
    0.2126 * red + 0.7152 * green + 0.0722 * blue
}

fn length((from, to): (usize, usize)) -> f32 {
    (to - from) as f32
}

/// Something that grows downwards from a highest point: a head, or a hand that somebody holds up.
struct Growing {
    top: usize,
    /// Where it ends, once that is known. The body below still belongs to it.
    bottom: Option<usize>,
    /// From the first to after the last cell, where it is widest.
    widest: (usize, usize),
    last: (usize, usize),
    last_row: usize,
}

impl Seen {
    pub fn read(width: usize, height: usize, numbers: &[f32]) -> Self {
        let cells = numbers
            .as_chunks()
            .0
            .iter()
            .map(|&[red, green, blue, share, room, ..]: &[f32; 8]| Cell { people: [red, green, blue], share, room })
            .collect();
        Self { width, height, cells }
    }

    fn row(&self, row: usize) -> &[Cell] {
        &self.cells[row * self.width..(row + 1) * self.width]
    }

    /// Where people fill the cells of a row.
    fn runs(&self, row: usize) -> Vec<(usize, usize)> {
        let mut runs = Vec::new();
        let mut start = None;
        for (column, cell) in self.row(row).iter().enumerate() {
            match (cell.share > 0.5, start) {
                (true, None) => start = Some(column),
                (false, Some(from)) => {
                    runs.push((from, column));
                    start = None;
                }
                _ => {}
            }
        }
        runs.extend(start.map(|from| (from, self.width)));
        runs
    }

    /// The heads of all people. A head is the top of somebody, down to where it gets narrower at the neck or suddenly
    /// wider at the shoulders.
    pub fn heads(&self) -> Vec<Area> {
        let mut all: Vec<Growing> = Vec::new();
        for row in 0..self.height {
            for run in self.runs(row) {
                let now = length(run);
                let is_above = |one: &Growing| one.last_row + 1 == row && one.last.0 < run.1 && run.0 < one.last.1;
                // The top of a head gets wider quickly, but only until it is about half as tall as wide. Anything smaller
                // is a tuft of hair, which goes on as part of the head below it.
                let is_head = |one: &Growing| {
                    let (tall, widest) = ((row - one.top) as f32, length(one.widest));
                    tall * self.height_of_cell() > widest * 0.55
                        && tall > 0.06 * self.height as f32
                        && widest > 0.03 * self.width as f32
                };
                let count = all.iter().filter(|one| is_above(one)).count();
                let heads = all.iter().filter(|one| is_above(one) && (one.bottom.is_some() || is_head(one))).count();
                if count > 1 {
                    let mut is_first = heads == 0;
                    all.retain(|one| {
                        !is_above(one) || one.bottom.is_some() || is_head(one) || std::mem::take(&mut is_first)
                    });
                }
                let mut is_first = true;
                for one in all.iter_mut().filter(|one| is_above(one)) {
                    let ends = heads > 1 || now < length(one.widest) * 0.72 || now > length(one.last) * 1.3 + 1.0;
                    if ends && is_head(one) {
                        one.bottom.get_or_insert(row);
                    }
                    if one.bottom.is_none() && now > length(one.widest) {
                        one.widest = run;
                    }
                    // Below several heads is only one body, which goes on under the first of them.
                    if std::mem::take(&mut is_first) {
                        (one.last, one.last_row) = (run, row);
                    }
                }
                if is_first {
                    all.push(Growing { top: row, bottom: None, widest: run, last: run, last_row: row });
                }
            }
        }
        let heads: Vec<Area> = all
            .iter()
            .map(|one| Area {
                left: one.widest.0 as f32 / self.width as f32,
                right: one.widest.1 as f32 / self.width as f32,
                top: one.top as f32 / self.height as f32,
                bottom: one.bottom.unwrap_or(one.last_row + 1) as f32 / self.height as f32,
            })
            .collect();
        // Fingers and tufts of hair are much smaller than the largest head.
        let widest = heads.iter().copied().map(Area::width).fold(0.0, f32::max);
        heads.into_iter().filter(|head| head.width() > (widest * 0.45).max(0.03)).collect()
    }

    /// How tall a cell is, in widths of a cell, in a picture of 16 to 9.
    fn height_of_cell(&self) -> f32 {
        self.width as f32 / self.height as f32 * 9.0 / 16.0
    }

    fn inside(&self, area: Area) -> impl Iterator<Item = &Cell> {
        let at = |part: f32, length: usize| ((part * length as f32).round() as usize).min(length);
        let columns = at(area.left, self.width)..at(area.right, self.width);
        let rows = at(area.top, self.height)..at(area.bottom, self.height);
        rows.flat_map(move |row| &self.row(row)[columns.clone()])
    }

    /// The part of the picture in which people sit in the middle, at the distance of somebody across a table.
    pub fn best_part(&self) -> Area {
        let heads = self.heads();
        let Some(all) = heads.iter().copied().reduce(Area::with) else { return Area::ALL };
        let average = |of: fn(Area) -> f32| heads.iter().copied().map(of).sum::<f32>() / heads.len() as f32;
        let (wide, tall) = (average(Area::width), average(Area::height));
        // Coming closer than this would show that the camera has no more pixels.
        let size = (tall * 3.0).max(0.56).max(all.width() + wide * 1.6).max(all.height() + tall * 1.4).min(1.0);
        let left = ((all.left + all.right - size) / 2.0).clamp(0.0, 1.0 - size);
        let top = (all.top - size * 0.16).clamp(0.0, 1.0 - size);
        Area { left, top, right: left + size, bottom: top + size }
    }

    /// What it takes to see somebody well.
    pub fn best_light(&self) -> Light {
        let Some(head) = self.heads().into_iter().max_by(|a, b| a.height().total_cmp(&b.height())) else {
            return Light::NONE;
        };
        // Hair says little about the light, and it is mostly at the top and at the sides.
        let face = Area {
            left: head.left + head.width() * 0.2,
            right: head.right - head.width() * 0.2,
            top: head.top + head.height() * 0.3,
            bottom: head.bottom,
        };
        let mut skin: Vec<f32> =
            self.inside(face).filter(|cell| cell.share > 0.8).map(|cell| brightness(cell.people)).collect();
        if skin.is_empty() {
            return Light::NONE;
        }
        skin.sort_by(f32::total_cmp);
        // The brighter half of a face is lit, whatever colour the skin has.
        let lit = skin[skin.len() * 7 / 10].max(0.02);
        let behind = self.cells.iter().filter(|cell| cell.share < 0.2).map(|cell| cell.room);
        let (sum, count) = behind.fold((0.0, 0.0), |(sum, count), room| (sum + room, count + 1.0_f32));
        let room = (sum / count.max(1.0)).max(0.02);

        // Dark skin in good light stays dark. That is why a face only gets as bright as the light that it lacks: all of it
        // if everything is dark, and some of it if only the face is.
        let dark = 1.0 - smooth(0.25, 0.55, room.max(lit));
        let against = smooth(1.15, 2.2, room / lit) * (1.0 - smooth(0.3, 0.55, lit));
        let wanted = lit + (0.64 - lit).max(0.0) * dark.max(against * 0.8).max(0.2);
        let people = gain(lit, wanted);
        let missing = 1.0 - 1.0 / people;
        Light {
            people,
            room: gain(room, room + (0.38 - room).max(0.0) * 0.8),
            lamp: [
                (head.left + head.right) / 2.0,
                (head.top + head.bottom) / 2.0,
                head.height() * 1.3,
                0.05 + missing * 0.3,
            ],
            grain: smooth(0.4, 0.85, missing),
        }
    }
}

fn smooth(from: f32, to: f32, value: f32) -> f32 {
    let part = ((value - from) / (to - from)).clamp(0.0, 1.0);
    part * part * (3.0 - 2.0 * part)
}

/// How many times as much light it takes for one brightness to become another one, if white stays white.
fn gain(from: f32, to: f32) -> f32 {
    let (from, to) = (from.powf(2.2), to.powf(2.2));
    (to * (1.0 - from) / (from * (1.0 - to))).clamp(1.0, 12.0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Light {
    /// How many times as bright the dark parts become.
    pub people: f32,
    pub room: f32,
    /// A soft light on the face: its middle, how far it reaches, and how strong it is.
    pub lamp: [f32; 4],
    /// How much of the noise has to go that a camera makes in the dark, and that more light would show.
    pub grain: f32,
}

impl Light {
    pub const NONE: Self = Self { people: 1.0, room: 1.0, lamp: [0.5, 0.5, 1.0, 0.0], grain: 0.0 };

    /// A lamp that is turned on slowly, so that nothing flickers when a car drives by.
    pub fn towards(self, wanted: Self, passed: Duration) -> Self {
        let part = 1.0 - (-passed.as_secs_f32() / 0.4).exp();
        let mix = |from: f32, to: f32| from + (to - from) * part;
        Self {
            people: mix(self.people, wanted.people),
            room: mix(self.room, wanted.room),
            lamp: std::array::from_fn(|index| mix(self.lamp[index], wanted.lamp[index])),
            grain: mix(self.grain, wanted.grain),
        }
    }
}

/// Moves the picture like somebody with a steady hand: not for every small movement, and never with a jerk.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Framing {
    /// The middle and the size, how fast these change, and where they go.
    now: [f32; 3],
    speed: [f32; 3],
    wanted: [f32; 3],
}

impl Default for Framing {
    fn default() -> Self {
        let all = [0.5, 0.5, 1.0];
        Self { now: all, speed: [0.0; 3], wanted: all }
    }
}

impl Framing {
    /// Follows people only once they have left the middle.
    pub fn follow(&mut self, best: Area) {
        let new = [(best.left + best.right) / 2.0, (best.top + best.bottom) / 2.0, best.width()];
        let [x, y, size] = self.wanted;
        let has_moved = (new[0] - x).abs().max((new[1] - y).abs()) > size * 0.06;
        if has_moved || (new[2] - size).abs() > size * 0.12 {
            self.wanted = new;
        }
    }

    /// The part to show after some time has passed.
    pub fn after(&mut self, passed: Duration) -> Area {
        // A spring that comes to rest without swinging. The formula holds for any time that has passed.
        let time = passed.as_secs_f32().min(0.5);
        let pull = 3.2;
        for index in 0..3 {
            let away = self.now[index] - self.wanted[index];
            let rest = (self.speed[index] + pull * away) * time;
            let fading = (-pull * time).exp();
            self.now[index] = self.wanted[index] + (away + rest) * fading;
            self.speed[index] = (self.speed[index] - pull * rest) * fading;
        }
        let [x, y, size] = self.now;
        let size = size.clamp(0.1, 1.0);
        let (left, top) = ((x - size / 2.0).clamp(0.0, 1.0 - size), (y - size / 2.0).clamp(0.0, 1.0 - size));
        Area { left, top, right: left + size, bottom: top + size }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: usize = 96;
    const HEIGHT: usize = 56;

    /// People as circles on wide shoulders: where the middle of the head is, and how wide it is.
    fn seen(people: &[(f32, f32, f32)], face: f32, room: f32) -> Seen {
        let is_person = |x: f32, y: f32| {
            people.iter().any(|&(left, top, wide)| {
                let (dx, dy) = ((x - left) / wide, (y - top) / wide * 9.0 / 16.0);
                let head = dx * dx + dy * dy / 1.5 < 0.25;
                let neck = dx.abs() < 0.25 && dy > 0.0;
                let shoulders = dx.abs() < 1.2 && dy > 0.85;
                head || neck || shoulders
            })
        };
        let cells = (0..WIDTH * HEIGHT)
            .map(|index| {
                let (x, y) = ((index % WIDTH) as f32 + 0.5, (index / WIDTH) as f32 + 0.5);
                let share = f32::from(is_person(x / WIDTH as f32, y / HEIGHT as f32));
                Cell { people: [face * share; 3], share, room }
            })
            .collect();
        Seen { width: WIDTH, height: HEIGHT, cells }
    }

    fn is_near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.04
    }

    #[test]
    fn a_head_ends_at_the_neck() {
        let [head] = seen(&[(0.3, 0.4, 0.15)], 0.5, 0.5).heads()[..] else { panic!("one head") };
        assert!(is_near(head.left, 0.225) && is_near(head.right, 0.375), "{head:?}");
        assert!(is_near(head.top, 0.4 - 0.163) && head.bottom < 0.62, "{head:?}");
    }

    #[test]
    fn two_people_have_two_heads() {
        let heads = seen(&[(0.25, 0.4, 0.14), (0.7, 0.45, 0.14)], 0.5, 0.5).heads();
        assert_eq!(heads.len(), 2, "{heads:?}");
    }

    #[test]
    fn a_tuft_of_hair_is_no_head() {
        let mut seen = seen(&[(0.5, 0.5, 0.2)], 0.5, 0.5);
        for (x, y) in [(46, 14), (46, 15), (46, 16), (46, 17), (49, 16), (49, 17)] {
            seen.cells[y * WIDTH + x].share = 1.0;
        }
        let [head] = seen.heads()[..] else { panic!("one head") };
        assert!(is_near(head.width(), 0.2), "{head:?}");
    }

    #[test]
    fn nobody_is_the_whole_picture() {
        assert_eq!(seen(&[], 0.5, 0.5).best_part(), Area::ALL);
        assert_eq!(seen(&[], 0.5, 0.5).best_light(), Light::NONE);
    }

    #[test]
    fn somebody_at_the_side_comes_to_the_middle() {
        let part = seen(&[(0.3, 0.5, 0.08)], 0.5, 0.5).best_part();
        assert!(is_near((part.left + part.right) / 2.0, 0.3), "{part:?}");
        assert!(is_near(part.width(), 0.56) && is_near(part.height(), 0.56), "{part:?}");
        assert!(part.top < 0.4 && part.top > 0.2, "{part:?}");
    }

    #[test]
    fn everybody_stays_in_the_picture() {
        let part = seen(&[(0.15, 0.4, 0.1), (0.85, 0.4, 0.1)], 0.5, 0.5).best_part();
        assert!(part.left < 0.1 && part.right > 0.9, "{part:?}");
    }

    #[test]
    fn faces_get_the_light_that_they_lack() {
        let light = |face, room| seen(&[(0.5, 0.4, 0.2)], face, room).best_light();
        let (fine, dark, window) = (light(0.6, 0.5), light(0.12, 0.08), light(0.25, 0.8));
        assert!(fine.people < 1.2 && fine.room == 1.0, "{fine:?}");
        assert!(dark.people > 6.0 && dark.room > 3.0 && dark.grain > 0.5, "{dark:?}");
        assert!(window.people > 2.0 && window.room == 1.0, "{window:?}");
        // Dark skin in a room that is well lit gets a little more light, and does not turn pale.
        let skin = light(0.3, 0.45);
        assert!(skin.people > 1.0 && skin.people < gain(0.3, 0.45), "{skin:?}");
    }

    #[test]
    fn the_picture_rests_until_somebody_leaves_the_middle() {
        let mut framing = Framing::default();
        framing.follow(Area { left: 0.02, top: 0.0, right: 1.0, bottom: 0.98 });
        assert_eq!(framing.after(Duration::from_secs(1)), Area::ALL);
        let there = Area { left: 0.1, top: 0.2, right: 0.7, bottom: 0.8 };
        framing.follow(there);
        let mut last = Area::ALL.width();
        for _ in 0..90 {
            let now = framing.after(Duration::from_millis(33)).width();
            assert!(now <= last + 1e-4 && last - now < 0.03, "from {last} to {now}");
            last = now;
        }
        assert!(is_near(last, 0.6) && is_near(framing.after(Duration::ZERO).left, 0.1));
    }
}
