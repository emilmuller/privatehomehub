mod climate;
mod falling;
mod frost;
mod plants;
mod scene;
mod sky;
mod weather;

use std::{collections::HashMap, sync::Arc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, Context, Global, Hsla, Pixels, RenderImage, Size, SpringAnimation, SpringConfig,
    Subscription, Task, Window, WindowId, div, ease_in_out, img, linear_color_stop, linear_gradient, px,
};

pub use scene::Frame;
pub use sky::{Place, Sky};
pub use weather::Weather;

use crate::{
    ActiveStyle, Style,
    style::{self, ActiveStyleGlobal, Outside},
};

/// What is behind the whole window: the house, under the sky that is outside right now. On most pages it is out of
/// focus, so that the page comes first.
pub struct Backdrop {
    window: WindowId,
    lit: bool,
    clear: bool,
    pictures: Option<Pictures>,
    /// What the pictures were painted for.
    size: Size<Pixels>,
    dark: bool,
    painting: Task<()>,
    _subscriptions: [Subscription; 3],
}

struct Pictures {
    scene: Arc<RenderImage>,
    lights: Arc<RenderImage>,
}

/// The picture out of focus, for whatever is made of glass.
pub(crate) struct Glazed {
    pub picture: Arc<RenderImage>,
    /// How large the picture is in the window.
    pub size: Size<Pixels>,
}

/// By window. Windows without a picture have plain glass.
#[derive(Default)]
pub(crate) struct Frosted(pub HashMap<WindowId, Glazed>);

impl Global for Frosted {}

/// How often the sky is painted again.
const REPAINT: Duration = Duration::from_secs(5 * 60);
/// Somebody who changes the size of the window is not done yet.
const STILL_RESIZING: Duration = Duration::from_millis(140);
/// More than this nobody sees, because everything in the picture is soft.
const SHARPEST: f32 = 2560.;
/// A calm one, because all of the window changes.
const FOCUS: SpringConfig = SpringConfig::new(420., 41., 1.);

impl Backdrop {
    pub fn new(lit: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscriptions = [
            cx.observe_window_bounds(window, |this, window, cx| {
                if this.size != window.viewport_size() {
                    this.paint(STILL_RESIZING, window, cx);
                }
            }),
            cx.observe_global_in::<Outside>(window, |this, window, cx| this.paint(Duration::ZERO, window, cx)),
            cx.observe_global_in::<ActiveStyleGlobal>(window, |this, window, cx| {
                if this.dark != cx.style().dark {
                    this.paint(Duration::ZERO, window, cx);
                }
            }),
        ];
        let id = window.window_handle().window_id();
        cx.on_release(move |_, cx| {
            if let Some(old) = cx.default_global::<Frosted>().0.remove(&id) {
                cx.drop_image(old.picture, None);
            }
        })
        .detach();
        let mut this = Self {
            window: id,
            lit,
            clear: true,
            pictures: None,
            size: Size::default(),
            dark: cx.style().dark,
            painting: Task::ready(()),
            _subscriptions: subscriptions,
        };
        this.paint(Duration::ZERO, window, cx);
        this
    }

    pub fn turn_lights(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.lit != on {
            self.lit = on;
            cx.notify();
        }
    }

    /// Brings the house into focus, or takes it out of it.
    pub fn focus(&mut self, clear: bool, cx: &mut Context<Self>) {
        if self.clear != clear {
            self.clear = clear;
            cx.notify();
        }
    }

    /// Paints the house after a moment, and from then on whenever the light outside has changed.
    fn paint(&mut self, wait: Duration, window: &mut Window, cx: &mut Context<Self>) {
        let renderer = cx.svg_renderer();
        self.painting = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(wait).await;
            loop {
                let asked = this.update_in(cx, |this, window, cx| {
                    // The sun may have gone down in the meantime.
                    style::apply(window.appearance(), cx);
                    let style = cx.style();
                    this.dark = style.dark;
                    (window.viewport_size(), window.scale_factor(), style, Outside::get(cx))
                });
                let Ok((size, scale, style, outside)) = asked else { break };
                let renderer = renderer.clone();
                let painted: Task<gpui_kit::Result<_>> = cx.background_executor().spawn(async move {
                    let (width, height) = (size.width.as_f32(), size.height.as_f32());
                    let frame = Frame::window(f64::from(width), f64::from(height));
                    let sky = Sky::now(outside).for_app(style.dark);
                    let detail = scale.min(SHARPEST / width.max(height));
                    let paint = |svg: String| {
                        renderer.render_single_frame(svg.as_bytes(), detail / gpui_kit::SMOOTH_SVG_SCALE_FACTOR)
                    };
                    let scene = paint(scene::scene(&sky, &frame))?;
                    let lights = paint(scene::lights(&sky, &frame))?;
                    let picture = frost::frost(&scene, &lights, style.colors.mist);
                    Ok((Pictures { scene, lights }, Glazed { picture, size }))
                });
                let shown = match painted.await {
                    Ok((pictures, frosted)) => this.update(cx, |this, cx| this.show(pictures, frosted, cx)),
                    Err(error) => {
                        tracing::error!(%error, "the house could not be drawn");
                        Ok(())
                    }
                };
                if shown.is_err() {
                    break;
                }
                cx.background_executor().timer(REPAINT).await;
            }
        });
    }

    fn show(&mut self, new: Pictures, frosted: Glazed, cx: &mut Context<Self>) {
        self.size = frosted.size;
        if let Some(old) = self.pictures.replace(new) {
            cx.drop_image(old.scene, None);
            cx.drop_image(old.lights, None);
        }
        if let Some(old) = cx.default_global::<Frosted>().0.insert(self.window, frosted) {
            cx.drop_image(old.picture, None);
        }
        cx.refresh_windows();
    }
}

impl Render for Backdrop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let size = window.viewport_size();
        let sky = Sky::now(Outside::get(cx)).for_app(style.dark);
        let [top, _, low] = scene::air(&sky);
        let behind = div().absolute().inset_0().overflow_hidden().bg(linear_gradient(
            180.,
            linear_color_stop(top, 0.),
            linear_color_stop(low, 0.8),
        ));
        let Some(pictures) = &self.pictures else { return behind.into_any_element() };

        let lit = self.lit;
        let lights = img(pictures.lights.clone()).absolute().inset_0().size_full().with_animation(
            ("lights", usize::from(lit)),
            Animation::new(Duration::from_millis(900)).with_easing(ease_in_out),
            move |lights, t| lights.opacity(if lit { t } else { 1. - t }),
        );
        let scene = img(pictures.scene.clone()).size_full();
        let falling = falling::falling(&sky, window.is_window_active());
        let veils = veils(&style);
        let frosted =
            cx.try_global::<Frosted>().and_then(|all| all.0.get(&self.window)).map(|frosted| frosted.picture.clone());

        let focus = SpringAnimation::new(FOCUS).to(if self.clear { 0.0_f32 } else { 1.0 });
        let window = div().absolute().inset_0().overflow_hidden().with_spring("focus", focus, move |this, t| {
            // Out of focus also means a step closer, but only a small one.
            let step = 0.02 * t;
            let near = |length: Pixels| length * -step;
            this.when(t < 0.995, |this| {
                this.child(
                    div()
                        .absolute()
                        .left(near(size.width))
                        .right(near(size.width))
                        .top(near(size.height))
                        .bottom(near(size.height))
                        .child(scene)
                        .child(lights),
                )
                .children(falling)
                .children(veils)
            })
            .when_some(frosted.filter(|_| t > 0.005), |this, frosted| {
                // The very edge of a stretched picture is half see-through, so it goes outside.
                this.child(div().absolute().inset(px(-4.)).child(img(frosted).size_full()).opacity(t.min(1.)))
            })
        });
        behind
            .child(div().absolute().inset_0().child(window).with_animation(
                "arrive",
                Animation::new(Duration::from_millis(350)).with_easing(ease_in_out),
                |this, t| this.opacity(t),
            ))
            .into_any_element()
    }
}

/// Words lie on the left of the picture and in the title bar. These make sure that they read well.
fn veils(style: &Style) -> [gpui_kit::Div; 2] {
    let mist = Hsla { a: 1., ..style.colors.mist };
    let over = |angle, from: f32, reach| {
        div().absolute().inset_0().bg(linear_gradient(
            angle,
            linear_color_stop(mist.opacity(from), 0.),
            linear_color_stop(mist.opacity(0.), reach),
        ))
    };
    if style.dark {
        [over(90., 0.42, 0.5), over(180., 0.25, 0.28)]
    } else {
        [over(90., 0.6, 0.5), over(180., 0.35, 0.28)]
    }
}
