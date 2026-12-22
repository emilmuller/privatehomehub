mod climate;
mod plants;
mod scene;
mod sky;

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{Animation, AnimationExt, Context, ObjectFit, RenderImage, Task, Window, div, ease_in_out, img, px};

pub use scene::Frame;
pub use sky::{Place, Sky};

/// The house. Sky, season and land are the ones outside, and its lights go on when somebody comes home.
pub struct House {
    frame: Frame,
    lit: bool,
    pictures: Option<Pictures>,
    _keep_time: Task<()>,
}

struct Pictures {
    scene: Arc<RenderImage>,
    lights: Arc<RenderImage>,
}

/// How often the sky is painted again.
const REPAINT: Duration = Duration::from_secs(5 * 60);

impl House {
    /// `place` is where the home is. Without it, the time zone of this device says enough.
    pub fn new(frame: Frame, lit: bool, place: Option<Place>, cx: &mut Context<Self>) -> Self {
        let renderer = cx.svg_renderer();
        let keep_time = cx.spawn(async move |this, cx| {
            loop {
                let renderer = renderer.clone();
                let painted = cx.background_executor().spawn(async move {
                    let sky = Sky::now(place);
                    let paint = |svg: String| renderer.render_single_frame(svg.as_bytes(), 1.0);
                    let scene = paint(scene::scene(&sky, &frame))?;
                    paint(scene::lights(&sky, &frame)).map(|lights| Pictures { scene, lights })
                });
                match painted.await {
                    Ok(pictures) => {
                        let shown = this.update(cx, |this, cx| {
                            if let Some(old) = this.pictures.replace(pictures) {
                                cx.drop_image(old.scene, None);
                                cx.drop_image(old.lights, None);
                            }
                            cx.notify();
                        });
                        if shown.is_err() {
                            break;
                        }
                    }
                    Err(error) => tracing::error!(%error, "the house could not be drawn"),
                }
                cx.background_executor().timer(REPAINT).await;
            }
        });
        Self { frame, lit, pictures: None, _keep_time: keep_time }
    }

    /// Beside a form: tall, with the house in the middle.
    pub fn portrait() -> Frame {
        Frame { width: 760.0, height: 980.0, stage: 760.0, house_at: 0.5, house_width: 400.0, ground: 0.79 }
    }

    /// Across the top of a page: wide, with the house to the right and room for words on the left.
    pub fn banner() -> Frame {
        Frame { width: 1700.0, height: 250.0, stage: 640.0, house_at: 0.87, house_width: 212.0, ground: 0.84 }
    }

    pub fn turn_lights(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.lit != on {
            self.lit = on;
            cx.notify();
        }
    }

    fn is_wide(&self) -> bool {
        self.frame.width > self.frame.height
    }
}

impl Render for House {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let wide = self.is_wide();
        let width = px(self.frame.width as f32);
        let layer = |picture: &Arc<RenderImage>| {
            let picture = img(picture.clone()).object_fit(ObjectFit::Cover).absolute().top_0().h_full();
            // A wide picture keeps its right side, where the house is, and is cut off on the left.
            if wide { picture.right_0().w(width) } else { picture.left_0().w_full() }
        };
        let lit = self.lit;
        div().relative().size_full().overflow_hidden().children(self.pictures.as_ref().map(|pictures| {
            div()
                .size_full()
                .child(layer(&pictures.scene))
                .child(layer(&pictures.lights).with_animation(
                    ("lights", usize::from(lit)),
                    Animation::new(Duration::from_millis(900)).with_easing(ease_in_out),
                    move |lights, t| lights.opacity(if lit { t } else { 1.0 - t }),
                ))
                .with_animation(
                    "arrive",
                    Animation::new(Duration::from_millis(350)).with_easing(ease_in_out),
                    |house, t| house.opacity(t),
                )
        }))
    }
}
