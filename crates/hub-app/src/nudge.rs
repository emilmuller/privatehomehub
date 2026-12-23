//! Getting somebody's attention, also while the app is behind other windows: a small card of glass in the corner of the
//! screen, like the ones the system shows, but one of ours, so that it can stay until it is no longer true.

use std::{rc::Rc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, AnyWindowHandle, App, Bounds, Context, DisplayId, Global, Hsla, Pixels, Role,
    SharedString, Task, Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, point, px,
    size,
};
use hub_ui::{
    ActiveStyle, Button, FLOATING_SHADOW, Icon, StyledText, floating_glass,
    motion::{PAGE, settle},
    remove_system_shadow,
};

type Then = Rc<dyn Fn(&mut App)>;

/// Something worth looking up for.
#[derive(Clone)]
pub struct Nudge {
    /// Another one with the same id takes its place, and [`take_back`] finds it.
    pub id: SharedString,
    pub icon: Icon,
    /// The color of what it is about, or lamplight.
    pub color: Option<Hsla>,
    pub title: SharedString,
    /// Asked again from time to time, because `in 5 minutes` does not stay true.
    pub words: Rc<dyn Fn() -> SharedString>,
    /// How long it stays if nobody does anything.
    pub stays: Duration,
    /// What a click on it does. The window of the app comes to the front first.
    pub open: Then,
    /// A second thing to do without opening the app, such as being told again later.
    pub or: Option<(SharedString, Then)>,
}

const WIDTH: Pixels = px(372.);
const HEIGHT: Pixels = px(112.);
/// Room for the shadow. Cards on top of each other share it, so that none covers another.
const AROUND: Pixels = FLOATING_SHADOW;
/// More than this at once is noise. The others wait for a free place.
const MOST: usize = 4;

/// What is on the screen, by place, from the bottom up.
#[derive(Default)]
struct Shown {
    places: [Option<Place>; MOST],
    waiting: Vec<Nudge>,
}

struct Place {
    id: SharedString,
    /// Drops the window with it, also one that is still opening.
    window: Option<AnyWindowHandle>,
    _opening: Task<()>,
}

impl Global for Shown {}

/// The window of the app itself.
pub(crate) struct AppWindow(pub Option<AnyWindowHandle>);

impl Global for AppWindow {}

pub fn nudge(nudge: Nudge, cx: &mut App) {
    take_back(&nudge.id, cx);
    let shown = cx.default_global::<Shown>();
    let Some(free) = shown.places.iter().position(Option::is_none) else {
        shown.waiting.push(nudge);
        return;
    };
    let id = nudge.id.clone();
    let options = options(free, cx);
    // Without the usual root, which would fill the corners around the glass.
    let opening = cx.open_window(options, move |window, cx| {
        remove_system_shadow(window);
        cx.new(|cx| Card::new(nudge, cx))
    });
    let opening = cx.spawn(async move |cx| match opening.await {
        Ok(window) => cx.update(|cx| {
            if let Some(place) = &mut cx.default_global::<Shown>().places[free] {
                place.window = Some(window.into());
            }
        }),
        Err(error) => tracing::warn!(%error, "a nudge could not be shown"),
    });
    cx.default_global::<Shown>().places[free] = Some(Place { id, window: None, _opening: opening });
}

/// It is no longer true, or somebody has seen to it.
pub fn take_back(id: &str, cx: &mut App) {
    let shown = cx.default_global::<Shown>();
    shown.waiting.retain(|nudge| nudge.id != id);
    let Some(place) = shown.places.iter_mut().find(|place| place.as_ref().is_some_and(|place| place.id == id)) else {
        return;
    };
    let window = place.take().and_then(|place| place.window);
    let next = (!shown.waiting.is_empty()).then(|| shown.waiting.remove(0));
    if let Some(window) = window {
        // The window may be the one that asks.
        cx.defer(move |cx| drop(window.update(cx, |_, window, _| window.remove_window())));
    }
    if let Some(next) = next {
        nudge(next, cx);
    }
}

/// Which ones there are, whether on the screen or still waiting.
pub fn nudges(cx: &mut App) -> Vec<SharedString> {
    let shown = cx.default_global::<Shown>();
    let places = shown.places.iter().flatten().map(|place| place.id.clone());
    places.chain(shown.waiting.iter().map(|nudge| nudge.id.clone())).collect()
}

/// Takes all of them away, so that nobody reads what was meant for somebody else.
pub(crate) fn hush(cx: &mut App) {
    cx.default_global::<Shown>().waiting.clear();
    for id in nudges(cx) {
        take_back(&id, cx);
    }
}

fn options(place: usize, cx: &App) -> WindowOptions {
    let display = cx.primary_display();
    let screen = display.as_ref().map_or_else(Bounds::default, |display| display.visible_bounds());
    let whole = size(WIDTH + AROUND * 2., HEIGHT + AROUND * 2.);
    let up = (HEIGHT + AROUND) * place as f32;
    let origin = point(screen.right() - whole.width, screen.bottom() - whole.height - up);
    let display_id: Option<DisplayId> = display.map(|display| display.id());
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds { origin, size: whole })),
        titlebar: None,
        // Whoever is typing somewhere else goes on doing that.
        focus: false,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        display_id,
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    }
}

struct Card {
    nudge: Nudge,
    under_pointer: bool,
    _clock: Task<()>,
}

impl Card {
    fn new(nudge: Nudge, cx: &mut Context<Self>) -> Self {
        const STEP: Duration = Duration::from_secs(1);
        let clock = cx.spawn(async move |this, cx| {
            let mut left = Duration::ZERO;
            loop {
                cx.background_executor().timer(STEP).await;
                let there = this.update(cx, |this: &mut Self, cx| {
                    // Nobody likes what they are reading to go away.
                    if !this.under_pointer {
                        left += STEP;
                    }
                    if left >= this.nudge.stays {
                        let id = this.nudge.id.clone();
                        cx.defer(move |cx| take_back(&id, cx));
                    }
                    cx.notify();
                });
                if there.is_err() {
                    return;
                }
            }
        });
        Self { nudge, under_pointer: false, _clock: clock }
    }
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let radius = style.metrics.card_radius;
        let color = self.nudge.color.unwrap_or(c.accent);
        let Nudge { id, open, or, .. } = self.nudge.clone();

        let close = {
            let id = id.clone();
            Button::icon_only("close", Icon::Close, "Close").on_click(move |_, _, cx| {
                cx.stop_propagation();
                take_back(&id, cx);
            })
        };
        let or = or.map(|(label, then)| {
            let id = id.clone();
            Button::new("or", label).on_click(move |_, _, cx| {
                cx.stop_propagation();
                take_back(&id, cx);
                then(cx);
            })
        });
        let sign = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(42.))
            .rounded(px(13.))
            .bg(color.opacity(if style.dark { 0.26 } else { 0.16 }))
            .text_color(color)
            .child(self.nudge.icon.size(px(21.)));
        let card = div()
            .id("nudge")
            .role(Role::Alert)
            .aria_label(self.nudge.title.clone())
            .relative()
            .flex()
            .flex_col()
            .justify_center()
            .w(WIDTH)
            .h(HEIGHT)
            .px(px(16.))
            .rounded(radius)
            .cursor_pointer()
            .on_hover(cx.listener(|this, over, _, cx| {
                this.under_pointer = *over;
                cx.notify();
            }))
            .on_click(move |_, _, cx| {
                take_back(&id, cx);
                show_app(cx);
                open(cx);
            })
            .child(floating_glass(radius))
            .child(
                div().relative().flex().items_center().gap(px(14.)).child(sign).child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(3.))
                        .child(
                            div()
                                .pr(px(22.))
                                .text_body(&style)
                                .text_strong(&style)
                                .truncate()
                                .child(self.nudge.title.clone()),
                        )
                        .child(div().text_caption(&style).truncate().child((self.nudge.words)()))
                        .children(or.map(|or| div().flex().pt(px(5.)).child(or))),
                ),
            )
            .child(div().absolute().top(px(8.)).right(px(8.)).child(close));
        div()
            .size_full()
            .p(AROUND)
            .font_family(style.text_font.clone())
            .text_body(&style)
            .text_color(c.text)
            .child(card)
            .with_animation("comes-in", Animation::new(PAGE).with_easing(settle), |this, t| {
                this.opacity(t).relative().left(px(28. * (1. - t)))
            })
    }
}

/// Brings the window of the app to the front.
fn show_app(cx: &mut App) {
    if let Some(app) = cx.global::<AppWindow>().0 {
        cx.defer(move |cx| drop(app.update(cx, |_, window, _| window.activate_window())));
    }
}
