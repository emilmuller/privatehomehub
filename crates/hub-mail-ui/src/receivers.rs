//! Who a mail goes to: everybody as a small face with a name, and a place to type more of them.

use std::time::Duration;

use gpui_kit::base::input::{Backspace, IndentInline, MoveDown, MoveUp};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, Role, SharedString, Task, Window, div, px,
};
use hub_app::{Account, online};
use hub_client::protocol::mail::Party;
use hub_ui::{ActiveStyle, Icon, LEAST_FACE, OnGlass, Reachable, StyledText, foremost, glass, high, motion::Appears};
use hub_views::mail;

use crate::who;

pub struct Receivers {
    label: &'static str,
    chosen: Vec<Party>,
    typed: Entity<InputState>,
    /// Whom they may mean.
    offers: Vec<Party>,
    /// The offer that Enter takes.
    at: usize,
    _asks: Option<Task<()>>,
}

pub struct Changed;

impl EventEmitter<Changed> for Receivers {}

impl Receivers {
    pub fn new(label: &'static str, chosen: Vec<Party>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let typed = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&typed, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => this.look(window, cx),
            InputEvent::PressEnter { .. } => match this.offers.get(this.at).cloned() {
                Some(offer) => this.add(offer, window, cx),
                None => this.take_typed(window, cx),
            },
            InputEvent::Blur => {
                this.take_typed(window, cx);
                this.offers.clear();
                cx.notify();
            }
            InputEvent::Focus => cx.notify(),
        })
        .detach();
        Self { label, chosen, typed, offers: Vec::new(), at: 0, _asks: None }
    }

    pub fn chosen(&self) -> &[Party] {
        &self.chosen
    }

    /// What was typed and is nobody yet.
    pub fn left(&self, cx: &App) -> SharedString {
        self.typed.read(cx).value().trim().to_owned().into()
    }

    pub fn set(&mut self, chosen: Vec<Party>, cx: &mut Context<Self>) {
        if self.chosen != chosen {
            self.chosen = chosen;
            cx.notify();
        }
    }

    fn add(&mut self, party: Party, window: &mut Window, cx: &mut Context<Self>) {
        self.offers.clear();
        self._asks = None;
        self.typed.update(cx, |typed, cx| typed.set_value("", window, cx));
        if !self.chosen.iter().any(|one| one.address.eq_ignore_ascii_case(&party.address)) {
            self.chosen.push(party);
            cx.emit(Changed);
        }
        cx.notify();
    }

    /// Makes people out of the addresses that somebody typed or pasted.
    pub fn take_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (found, left) = mail::parties(&self.typed.read(cx).value());
        if found.is_empty() {
            return;
        }
        for party in found {
            self.add(party, window, cx);
        }
        self.typed.update(cx, |typed, cx| typed.set_value(left, window, cx));
    }

    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.typed.read(cx).value().to_string();
        // Behind a comma comes the next one.
        if text.trim_end().ends_with([',', ';']) {
            return self.take_typed(window, cx);
        }
        let beginning = text.trim().to_owned();
        if beginning.is_empty() {
            self.offers.clear();
            self._asks = None;
            return cx.notify();
        }
        let session = Account::session(cx);
        self._asks = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(70)).await;
            let Ok(asked) = this.update(cx, |_, cx| online(cx, async move { session.mail_people(&beginning).await }))
            else {
                return;
            };
            let Ok(found) = asked.await else { return };
            let _ = this.update(cx, |this, cx| {
                let is_new = |party: &Party| !this.chosen.iter().any(|one| one.address == party.address);
                this.offers = found.into_iter().filter(is_new).take(6).collect();
                this.at = 0;
                cx.notify();
            });
        }));
    }

    /// Goes to another offer. Without any, the keys do what they always do.
    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.offers.is_empty() {
            return;
        }
        cx.stop_propagation();
        self.at = (self.at as isize + by).rem_euclid(self.offers.len() as isize) as usize;
        cx.notify();
    }

    fn chip(&self, index: usize, party: &Party, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let name = party.called().to_owned();
        let address = party.address.clone();
        let remove = div()
            .id(("remove", index))
            .role(Role::Button)
            .aria_label(format!("Remove {name}"))
            .flex()
            .items_center()
            .justify_center()
            .size(px(18.))
            .rounded_full()
            .hover(|this| this.bg(c.subtle_pressed))
            .child(Icon::Close.size(px(10.)).text_color(c.text_secondary))
            .reachable(cx)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.chosen.retain(|one| one.address != address);
                cx.emit(Changed);
                cx.notify();
            }));
        div()
            .id(SharedString::from(party.address.clone()))
            .flex()
            .flex_none()
            .max_w(px(280.))
            .items_center()
            .gap(px(7.))
            .h(high(32.))
            .pl(px(2.))
            .pr(px(6.))
            .rounded_full()
            .bg(c.control)
            .border_1()
            .border_color(c.control_border)
            .child(who::avatar(party, LEAST_FACE))
            .child(div().min_w_0().truncate().text_body(&style).child(name))
            .child(remove)
            .into_any_element()
    }

    fn list(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.offers.is_empty() {
            return None;
        }
        let style = cx.style();
        let c = &style.colors;
        let rows = self.offers.iter().enumerate().map(|(index, party)| {
            let (offer, name) = (party.clone(), party.called().to_owned());
            div()
                .id(("offer", index))
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(10.))
                .py(px(6.))
                .rounded(style.metrics.control_radius)
                .when(index == self.at, |this| this.bg(c.subtle_hover))
                .hover(|this| this.bg(c.subtle_hover))
                // Before the field loses the focus and takes what was typed.
                .on_mouse_down(
                    gpui_kit::MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        window.prevent_default();
                        this.add(offer.clone(), window, cx);
                    }),
                )
                .child(who::avatar(party, px(28.)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().text_body(&style).child(name))
                        .when(party.called() != party.address, |this| {
                            this.child(div().truncate().text_caption(&style).child(party.address.clone()))
                        }),
                )
        });
        let list = div()
            .occlude()
            .w(px(340.))
            .p(px(4.))
            .rounded(px(12.))
            .on_glass(glass(px(12.)).thick(0.6))
            .children(rows.collect::<Vec<_>>())
            .fades_out("offers");
        let place = div().absolute().top(px(34.)).left(px(48.)).child(list);
        Some(foremost(place, 1).into_any_element())
    }
}

impl Focusable for Receivers {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.typed.focus_handle(cx)
    }
}

impl Render for Receivers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let chips: Vec<_> = self.chosen.iter().enumerate().map(|(index, party)| self.chip(index, party, cx)).collect();
        let typed = self.typed.clone();
        let input = Input::new(&self.typed)
            .appearance(false)
            .bordered(false)
            .focus_bordered(false)
            .aria_label(self.label)
            .px(px(0.))
            .py(px(0.))
            .letters(style.metrics.body);
        div()
            .id(self.label)
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .items_start()
            .gap(px(8.))
            .py(px(5.))
            .on_click(move |_, window, cx| typed.update(cx, |typed, cx| typed.focus(window, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.step(1, cx)))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.step(-1, cx)))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                if let Some(offer) = this.offers.get(this.at).cloned() {
                    cx.stop_propagation();
                    this.add(offer, window, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &Backspace, _, cx| {
                if this.typed.read(cx).value().is_empty() && this.chosen.pop().is_some() {
                    cx.stop_propagation();
                    cx.emit(Changed);
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex_none()
                    .w(px(40.))
                    .h(high(26.))
                    .flex()
                    .items_center()
                    .text_body(&style)
                    .text_color(style.colors.text_secondary)
                    .child(self.label),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(px(5.))
                    .children(chips)
                    .child(div().flex_1().min_w(px(140.)).h(high(26.)).flex().items_center().child(input)),
            )
            .children(self.list(cx))
    }
}
