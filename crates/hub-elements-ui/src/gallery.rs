//! All elements that the AI has saved, the way they look with their own example. People change and delete them here.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Context, Entity, SharedString, Window, div, px};
use hub_app::seen_by;
use hub_client::protocol::screens::Screen;
use hub_ui::{ActiveStyle, Button, Card, Icon, Picked, StyledText, menu, motion::Rise};
use uuid::Uuid;

use crate::{Half, Live, Program, Room, Screens, ask_for_change, ask_to_remove, icon, own};

/// How many there are to see before somebody asks for more.
const FEW: usize = 6;

/// What somebody could ask for who has none yet.
const IDEA: &str = "Design an element that shows my next event with a countdown, and save it";

pub struct Gallery {
    shown: Vec<(Screen, Entity<Live>)>,
    shows_all: bool,
    trouble: Option<SharedString>,
}

impl Gallery {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let screens = Screens::all(cx);
        cx.observe(&screens, |this: &mut Self, _, cx| this.follow(cx)).detach();
        let mut this = Self { shown: vec![], shows_all: false, trouble: None };
        this.follow(cx);
        this
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        let all: Vec<Screen> = Screens::all(cx).read(cx).elements().cloned().collect();
        let mut before = std::mem::take(&mut self.shown);
        for screen in all {
            let same = before.iter().position(|(known, _)| known.id == screen.id).map(|at| before.swap_remove(at).1);
            let live = same.unwrap_or_else(|| cx.new(|cx| Live::new(program(&screen), cx)));
            self.shown.push((screen, live));
        }
        cx.notify();
    }

    fn options(&self, screen: &Screen, cx: &mut Context<Self>) -> AnyElement {
        let half = Half::of(screen, screen.id, cx);
        let button = Button::icon_only(name("more", screen.id), Icon::More, format!("Options for {}", screen.name));
        let options = vec![
            Picked::from("Edit with AI").icon(Icon::Assistant).note("Describe what to change"),
            Picked::from("Delete").icon(Icon::Delete).divided(),
        ];
        let this = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            if index == 0 {
                return ask_for_change(half.clone(), window, cx);
            }
            let this = this.clone();
            let failed = move |words: SharedString, cx: &mut App| {
                let _ = this.update(cx, |this, cx| {
                    this.trouble = Some(words);
                    cx.notify();
                });
            };
            ask_to_remove(half.clone(), failed, window, cx);
        };
        menu(name("more-menu", screen.id), button, Anchor::TopRight, options, pick).into_any_element()
    }

    fn one(&self, at: usize, screen: &Screen, live: &Entity<Live>, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let tag = screen.element.as_deref().unwrap_or_default();
        let about = [screen.about.clone(), format!("<{tag}>"), seen_by(screen.audience, cx).to_string()].join(" · ");
        let words = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(div().text_strong(&style).truncate().child(screen.name.clone()))
            .child(div().text_caption(&style).text_color(c.text_secondary).child(about));
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .p(px(16.))
            .when(at > 0, |this| this.border_t_1().border_color(c.divider))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(icon(&screen.icon).size(px(24.)).painted().flex_none())
                    .child(words)
                    .child(self.options(screen, cx)),
            )
            // As wide as in an answer, on the paper that it stands on there.
            .child(
                div()
                    .flex()
                    .justify_center()
                    .p(px(20.))
                    .rounded(style.metrics.card_radius)
                    .bg(c.subtle_hover)
                    .child(div().w_full().max_w(px(640.)).child(live.clone())),
            )
            .rise(name("element", screen.id), at)
            .into_any_element()
    }
}

fn name(what: &str, id: Uuid) -> SharedString {
    format!("{what}-{id}").into()
}

/// It shows its example, so nothing in it asks or changes anything.
fn program(screen: &Screen) -> Program {
    let id = screen.id;
    Program {
        name: format!("The element “{}”", screen.name).into(),
        room: Room::Between,
        on: None,
        is_live: true,
        touch: Rc::new(move |session, touch| Box::pin(async move { session.screen(id, &touch).await })),
        ask: Rc::new(|_, _| {}),
    }
}

impl Render for Gallery {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        if self.shown.is_empty() {
            let words = "Your assistant can design its own elements, such as a boarding pass or a match score, and save \
                         them here to use again.";
            let ask = Button::new("first-element", "Design an element")
                .icon(Icon::Assistant)
                .on_click(|_, _, cx| own::ask(IDEA.into(), cx));
            return Card::new()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(16.))
                        .child(div().flex_1().min_w_0().text_body(&style).text_color(c.text_secondary).child(words))
                        .child(ask),
                )
                .into_any_element();
        }
        let few = if self.shows_all { self.shown.len() } else { FEW };
        let shown = self.shown.clone();
        let lines: Vec<_> =
            shown.iter().take(few).enumerate().map(|(at, (screen, live))| self.one(at, screen, live, cx)).collect();
        let more = (shown.len() > few).then(|| {
            let all = cx.listener(|this, _, _, cx| {
                this.shows_all = true;
                cx.notify();
            });
            let more = Button::new("all-elements", format!("Show all {}", shown.len())).small().on_click(all);
            div().flex().justify_center().py(px(8.)).border_t_1().border_color(c.divider).child(more)
        });
        let trouble = self.trouble.clone().map(|words| hub_ui::Notice::new(hub_ui::Tone::Critical, words));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .children(trouble)
            .child(Card::new().flush().children(lines).children(more))
            .into_any_element()
    }
}
