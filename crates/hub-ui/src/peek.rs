use std::{rc::Rc, time::Duration};

use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Bounds, Context, ElementId, KeystrokeEvent, MouseDownEvent, Pixels, Role, SharedString,
    Subscription, Task, WeakEntity, Window, anchored, canvas, div, point, px, size,
};

use crate::{
    ActiveStyle,
    choose::is_menu_open,
    flyout::{APART, sheet},
    focus::KeyboardFocus,
    in_front::in_front,
    motion::{Appears, Opener},
    on_photo::on_glass,
};

/// How long the pointer rests on something before the card comes. Whoever only passes by should not see it.
const REST: Duration = Duration::from_millis(400);
/// Enough to get from what opened it to the card.
const WAY: Duration = Duration::from_millis(220);

/// Something small that says more about itself on a card: when the pointer rests on it, with a click, or from the
/// keyboard. The card can have buttons. It goes away when the pointer leaves both. After a click it stays until somebody
/// clicks elsewhere or presses Escape.
#[derive(IntoElement)]
pub struct Peek {
    id: ElementId,
    label: SharedString,
    trigger: AnyElement,
    card: Rc<Card>,
}

type Card = dyn Fn(&Close, &mut Window, &mut App) -> AnyElement;

/// Closes the card, for a button on it that leads somewhere else.
#[derive(Clone)]
pub struct Close(WeakEntity<Peeking>);

impl Close {
    pub fn now(&self, cx: &mut App) {
        let _ = self.0.update(cx, |peeking, cx| peeking.close(cx));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Closed,
    /// As long as the pointer is there.
    Glance,
    /// Until somebody closes it.
    Kept,
}

struct Peeking {
    stage: Stage,
    is_over_trigger: bool,
    is_over_card: bool,
    trigger: Bounds<Pixels>,
    _next: Option<Task<()>>,
    _escape: Option<Subscription>,
}

impl Peeking {
    fn open(&mut self, stage: Stage, window: &mut Window, cx: &mut Context<Self>) {
        self._next = None;
        if self.stage == stage {
            return;
        }
        self.stage = stage;
        if self._escape.is_none() {
            let window_id = window.window_handle().window_id();
            let this = cx.weak_entity();
            self._escape = Some(cx.intercept_keystrokes(move |event: &KeystrokeEvent, window, cx| {
                let is_ours = window.window_handle().window_id() == window_id && !is_menu_open(window, cx);
                if is_ours && event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    let _ = this.update(cx, |this, cx| this.close(cx));
                }
            }));
        }
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self._next = None;
        self._escape = None;
        self.is_over_card = false;
        if self.stage != Stage::Closed {
            self.stage = Stage::Closed;
            cx.notify();
        }
    }

    /// The pointer came or went.
    fn moved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_near = self.is_over_trigger || self.is_over_card;
        let wait = match (self.stage, is_near) {
            (Stage::Closed, true) => REST,
            (Stage::Glance, false) => WAY,
            _ => {
                self._next = None;
                return;
            }
        };
        let front = |cx: &App| cx.active_window().map(|window| window.window_id());
        let before = front(cx);
        self._next = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if is_near {
                    // A window that has come in the meantime, such as from a menu that was over this, is what the pointer
                    // is on now.
                    if front(cx) == before {
                        this.open(Stage::Glance, window, cx);
                    }
                } else if !is_menu_open(window, cx) {
                    this.close(cx);
                }
            });
        }));
    }
}

impl Peek {
    /// `label` is what it is called for those who cannot see it.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, trigger: impl IntoElement) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            trigger: trigger.into_any_element(),
            card: Rc::new(|_, _, _| div().into_any_element()),
        }
    }

    /// Is drawn again every time while it is there, so it should not create entities.
    pub fn card<E: IntoElement>(mut self, card: impl Fn(&Close, &mut Window, &mut App) -> E + 'static) -> Self {
        self.card = Rc::new(move |close, window, cx| card(close, window, cx).into_any_element());
        self
    }
}

impl RenderOnce for Peek {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let focus = KeyboardFocus::of(&self.id, window, cx);
        let peeking = window.use_keyed_state((self.id.clone(), "peeking"), cx, |_, _| Peeking {
            stage: Stage::Closed,
            is_over_trigger: false,
            is_over_card: false,
            trigger: Bounds::default(),
            _next: None,
            _escape: None,
        });
        let (stage, trigger) = (peeking.read(cx).stage, peeking.read(cx).trigger);
        let toggle = window.listener_for(&peeking, |peeking, _: &gpui_kit::ClickEvent, window, cx| {
            cx.stop_propagation();
            match peeking.stage {
                Stage::Kept => peeking.close(cx),
                _ => peeking.open(Stage::Kept, window, cx),
            }
        });
        let over_trigger = window.listener_for(&peeking, |peeking, is_over: &bool, window, cx| {
            peeking.is_over_trigger = *is_over;
            peeking.moved(window, cx);
        });
        let spot = peeking.clone();
        let card = (stage != Stage::Closed).then(|| {
            let close = Close(peeking.downgrade());
            let over_card = window.listener_for(&peeking, |peeking, is_over: &bool, window, cx| {
                peeking.is_over_card = *is_over;
                peeking.moved(window, cx);
            });
            let elsewhere = window.listener_for(&peeking, |peeking, event: &MouseDownEvent, window, cx| {
                // That click says by itself what it wants, and one in a menu belongs to the card.
                if !peeking.trigger.contains(&event.position) && !is_menu_open(window, cx) {
                    peeking.close(cx);
                }
            });
            // It has a ground of its own, also if what opened it lies on a photo.
            let card = on_glass(cx, |cx| {
                sheet(Some(trigger))
                    .id("card")
                    .occlude()
                    .on_hover(over_card)
                    .on_mouse_down_out(elsewhere)
                    // What is under the card has nothing to do with clicks on it.
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child((self.card)(&close, window, cx))
                    .pops_out_of(Opener::at(trigger), "card-opens")
            });
            let place = anchored()
                .attach(trigger, Anchor::BottomCenter)
                .anchor(Anchor::TopCenter)
                .offset(point(px(0.), APART))
                .snap_to_window_with_margin(px(8.));
            in_front(place.child(card), size(px(380.), px(420.)), window)
        });
        div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(self.label)
            .aria_expanded(stage != Stage::Closed)
            .relative()
            .cursor_pointer()
            .track_focus(&focus.handle)
            .on_hover(over_trigger)
            .on_click(toggle)
            .child(self.trigger)
            .child(
                canvas(move |bounds, _, cx| spot.update(cx, |peeking, _| peeking.trigger = bounds), |_, (), _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .children(card)
            .children(focus.ring(px(6.), &style))
    }
}
