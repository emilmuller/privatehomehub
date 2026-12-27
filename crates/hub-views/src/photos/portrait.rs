//! Which part of a picture stands for a person or a group.

use hub_protocol::Face;

/// How many times larger than needed a picture can be made.
const CLOSEST: f32 = 6.;

/// The part of a picture that goes in the frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cut {
    /// Of the picture, in pixels. Only their proportion matters.
    whole: (f32, f32),
    /// As shares of the width and the height.
    pub middle: (f32, f32),
    /// With 1 the frame is as large as fits in the picture.
    pub zoom: f32,
}

impl Cut {
    /// Around a face if there is one.
    pub fn start(width: u32, height: u32, face: Option<Face>) -> Self {
        let whole = (width.max(1) as f32, height.max(1) as f32);
        let cut = match face {
            Some(face) => {
                let side = (face.width * whole.0).max(face.height * whole.1) * 2.;
                let middle = (face.x + face.width / 2., face.y + face.height / 2.);
                Self { whole, middle, zoom: whole.0.min(whole.1) / side.max(1.) }
            }
            // In photos that are higher than wide, faces are mostly in the upper half.
            None => Self { whole, middle: (0.5, if height > width { 0.4 } else { 0.5 }), zoom: 1. },
        };
        cut.inside()
    }

    /// Never past the edges of the picture.
    fn inside(self) -> Self {
        let zoom = self.zoom.clamp(1., CLOSEST);
        let half = self.whole.0.min(self.whole.1) / zoom / 2.;
        let keep = |middle: f32, whole: f32| middle.clamp((half / whole).min(0.5), (1. - half / whole).max(0.5));
        Self { middle: (keep(self.middle.0, self.whole.0), keep(self.middle.1, self.whole.1)), zoom, ..self }
    }

    /// How large the whole picture is when the frame is `across` wide.
    pub fn spread(&self, across: f32) -> (f32, f32) {
        let scale = across / (self.whole.0.min(self.whole.1) / self.zoom);
        (self.whole.0 * scale, self.whole.1 * scale)
    }

    /// Moves the picture under the frame.
    pub fn moved(self, by: (f32, f32), across: f32) -> Self {
        let (width, height) = self.spread(across);
        Self { middle: (self.middle.0 - by.0 / width, self.middle.1 - by.1 / height), ..self }.inside()
    }

    /// What is at `around`, measured from the middle of the frame, stays where it is.
    pub fn zoomed(self, zoom: f32, around: (f32, f32), across: f32) -> Self {
        let zoom = zoom.clamp(1., CLOSEST);
        let (before, after) = (self.spread(across), Self { zoom, ..self }.spread(across));
        let middle = (
            self.middle.0 + around.0 / before.0 - around.0 / after.0,
            self.middle.1 + around.1 / before.1 - around.1 / after.1,
        );
        Self { middle, zoom, ..self }.inside()
    }

    /// How close it is, from 0 to 1 as on a slider. Each step there makes the picture larger by the same share.
    pub fn closeness(&self) -> f32 {
        self.zoom.log(CLOSEST)
    }

    /// The zoom for that.
    pub fn zoom_at(closeness: f32) -> f32 {
        CLOSEST.powf(closeness)
    }

    /// The whole picture around the frame, which nothing makes larger.
    pub fn whole(self) -> Self {
        Self { zoom: 1., ..self }.inside()
    }

    /// The same part of a larger or smaller version of the picture: its corner, and how wide it is.
    pub fn of(&self, width: u32, height: u32) -> (u32, u32, u32) {
        let side = (width.min(height) as f32 / self.zoom).round().max(1.);
        let start =
            |middle: f32, whole: u32| (middle * whole as f32 - side / 2.).round().clamp(0., whole as f32 - side);
        (start(self.middle.0, width) as u32, start(self.middle.1, height) as u32, side as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_frame_never_leaves_the_picture() {
        let cut = Cut::start(4000, 3000, None);
        assert_eq!((cut.middle, cut.zoom), ((0.5, 0.5), 1.));
        assert_eq!(cut.of(4000, 3000), (500, 0, 3000));
        // Pulled far to the right, its left edge stops at the frame.
        assert_eq!(cut.moved((9000., 50.), 250.).of(4000, 3000), (0, 0, 3000));
        // The same part of a smaller version.
        assert_eq!(cut.moved((-9000., 0.), 250.).of(1600, 1200), (400, 0, 1200));
        assert_eq!(cut.zoomed(99., (0., 0.), 250.).zoom, CLOSEST);
        assert_eq!(Cut::start(3000, 4000, None).of(3000, 4000), (0, 100, 3000));
    }

    #[test]
    fn what_is_under_the_pointer_stays_there() {
        let cut = Cut::start(4000, 3000, None);
        // The part of the picture that lies 40 to the right of the middle of the frame and 30 below it.
        let under = |cut: Cut| {
            let (width, height) = cut.spread(250.);
            (cut.middle.0 + 40. / width, cut.middle.1 + 30. / height)
        };
        let (before, after) = (under(cut), under(cut.zoomed(2.5, (40., 30.), 250.)));
        assert!((before.0 - after.0).abs() < 1e-3 && (before.1 - after.1).abs() < 1e-3, "{before:?} {after:?}");
    }

    #[test]
    fn it_starts_close_to_a_face() {
        let face = Face { x: 0.7, y: 0.2, width: 0.1, height: 0.15 };
        let (left, top, side) = Cut::start(4000, 3000, Some(face)).of(4000, 3000);
        // The face is 450 pixels high, in the middle of a frame twice as large.
        assert_eq!((left, top, side), (2550, 375, 900));
    }
}
