//! What the sky behind everything else shows, and about what it looks like. That is there at once, until there is a picture
//! of it, and it stays where nothing can draw one.

use gpui_kit::prelude::*;
use gpui_kit::{Div, Pixels, Rgba, div, linear_color_stop, linear_gradient, px};
use hub_dates::sun_height;
use hub_sky::Weather;
use hub_views::weather::timestamp;

/// The distance of the glass from the sides of the sky.
pub const ASIDE_GLASS: Pixels = px(12.);

/// What to show.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub place: (f64, f64),
    /// In seconds since 1970.
    pub moment: f64,
    pub weather: Weather,
    /// Somebody goes through time.
    pub moves: bool,
    /// The height of the glass at the bottom, its distance from the sides, and how round it is.
    pub glass: Option<(Pixels, Pixels, Pixels)>,
    /// How far down the horizon is, from 0 to 1.
    pub horizon: f32,
    /// The glass holds the table, and takes nearly all of the window.
    pub has_table: bool,
}

impl Look {
    /// The colours at the top of the sky and at its lower end.
    fn air(&self) -> [Rgba; 2] {
        // The height of the sun, the top of the sky and its lower end.
        const AIR: [(f64, u32, u32); 6] = [
            (-14., 0x0a1024, 0x1d2742),
            (-6., 0x24366b, 0x55618f),
            (-1., 0x4a5b98, 0xd9a08e),
            (6., 0x4d72b0, 0xdcc3a6),
            (20., 0x4a78b8, 0xa9c8e2),
            (60., 0x4376b8, 0x9cc4e6),
        ];
        let height = sun_height(timestamp(self.moment), self.place.0, self.place.1);
        let at = AIR.partition_point(|(from, ..)| *from < height).clamp(1, AIR.len() - 1);
        let ((from, top, low), (to, next_top, next_low)) = (AIR[at - 1], AIR[at]);
        let far = ((height - from) / (to - from)).clamp(0., 1.) as f32;
        let closed = self.weather.low.max(self.weather.fog);
        [(top, next_top), (low, next_low)].map(|(a, b)| {
            let clear = mix(gpui_kit::rgb(a), gpui_kit::rgb(b), far);
            let light = (clear.r + clear.g + clear.b) / 3. * 0.85;
            let grey = Rgba { r: light * 0.94, g: light, b: light * 1.07, a: 1. };
            mix(clear, grey, closed.powi(2))
        })
    }

    /// The sky without its clouds, and the glass on it.
    pub fn drawn(&self) -> Div {
        let [top, low] = self.air();
        div()
            .absolute()
            .inset_0()
            .bg(linear_gradient(180., linear_color_stop(top, 0.), linear_color_stop(low, 0.9)))
            .children(self.glass.map(|(high, aside, round)| pane(high, aside, round)))
    }

    /// The same for a picture that has only the sky in it.
    pub fn without_glass(self) -> Self {
        Self { glass: None, has_table: false, ..self }
    }
}

/// The glass where nothing can draw a real one.
pub fn pane(high: Pixels, aside: Pixels, round: Pixels) -> Div {
    let glass = div().absolute().left(aside).right(aside).bottom(aside).h(high).rounded(round);
    glass.bg(gpui_kit::black().opacity(0.5))
}

fn mix(a: Rgba, b: Rgba, far: f32) -> Rgba {
    let mix = |a: f32, b: f32| a + (b - a) * far;
    Rgba { r: mix(a.r, b.r), g: mix(a.g, b.g), b: mix(a.b, b.b), a: 1. }
}
