//! A page of the assistant's browser that people use themselves. It looks and feels like a page in a browser of their own,
//! while it runs on the hub.

use std::ops::Range;

use gpui_kit::prelude::*;
use gpui_kit::{
    App, Bounds, Context, ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    Keystroke, MouseButton, MouseMoveEvent, Pixels, Point, ScrollEvent, Subscription, Task, UTF16Selection, Window,
    canvas, div, px,
};
use hub_app::{Account, online, passkeys};
use hub_client::{
    Error, passkey_for_website,
    protocol::ai::browser::{Hand, Held, PasskeyAsk},
};
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::watch::{self, AsksPasskey, Watch};

/// How far one line goes for a wheel that counts in lines.
const LINE: f32 = 40.;

pub enum Trouble {
    /// The page is not open any more.
    Gone,
    /// What they did last has not arrived there.
    Lost(Error),
}

impl EventEmitter<Trouble> for OwnHands {}

/// It fills the room that it gets, and the page is laid out for that room.
pub struct OwnHands {
    watch: Entity<Watch>,
    focus: FocusHandle,
    hands: mpsc::UnboundedSender<Hand>,
    /// What is only half written, such as an accent that waits for its letter. The page gets it once it is complete.
    half: String,
    room: Option<(u32, u32)>,
    _sends: Task<()>,
    _hears: [Subscription; 3],
}

impl OwnHands {
    /// `id` is what the page is open for.
    pub fn new(id: Uuid, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let watch = cx.new(|cx| Watch::new(id, cx));
        let gone = cx.subscribe(&watch, |_, _, _: &watch::Gone, cx| cx.emit(Trouble::Gone));
        let asks = cx.subscribe_in(&watch, window, |this, _, AsksPasskey(ask), window, cx| {
            this.get_passkey(ask.clone(), window, cx);
        });
        cx.observe(&watch, |_, _, cx| cx.notify()).detach();
        let (hands, wanted) = mpsc::unbounded_channel();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        // Before anything else hears them, because the page gets all keys while somebody writes there.
        let this = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            let is_taken =
                this.update(cx, |this, cx| this.focus.is_focused(window) && this.hear(&event.keystroke, window, cx));
            if is_taken.unwrap_or_default() {
                cx.stop_propagation();
            }
        });
        Self {
            watch,
            focus,
            hands,
            half: String::new(),
            room: None,
            _sends: Self::send(id, wanted, cx),
            _hears: [gone, asks, keys],
        }
    }

    pub fn page<'a>(&self, cx: &'a App) -> &'a Watch {
        self.watch.read(cx)
    }

    pub fn does(&self, hand: Hand) {
        let _ = self.hands.send(hand);
    }

    /// The system asks them in a window of its own, which says for which website. The page waits for the answer.
    fn get_passkey(&self, ask: PasskeyAsk, window: &Window, cx: &mut Context<Self>) {
        let id = ask.id;
        let Some(keeper) = passkeys::keeper(window) else {
            self.does(Hand::Passkey { id, answer: None });
            return;
        };
        let answer = online(cx, passkey_for_website(keeper, ask));
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| match answer {
                Ok(answer) => this.does(Hand::Passkey { id, answer: Some(answer) }),
                Err(error) => {
                    this.does(Hand::Passkey { id, answer: None });
                    if !passkeys::is_cancelled(&error) {
                        cx.emit(Trouble::Lost(error));
                    }
                }
            })
        })
        .detach();
    }

    /// Everything goes to the hub in the order in which it was done. What happens during one request waits for the next.
    fn send(id: Uuid, mut wanted: mpsc::UnboundedReceiver<Hand>, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            while let Some(first) = wanted.recv().await {
                let mut hands = vec![first];
                while let Ok(next) = wanted.try_recv() {
                    add(&mut hands, next);
                }
                let sent = this.update(cx, |_, cx| {
                    let ai = Account::session(cx).ai();
                    online(cx, async move { ai.use_page(id, &hands).await })
                });
                let Ok(sent) = sent else { return };
                if let Err(error) = sent.await
                    && this.update(cx, |_, cx| cx.emit(Trouble::Lost(error))).is_err()
                {
                    return;
                }
            }
        })
    }

    /// Returns whether the page gets this key. What writes a letter comes as text a moment later, because only the system
    /// knows how the keyboard is laid out.
    fn hear(&mut self, stroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let held = stroke.modifiers;
        let writes = stroke.key_char.as_deref().is_some_and(|text| !text.chars().any(char::is_control));
        // AltGr is Control and Alt on Windows.
        if writes && (!(held.control || held.platform) || held.control && held.alt) {
            return false;
        }
        match (stroke.key.as_str(), held.secondary(cx)) {
            // The way out for whoever uses no mouse, as in other browsers.
            ("f6", _) if held.shift => window.focus_prev(cx),
            ("f6", _) => window.focus_next(cx),
            ("v", true) => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.does(Hand::Write { text });
                }
            }
            ("r", true) | ("f5", _) => self.does(Hand::Reload),
            ("left", _) if held.alt => self.does(Hand::Back),
            (key, _) => {
                let Some(key) = name_of(key) else { return false };
                let held =
                    Held { alt: held.alt, control: held.control || held.platform, command: false, shift: held.shift };
                let text = (key == "Enter").then(|| "\r".to_owned());
                self.press(key.into(), text, held);
            }
        }
        true
    }

    fn press(&self, key: String, text: Option<String>, held: Held) {
        self.does(Hand::Key { key: key.clone(), text, held, is_down: true });
        self.does(Hand::Key { key, text: None, held, is_down: false });
    }

    fn write(&self, text: &str) {
        let mut letters = text.chars();
        match (letters.next(), letters.next()) {
            (None, _) => {}
            // Some fields for codes only listen to keys.
            (Some(letter), None) => {
                let held = Held { shift: letter.is_uppercase(), ..Held::default() };
                self.press(letter.into(), Some(letter.into()), held);
            }
            _ => self.does(Hand::Write { text: text.into() }),
        }
    }

    fn at(&self, position: Point<Pixels>, cx: &App) -> (f32, f32) {
        self.watch.read(cx).spot(position)
    }

    /// A page that is as wide as it is shown has letters of the size that people are used to.
    fn fit(&mut self, room: gpui_kit::Size<Pixels>) {
        let room = (f32::from(room.width).round() as u32, f32::from(room.height).round() as u32);
        if room.0 > 0 && room.1 > 0 && self.room.replace(room) != Some(room) {
            self.does(Hand::Resize { width: room.0, height: room.1 });
        }
    }
}

/// Puts together what only matters at its end, so that a slow connection does not fall behind the pointer.
fn add(hands: &mut Vec<Hand>, next: Hand) {
    match (hands.last_mut(), &next) {
        (Some(Hand::Point { at, drags }), Hand::Point { at: new, drags: also }) if drags == also => *at = *new,
        (Some(Hand::Scroll { at, by }), Hand::Scroll { at: new, by: more }) => {
            (*at, *by) = (*new, (by.0 + more.0, by.1 + more.1));
        }
        _ => hands.push(next),
    }
}

/// What browsers call a key that writes nothing.
fn name_of(key: &str) -> Option<&str> {
    Some(match key {
        "enter" => "Enter",
        "tab" => "Tab",
        "backspace" => "Backspace",
        "delete" => "Delete",
        "escape" => "Escape",
        "left" => "ArrowLeft",
        "right" => "ArrowRight",
        "up" => "ArrowUp",
        "down" => "ArrowDown",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "space" => " ",
        letter if letter.chars().count() == 1 => letter,
        _ => return None,
    })
}

impl Focusable for OwnHands {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Text as the system puts it together from keys, accents and whatever people use to write their language.
impl EntityInputHandler for OwnHands {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let end = self.half.encode_utf16().count();
        Some(UTF16Selection { range: end..end, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.half.is_empty()).then(|| 0..self.half.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        let text = std::mem::take(&mut self.half);
        self.write(&text);
    }

    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, _: &mut Context<Self>) {
        self.half.clear();
        self.write(text);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
        self.half = text.into();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        page: Bounds<Pixels>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        // Where they write is only known to the page. It is mostly where they have clicked.
        let at = window.mouse_position();
        let origin = if page.contains(&at) { at } else { page.center() };
        Some(Bounds { origin, size: gpui_kit::size(px(1.), px(20.)) })
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

impl Render for OwnHands {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (this, focus) = (cx.entity(), self.focus.clone());
        let listens = canvas(
            |_, _, _| {},
            move |bounds, (), window, cx| {
                this.update(cx, |this, _| this.fit(bounds.size));
                window.handle_input(&focus, ElementInputHandler::new(bounds, this), cx);
            },
        );
        let press = |is_down| {
            move |this: &mut Self, at: Point<Pixels>, times: usize, cx: &mut Context<Self>| {
                let times = times.clamp(1, 3) as u8;
                this.does(Hand::Press { at: this.at(at, cx), is_down, times });
            }
        };
        let (down, up) = (press(true), press(false));
        div()
            .id("own-hands")
            .track_focus(&self.focus)
            .role(gpui_kit::Role::Document)
            .aria_label("Web page. Press F6 to leave it.")
            .relative()
            .size_full()
            .cursor_default()
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.does(Hand::Point { at: this.at(event.position, cx), drags: event.dragging() });
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui_kit::MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    down(this, event.position, event.click_count, cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui_kit::MouseUpEvent, _, cx| {
                    up(this, event.position, event.click_count, cx);
                }),
            )
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                let by = event.delta.pixel_delta(px(LINE));
                this.does(Hand::Scroll { at: this.at(event.position, cx), by: (by.x.into(), by.y.into()) });
            }))
            .child(self.watch.clone())
            .child(listens.absolute().inset_0())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_place_of_the_pointer_matters() {
        let mut hands = vec![];
        let point = |x| Hand::Point { at: (x, 0.), drags: false };
        let scroll = |y| Hand::Scroll { at: (1., 1.), by: (0., y) };
        let write = |text: &str| Hand::Write { text: text.into() };
        for hand in [point(1.), point(2.), write("a"), write("b"), scroll(3.), scroll(4.), point(5.)] {
            add(&mut hands, hand);
        }
        assert_eq!(hands, [point(2.), write("a"), write("b"), scroll(7.), point(5.)]);
    }
}
