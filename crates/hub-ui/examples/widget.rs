//! Two windows that lie on the desktop, made of clear glass that bends the wallpaper. Drag them: they snap to a grid. A
//! click makes one larger or smaller.
//!
//! ```sh
//! cargo run -p hub-ui --example widget
//! HUB_WALLPAPER=photo.jpg cargo run -p hub-ui --example widget    # over that picture, in front of all windows
//! ```

use gpui_kit::prelude::*;
use gpui_kit::{App, Bounds, Context, Pixels, Size, Window, div, point, px};
use hub_ui::{
    ActiveStyle, StyledText,
    on_desktop::{Drag, OnDesktop, Spot, screens},
};

const SMALL: Size<Pixels> = Size { width: px(164.), height: px(164.) };
const WIDE: Size<Pixels> = Size { width: px(346.), height: px(164.) };
const STEP: f32 = 182.;
const AROUND: f32 = 16.;

struct Day {
    pane: Option<OnDesktop>,
}

impl Render for Day {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let rows = [("Dentist", "14:15"), ("Football", "16:30"), ("Movie night", "19:30")];
        div()
            .id("day")
            .size_full()
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .on_click(cx.listener(|this, _, _, cx| {
                let Some(pane) = &this.pane else { return };
                let mut spot = pane.spot(cx);
                spot.bounds.size = if spot.bounds.size == SMALL { WIDE } else { SMALL };
                pane.move_to(spot, cx);
            }))
            .child(div().text_strong(&style).child("Saturday 26"))
            .children(rows.map(|(name, when)| {
                let row = div().flex().justify_between().text_note(&style);
                row.child(name).child(when)
            }))
    }
}

/// The nearest place on a grid.
fn snapped(spot: Spot) -> Spot {
    let along = |at: Pixels| px(((at.as_f32() - AROUND) / STEP).round().max(0.) * STEP + AROUND);
    let origin = point(along(spot.bounds.origin.x), along(spot.bounds.origin.y));
    Spot { bounds: Bounds { origin, ..spot.bounds }, ..spot }
}

fn open(at: (f32, f32), size: Size<Pixels>, cx: &mut App) -> anyhow::Result<()> {
    let Some(screen) = screens(cx).first().copied() else { return Ok(()) };
    let spot = snapped(Spot { screen: screen.id, bounds: Bounds { origin: point(px(at.0), px(at.1)), size } });
    let day = cx.new(|_| Day { pane: None });
    let pane = OnDesktop::open(spot, px(26.), cx, {
        let day = day.clone();
        move |window, _| {
            window.set_window_title("Test copy: widget");
            day
        }
    })?;
    pane.on_drag(
        |drag, _| match drag {
            Drag::Moving(_) => None,
            Drag::Dropped(spot) => {
                tracing::info!(?spot, "dropped");
                Some(snapped(spot))
            }
        },
        cx,
    );
    day.update(cx, |day, _| day.pane = Some(pane));
    Ok(())
}

fn main() {
    tracing_subscriber::fmt().with_max_level(tracing::Level::INFO).init();
    gpui_kit::application().with_assets(hub_ui::Assets).run(|cx| {
        hub_ui::init(cx);
        for (at, size) in [((AROUND, AROUND), WIDE), ((AROUND + STEP * 2., AROUND), SMALL)] {
            if let Err(error) = open(at, size, cx) {
                tracing::error!(%error, "nothing on the desktop");
            }
        }
    });
}
