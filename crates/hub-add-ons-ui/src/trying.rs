//! A page that somebody is trying, in a window of its own that says so. What they do there is done to a copy.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, InTab, Loaded, Thing, did_not_work, online};
use hub_client::protocol::add_ons::{ADD_ONS, AddOns, Arrived, Trial};
use hub_elements_ui::{Live, Program, Room, icon};
use hub_ui::{ActiveStyle, Button, Icon, StyledText, Toolbar, screen};

use crate::{add, end_trial, is_added, name};

pub fn thing(arrived: &Arrived, trial: Trial) -> Thing {
    let (title, sign) = (SharedString::from(arrived.name.clone()), icon(&arrived.icon));
    let arrived = arrived.clone();
    Thing::new(name("trial", arrived.id), title, sign, (720., 680.), move |window, cx| {
        cx.new(|cx| Trying::new(arrived.clone(), trial, window, cx))
    })
}

struct Trying {
    arrived: Arrived,
    trial: Trial,
    tab: InTab,
    live: Entity<Live>,
    all: Loaded<AddOns>,
    is_adding: bool,
}

impl Trying {
    fn new(arrived: Arrived, trial: Trial, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Loaded::follow(
            cx,
            &[ADD_ONS],
            |this: &mut Self| &mut this.all,
            |session| async move { session.add_ons().await },
        );
        let screen = trial.screen;
        let program = Program {
            name: format!("The add-on “{}”, which I'm trying", arrived.name).into(),
            room: Room::Page,
            on: None,
            widget: None,
            is_live: true,
            touch: Rc::new(move |session, touch| Box::pin(async move { session.screen(screen, &touch).await })),
            ask: Rc::new(hub_chat_ui::press),
        };
        let live = cx.new(|cx| Live::new(program, cx).from_elsewhere());
        Self { arrived, trial, tab: InTab::here(window, cx), live, all: Loaded::Loading, is_adding: false }
    }

    /// It is over when somebody has added it, declined it or ended the trial, here or anywhere else.
    fn is_over(&self) -> bool {
        self.all.ready().is_some_and(|all| {
            let is_this = |one: &Arrived| one.trial.is_some_and(|trial| trial.screen == self.trial.screen);
            !all.arrived.iter().any(is_this)
        })
    }

    fn add(&mut self, cx: &mut Context<Self>) {
        let (id, audience, is_new) = (self.arrived.id, self.trial.audience, self.arrived.updates.is_none());
        let added = online(cx, add(Account::session(cx), id, audience));
        self.is_adding = true;
        cx.spawn(async move |this, cx| {
            let added = added.await;
            _ = this.update(cx, |this, cx| {
                this.is_adding = false;
                match added {
                    Ok(added) => is_added(&added, is_new, cx),
                    Err(error) => did_not_work("Couldn't add the page.", &error, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for Trying {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        if self.is_over() && !self.is_adding {
            self.tab.close(window, cx);
        }
        let id = self.arrived.id;
        let end = Button::new("end", "End trial").on_click(move |_, _, cx| end_trial(id, cx));
        let add = Button::new("add", if self.arrived.updates.is_some() { "Update" } else { "Add" })
            .primary()
            .busy(self.is_adding)
            .on_click(cx.listener(|this, _, _, cx| this.add(cx)));
        let sign = icon(&self.arrived.icon).size(px(16.)).text_color(c.accent_text);
        let toolbar = Toolbar::new(self.arrived.name.clone())
            .sign(div().pr(px(3.)).child(sign))
            .detail(format!("Trial, from {}", self.arrived.from))
            .right(end)
            .right(add);
        let says =
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(10.))
                .mx(px(16.))
                .mb(px(8.))
                .px(px(14.))
                .py(px(9.))
                .rounded(style.metrics.card_radius)
                .bg(c.selected)
                .child(Icon::Info.size(px(16.)).flex_none().text_color(c.accent_text))
                .child(div().flex_1().min_w_0().text_note(&style).child(
                    "This works with a copy of your data. Whatever you do here is deleted when the trial ends.",
                ));
        let page = div().relative().flex_1().min_h_0().child(div().absolute().inset_0().child(self.live.clone()));
        let body = div().flex().flex_col().size_full().child(says).child(page);
        screen(toolbar, body, cx)
    }
}
