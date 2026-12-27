//! The photos on the wall get another size. The wall as it was goes on growing or shrinking while it fades out, and the
//! new one comes out of it, as in Apple's Photos. The photos don't go to their new places one by one, because most of
//! them are in another row then and would fly across the others.

use std::{rc::Rc, sync::Arc};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Pose, Posed, div, point, posed, px};
use hub_client::protocol::WallPhoto;
use hub_tasks::Instant;
use hub_ui::motion::{Moves as _, ZOOMS};
use hub_views::wall::Wall;

/// How many of the walls before are shown if somebody zooms on and on.
const MOST: usize = 2;

/// The walls of a page. There is another one for each size.
#[derive(Default)]
pub struct Zoom {
    /// The number of the current wall.
    number: usize,
    before: Vec<Before>,
    /// Where the current one comes from, and when it began to.
    from: Pose,
    since: Option<Instant>,
    /// It wasn't drawn yet.
    begins: bool,
}

/// A wall that was there before.
#[derive(Clone)]
pub struct Before {
    number: usize,
    pub shown: Arc<Vec<WallPhoto>>,
    pub layout: Rc<Wall>,
    /// How far below the current one it begins. The page was scrolled, and it stays where it was on the screen.
    pub lower: f32,
    /// Where it goes.
    to: Pose,
}

/// What stays where it is: a photo, and how far from the left somebody points.
#[derive(Clone, Copy)]
pub struct Stays {
    pub photo: usize,
    pub left: f32,
}

impl Zoom {
    /// The wall `layout` was there, and `new` is there from now on. The page is scrolled `lower` further than before.
    pub fn go_on(&mut self, shown: Arc<Vec<WallPhoto>>, layout: Rc<Wall>, new: &Wall, stays: Stays, lower: f32) {
        let now = self.pose(Instant::now());
        self.before.iter_mut().for_each(|wall| wall.lower += lower);
        self.before.push(Before { number: self.number, shown, layout, lower, to: Pose::AWAY });
        if self.before.len() > MOST {
            self.before.remove(0);
        }
        self.number += 1;
        let Some((_, top, _, height)) = new.find(stays.photo) else { return self.before.clear() };
        // Where the photo is on the screen right now, seen from the new wall.
        self.from = Pose::REST;
        if let Some((was, was_high)) = self.before.last().and_then(|wall| wall.place_of(stays.photo)) {
            let was = was * now.scale + now.moved.y.as_f32() + lower * (1. - now.scale);
            self.from = onto((top, height), (was, was_high * now.scale), 0., stays.left);
        }
        for wall in &mut self.before {
            if let Some((was, was_high)) = wall.place_of(stays.photo) {
                wall.to = onto((was - wall.lower, was_high), (top, height), wall.lower, stays.left).faded(0.);
            }
        }
        (self.since, self.begins) = (Some(Instant::now()), true);
    }

    /// Where the current wall is.
    fn pose(&self, now: Instant) -> Pose {
        let gone = self.since.map(|since| now.duration_since(since));
        let left = gone.map_or(0., |gone| 1. - ZOOMS.share(gone));
        let away = self.from.moved * left;
        Pose::REST.scaled(1. + (self.from.scale - 1.) * left).moved(away.x, away.y)
    }

    /// Whether another wall is there since the last frame.
    pub fn begins(&self) -> bool {
        self.begins
    }

    pub fn before(&self) -> Vec<Before> {
        self.before.clone()
    }

    /// Only the current wall is left.
    pub fn is_there(&mut self) {
        self.before.clear();
    }

    /// The current wall, with this in it.
    pub fn wall(&mut self, height: f32, content: Vec<AnyElement>) -> Posed {
        let wall = place(self.number, 0., height, content).at(Pose::REST, ZOOMS);
        if std::mem::take(&mut self.begins) { wall.starts(self.from) } else { wall }
    }
}

impl Before {
    /// Where the top of a photo is, seen from the current wall, and how high it is.
    fn place_of(&self, photo: usize) -> Option<(f32, f32)> {
        let (_, top, _, height) = self.layout.find(photo)?;
        Some((top + self.lower, height))
    }

    /// It can't be used any more, so there are only pictures in it.
    pub fn wall(&self, content: Vec<AnyElement>) -> Posed {
        place(self.number, self.lower, self.layout.height, content).at(self.to, ZOOMS)
    }
}

/// Everything is seen from the upper left corner of the wall.
fn place(number: usize, top: f32, height: f32, content: Vec<AnyElement>) -> Posed {
    let wall = div().absolute().top(px(top)).left_0().right_0().h(px(height)).children(content);
    posed(("wall", number), wall).around(point(0., 0.)).comes_into_view()
}

/// Shows a wall so that a photo that is at `is` in it, with its top and its height, is seen at `shown`. The wall begins at
/// `begins`. To the left and right it stays where somebody points, because the photo can be anywhere in its row.
fn onto(is: (f32, f32), shown: (f32, f32), begins: f32, left: f32) -> Pose {
    let scale = shown.1 / is.1.max(1.);
    Pose::REST.scaled(scale).moved(px(left * (1. - scale)), px(shown.0 - begins - is.0 * scale))
}

#[cfg(test)]
mod tests {
    use hub_views::wall::{Cell, Strip, What};

    use super::*;

    /// A wall with two photos below each other, each this high.
    fn wall(height: f32) -> Wall {
        let row = |index: usize| Strip {
            top: index as f32 * height,
            height,
            what: What::Photos(vec![Cell { index, left: 0., width: height }]),
        };
        Wall { strips: vec![row(0), row(1)], height: height * 2. }
    }

    /// The top and bottom of the second photo in a wall that begins at `begins` and is shown like this.
    fn seen(wall: &Wall, begins: f32, pose: Pose) -> [f32; 2] {
        let (_, top, _, height) = wall.find(1).unwrap();
        [top, top + height].map(|y| begins + y * pose.scale + pose.moved.y.as_f32())
    }

    fn close(one: [f32; 2], other: [f32; 2]) {
        assert!(one.iter().zip(other).all(|(one, other)| (one - other).abs() < 0.01), "{one:?} {other:?}");
    }

    #[test]
    fn the_photo_is_in_the_same_place_on_both_walls() {
        let (small, large) = (Rc::new(wall(104.)), wall(204.));
        let stays = Stays { photo: 1, left: 300. };
        let mut zoom = Zoom::default();
        zoom.go_on(Arc::default(), small.clone(), &large, stays, 50.);
        let before = &zoom.before[0];
        // The new wall comes from where the old one was, which goes to where the new one will be.
        close(seen(&large, 0., zoom.from), seen(&small, before.lower, Pose::REST));
        close(seen(&small, before.lower, before.to), seen(&large, 0., Pose::REST));
        // To the left and right, the point under the pointer stays where it is.
        for pose in [zoom.from, before.to] {
            assert!((300. * pose.scale + pose.moved.x.as_f32() - 300.).abs() < 0.01);
        }
    }

    #[test]
    fn it_goes_on_from_where_it_is_if_somebody_zooms_again() {
        let walls = [104., 154., 204., 254.].map(|height| Rc::new(wall(height)));
        let stays = Stays { photo: 1, left: 0. };
        let mut zoom = Zoom::default();
        for two in walls.windows(2) {
            zoom.go_on(Arc::default(), two[0].clone(), &two[1], stays, 30.);
            // Almost no time has gone by, so it looks as large as in the beginning.
            assert!((zoom.from.scale * two[1].height / walls[0].height - 1.).abs() < 0.1);
            for before in &zoom.before {
                close(seen(&before.layout, before.lower, before.to), seen(&two[1], 0., Pose::REST));
            }
        }
        assert_eq!(zoom.before.len(), MOST);
        zoom.is_there();
        assert!(zoom.before.is_empty());
    }
}
