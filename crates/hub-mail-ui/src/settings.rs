//! Everything that somebody sets up once: rules, subscriptions, templates and automatic replies.

use gpui_kit::prelude::*;
use gpui_kit::{AnyView, Context, Entity, EventEmitter, SharedString, Window, div, px};
use hub_ui::{PAGE_WIDTH, Segmented, Toolbar, motion::Rise, screen};

use crate::{away::Replies, rules::Rules, subscriptions::Subscriptions, templates::Templates};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Topic {
    Rules,
    Subscriptions,
    Templates,
    Replies,
}

impl Topic {
    const ALL: [Self; 4] = [Self::Rules, Self::Subscriptions, Self::Templates, Self::Replies];

    fn name(self) -> &'static str {
        match self {
            Self::Rules => "Rules",
            Self::Subscriptions => "Subscriptions",
            Self::Templates => "Templates",
            Self::Replies => "Automatic replies",
        }
    }
}

/// Where somebody wants to go from here.
pub enum Went {
    To(Topic),
    /// To everything that a search finds.
    Find(SharedString),
}

pub struct Settings {
    pub topic: Topic,
    rules: Entity<Rules>,
    subscriptions: Entity<Subscriptions>,
    templates: Entity<Templates>,
    replies: Entity<Replies>,
}

impl EventEmitter<Went> for Settings {}

impl Settings {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscriptions = cx.new(Subscriptions::new);
        cx.subscribe(&subscriptions, |_, _, found: &SharedString, cx| cx.emit(Went::Find(found.clone()))).detach();
        Self {
            topic: Topic::Rules,
            rules: cx.new(Rules::new),
            subscriptions,
            templates: cx.new(Templates::new),
            replies: cx.new(|cx| Replies::new(window, cx)),
        }
    }
}

impl Render for Settings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view: AnyView = match self.topic {
            Topic::Rules => self.rules.clone().into(),
            Topic::Subscriptions => self.subscriptions.clone().into(),
            Topic::Templates => self.templates.clone().into(),
            Topic::Replies => self.replies.clone().into(),
        };
        let names = Topic::ALL.map(|topic| topic.name().into()).into();
        let here = Topic::ALL.iter().position(|topic| *topic == self.topic).unwrap_or(0);
        let this = cx.weak_entity();
        let topics = Segmented::of("mail-topics", names, here, move |index, _, cx| {
            let _ = this.update(cx, |_, cx| cx.emit(Went::To(Topic::ALL[index])));
        });
        let content =
            div().id("mail-settings-page").size_full().overflow_y_scroll().px(px(28.)).pt(px(6.)).pb(px(36.)).child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(20.))
                    .max_w(PAGE_WIDTH)
                    .child(div().flex().child(topics))
                    .child(div().child(view).rise(self.topic.name(), 0)),
            );
        screen(Toolbar::new("Mail settings").inner().bare(), content, cx)
    }
}
