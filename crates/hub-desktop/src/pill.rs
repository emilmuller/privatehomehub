//! The pill at the edge of the screen that shows what goes on right now, whatever program somebody uses. It comes with
//! everything it says, gets small after a moment so that it hides as little as possible, and is large again under the
//! pointer. It never takes the keys, and nobody sees it in front of a film or on a shared screen.

use std::{
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, AnyWindowHandle, App, Bounds, ClickEvent, Context, Div, ExternalDragPayload,
    FileDragPaths, Font, FontWeight, Global, MouseButton, ObjectFit, Pixels, SharedString, Task, TextRun, WeakEntity,
    Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, font, img, point, px, size,
};
use hub_app::{
    Deed, Front, Line, Live, Shown, all_live, close_live, end_live, is_test_copy, on_live, reveals, when_live,
};
use hub_ui::{
    ActiveStyle, Button, FLOATING_SHADOW, Follows, Icon, Picture, Style, StyledText, drag_picture, floating_sheet,
    glides, hide_from_captures, high, is_screen_taken, keep_on_top,
    motion::{ARRIVE, Leaving, mix, settle, spring},
    never_take_keys, progress_ring, remove_system_shadow, screen_in_use, see_through, share_ring, take_clicks_in,
    window_options,
};

type Then = Rc<dyn Fn(&mut App)>;

const WIDTH: f32 = 420.;
/// The most that are listed at once.
const MOST: usize = 4;
/// The most that are there while it is small.
const SMALL_ONES: usize = 3;
/// How far it is from the taskbar, or from the edge of the screen.
const AWAY: Pixels = px(10.);
/// How often it looks at the clock, and at what is in front.
const LOOK: Duration = Duration::from_millis(500);
/// How long the pointer has to be there, because it often only passes.
const MEANT: Duration = Duration::from_millis(110);
/// How long it stays large after the pointer has left.
const STAYS: Duration = Duration::from_millis(600);

fn row_height() -> f32 {
    high(56.).as_f32()
}

fn small_height() -> f32 {
    high(30.).as_f32()
}

/// The window, for as long as there is something in it.
#[derive(Default)]
struct There {
    pill: Option<(AnyWindowHandle, WeakEntity<Pill>)>,
    is_opening: bool,
    clock: Option<Task<()>>,
}

impl Global for There {}

pub fn init(cx: &mut App) {
    cx.set_global(There::default());
    when_live(look, cx);
}

/// Opens it when something begins, and closes it when there is nothing any more.
fn look(cx: &mut App) {
    let shown = all_live(cx);
    if shown.is_empty() {
        cx.global_mut::<There>().clock = None;
    } else if cx.global::<There>().clock.is_none() {
        let clock = cx.spawn(async |cx| {
            loop {
                cx.background_executor().timer(LOOK).await;
                cx.update(look);
            }
        });
        cx.global_mut::<There>().clock = Some(clock);
    }
    let there = cx.global::<There>();
    let is_seen = !shown.is_empty() && !is_screen_taken();
    match &there.pill {
        None if is_seen && !there.is_opening => open(cx),
        Some((window, pill)) => {
            let (window, pill) = (*window, pill.clone());
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| pill.update(cx, |pill, cx| pill.follow(is_seen, window, cx)));
            });
        }
        None => {}
    }
}

fn open(cx: &mut App) {
    cx.global_mut::<There>().is_opening = true;
    let display = screen_in_use(cx);
    let screen = display.as_ref().map_or_else(Bounds::default, |display| display.visible_bounds());
    let whole = size(px(WIDTH) + FLOATING_SHADOW * 2., px(row_height() * MOST as f32) + FLOATING_SHADOW * 2.);
    let origin = point(screen.center().x - whole.width / 2., screen.bottom() - whole.height + FLOATING_SHADOW - AWAY);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds { origin, size: whole })),
        titlebar: None,
        focus: false,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        display_id: display.map(|display| display.id()),
        window_background: WindowBackgroundAppearance::Transparent,
        ..window_options()
    };
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        remove_system_shadow(window);
        never_take_keys(window);
        see_through(window, cx);
        keep_on_top(true, window);
        // Whoever tries things out wants to see it on a picture, too.
        if !is_test_copy() {
            hide_from_captures(window);
        }
        cx.new(|cx| Pill::new(window, cx))
    });
    cx.spawn(async move |cx| {
        let opened = opening.await;
        cx.update(|cx| {
            let there = cx.global_mut::<There>();
            there.is_opening = false;
            match opened {
                Ok((window, pill)) => there.pill = Some((window, pill.downgrade())),
                Err(error) => tracing::error!(%error, "what goes on cannot be shown"),
            }
            look(cx);
        });
    })
    .detach();
}

struct Pill {
    /// Everything there is, as it was last. The pill keeps it for as long as it takes to close.
    all: Vec<Shown>,
    /// What it showed while it was large, for as long as it takes to get small.
    rows: Vec<Shown>,
    /// Since when the pointer is on it.
    over: Option<Instant>,
    /// Until when it stays large because the pointer was there.
    held: Option<Instant>,
    leaving: Option<Leaving>,
    /// Where clicks are for the pill, which includes its shadow.
    takes_clicks: Option<Bounds<Pixels>>,
    _follows: Follows,
}

impl Pill {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        on_live(cx);
        Self {
            all: vec![],
            rows: vec![],
            over: None,
            held: None,
            leaving: None,
            takes_clicks: None,
            _follows: Style::follow_system(window, cx),
        }
    }

    /// The clock has moved on, or something has changed.
    fn follow(&mut self, is_seen: bool, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if !is_seen {
            self.leaving.get_or_insert_with(Leaving::now);
            return;
        }
        self.leaving = None;
        // The taskbar comes in front of it otherwise, as soon as somebody clicks that.
        keep_on_top(true, window);
        if !self.is_held() {
            let now = Instant::now();
            for Shown { live, .. } in all_live(cx).iter().filter(|one| !one.live.stays && one.large_until <= now) {
                end_live(&live.id, cx);
            }
        }
    }

    fn is_held(&self) -> bool {
        self.over.is_some_and(|since| since.elapsed() >= MEANT) || self.held.is_some_and(|until| Instant::now() < until)
    }

    fn point(&mut self, is_over: bool, cx: &mut Context<Self>) {
        let wait = if is_over {
            self.over = Some(Instant::now());
            MEANT
        } else {
            self.held = self.is_held().then(|| Instant::now() + STAYS);
            self.over = None;
            STAYS
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait + Duration::from_millis(10)).await;
            this.update(cx, |_, cx| cx.notify())
        })
        .detach();
    }

    /// Does something about one of them, and is small again after that. What was only there to offer this is gone then.
    fn does(then: Then, live: &Live, cx: &Context<Self>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<> {
        let (this, ends) = (cx.weak_entity(), (!live.stays).then(|| live.id.clone()));
        move |_, _, cx| {
            if let Some(id) = &ends {
                end_live(id, cx);
            }
            let _ = this.update(cx, |this, cx| {
                (this.over, this.held) = (None, None);
                cx.notify();
            });
            let then = then.clone();
            cx.defer(move |cx| then(cx));
        }
    }

    fn row(shown: &Shown, index: usize, count: usize, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let Live { id, front, says, open, deeds, file, .. } = &shown.live;
        let Line { title, words } = says.line(reveals(cx)).clone();
        let deeds = deeds.iter().enumerate().map(|(index, Deed { name, icon, then })| {
            let id = SharedString::from(format!("{id} {name}"));
            let button = match icon {
                Some(icon) if index > 0 => Button::icon_only(id, *icon, name.clone()),
                Some(icon) => Button::new(id, name.clone()).icon(*icon),
                None => Button::new(id, name.clone()),
            };
            button.small().on_click(Self::does(then.clone(), &shown.live, cx)).into_any_element()
        });
        let deeds: Vec<_> = deeds.collect();
        let closed = {
            let id = id.clone();
            Self::does(Rc::new(move |cx| close_live(&id, cx)), &shown.live, cx)
        };
        let close = Button::icon_only(SharedString::from(format!("{id} close")), Icon::Close, "Dismiss");
        let buttons = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            // A click on one of them is not one on the row.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(deeds)
            .child(close.small().on_click(closed));
        let radius = if count == 1 { row_height() / 2. } else { 14. };
        let line = div()
            .id(id.clone())
            .flex()
            .size_full()
            .items_center()
            .gap(px(12.))
            .pl(px(16.))
            .pr(px(12.))
            .rounded(px(radius))
            .hover(|this| this.bg(c.subtle_hover))
            .on_click(Self::does(open.clone(), &shown.live, cx))
            .when_some(file.clone(), |this, file| {
                let picture = front.clone();
                let label = move |_: &PathBuf, _, window: &mut Window, cx: &mut App| {
                    if let Front::Picture(picture) = &picture {
                        drag_picture(picture, window);
                    }
                    cx.new(|_| Dragged(picture.clone()))
                };
                this.on_drag(file, label).external_drag_payload(|file: &PathBuf, _, _| {
                    let is_folder = file.is_dir();
                    Some(ExternalDragPayload::Files(FileDragPaths::new([(file.clone(), is_folder)])))
                })
            })
            .child(front_of(front, 28., cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_body(&style)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.text)
                            .child(title),
                    )
                    .when(!words.is_empty(), |this| this.child(div().truncate().text_caption(&style).child(words))),
            )
            .child(buttons);
        let around = if count == 1 { px(0.) } else { px(4.) };
        div().h(px(row_height())).p(around).when(index > 0, |this| this.pt(px(0.))).child(line).into_any_element()
    }

    /// What is left while it is small, and how wide that is.
    fn small(all: &[Shown], window: &Window, cx: &App) -> (Div, f32) {
        const SIGN: f32 = 16.;
        const GAP: f32 = 7.;
        const BETWEEN: f32 = 14.;
        const SIDES: f32 = 12.;
        let style = cx.style();
        let font = Font { weight: FontWeight::MEDIUM, ..font(style.text_font.clone()) };
        let mut wide = SIDES * 2.;
        let mut line = div().flex().items_center().justify_center().gap(px(BETWEEN)).text_caption(&style);
        for (index, Shown { live, .. }) in all.iter().filter(|one| one.live.stays).take(SMALL_ONES).enumerate() {
            let words = &live.short;
            let run = TextRun { len: words.len(), font: font.clone(), color: style.colors.text, ..Default::default() };
            let text = window.text_system().shape_line(words.clone(), style.metrics.caption.size, &[run], None);
            wide += SIGN + GAP + text.width.as_f32().ceil() + if index > 0 { BETWEEN } else { 0. };
            line = line.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(GAP))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(style.colors.text)
                    .child(front_of(&live.front, SIGN, cx))
                    .child(words.clone()),
            );
        }
        (line, wide)
    }

    fn take_clicks(&mut self, card: Bounds<Pixels>, target: Bounds<Pixels>, window: &Window) {
        // While it grows it takes what it needs in the end, and while it shrinks, what it still has.
        let takes = card.union(&target).dilate(FLOATING_SHADOW);
        if self.takes_clicks != Some(takes) {
            self.takes_clicks = Some(takes);
            take_clicks_in(takes, window);
        }
    }
}

/// What somebody drags out of the pill, under the pointer.
struct Dragged(Front);

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().opacity(0.85).child(front_of(&self.0, 64., cx))
    }
}

fn front_of(front: &Front, width: f32, cx: &App) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let content = match front {
        Front::Icon(icon) => icon.size(px(width * 0.86)).painted().into_any_element(),
        Front::Emoji(emoji) => Picture::new(emoji).size(px(width * 0.86)).into_any_element(),
        Front::Share(Some(share)) => share_ring(*share, px(width * 0.8), c.accent_text).into_any_element(),
        Front::Share(None) => progress_ring("goes-on", px(width * 0.8), cx).into_any_element(),
        // Wider than it is high, as most of them are.
        Front::Picture(picture) => {
            let (wide, high) = (width * 1.7, width * 1.2);
            let picture = img(picture.clone()).size_full().rounded(px(5.)).object_fit(ObjectFit::Cover);
            let frame = div().flex_none().w(px(wide)).h(px(high)).rounded(px(6.)).border_1().border_color(c.divider);
            return frame.child(picture).into_any_element();
        }
    };
    div().flex().flex_none().items_center().justify_center().size(px(width)).child(content).into_any_element()
}

impl Render for Pill {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let left = match self.leaving {
            None => 1.,
            Some(leaving) => leaving.left(window, cx).unwrap_or_else(|| {
                window.defer(cx, |window, cx| {
                    window.remove_window();
                    cx.global_mut::<There>().pill = None;
                });
                0.
            }),
        };
        if self.leaving.is_none() {
            self.all = all_live(cx);
        }
        let (now, is_held) = (Instant::now(), self.is_held());
        let rows = self.all.iter().filter(|one| is_held || one.large_until > now).take(MOST);
        let rows: Vec<_> = rows.cloned().collect();
        let (small, small_width) = Self::small(&self.all, window, cx);
        // What does not stay ends while it is large.
        let is_large = !rows.is_empty() || !self.all.iter().any(|one| one.live.stays);
        if !rows.is_empty() {
            self.rows = rows;
        }

        let count = self.rows.len().max(1);
        let large = spring("large", if is_large { 1. } else { 0. }, window, cx);
        let rows_height = spring("height", row_height() * count as f32, window, cx);
        let small_width = spring("small", small_width, window, cx);
        let bottom = window.viewport_size().height - FLOATING_SHADOW;
        let middle = window.viewport_size().width / 2.;
        let place = |width: f32, height: f32| Bounds {
            origin: point(middle - px(width / 2.), bottom - px(height)),
            size: size(px(width), px(height)),
        };
        let card = place(mix(small_width, WIDTH, large), mix(small_height(), rows_height, large));
        let target =
            if is_large { place(WIDTH, row_height() * count as f32) } else { place(small_width, small_height()) };
        self.take_clicks(card, target, window);

        let radius = card.size.height.min(px(if count == 1 { row_height() / 2. } else { 18. }));
        let radius = radius.min(card.size.height / 2.);
        let rows: Vec<_> =
            self.rows.clone().iter().enumerate().map(|(index, one)| Self::row(one, index, count, cx)).collect();
        // One of them has gone before the other one comes.
        let (seen_large, seen_small) = (((large - 0.4) / 0.6).max(0.), (1. - large * 2.5).max(0.));
        let rows = (seen_large > 0.).then(|| {
            let list = div().w(px(WIDTH)).flex_none().children(rows);
            div().absolute().inset_0().flex().items_end().justify_center().opacity(seen_large).child(list)
        });
        let small = (seen_small > 0.)
            .then(|| small.absolute().bottom_0().left_0().right_0().h(px(small_height())).opacity(seen_small));
        let style = cx.style();
        let over = cx.listener(|this, is_over: &bool, _, cx| this.point(*is_over, cx));
        let inside = div().absolute().inset_0().overflow_hidden().children(small).children(rows);
        let card = div()
            .id("pill")
            .absolute()
            .left(card.left())
            .top(card.top())
            .w(card.size.width)
            .h(card.size.height)
            .on_hover(move |is_over, window, cx| over(is_over, window, cx))
            .child(floating_sheet(radius, &style))
            .child(inside);
        div()
            .size_full()
            .font_family(style.text_font.clone())
            .text_color(style.colors.text)
            .child(div().size_full().relative().opacity(left).top(px(8. * (1. - left))).child(card).with_animation(
                "comes",
                Animation::new(ARRIVE).with_easing(settle),
                move |this, t| if t < 1. { this.opacity(t).top(px(18. * (1. - t))) } else { this },
            ))
            .child(glides())
    }
}
