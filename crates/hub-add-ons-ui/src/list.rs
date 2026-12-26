//! The add-ons of this home: those that wait for somebody to decide, and those that run here.

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Context, SharedString, Window, div, px};
use hub_app::{Loaded, go_to_screen, seen_by, show, words::ago};
use hub_client::protocol::add_ons::{ADD_ONS, AddOns, Added, Arrived};
use hub_elements_ui::{Half, Screens, ask_to_remove, icon};
use hub_ui::{ActiveStyle, Button, Card, Icon, Picked, StyledText, Tone, menu, motion::Appears, place, smooth};

use crate::{PLACE, decline, end_trial, name, open, trying};

pub struct AddOnsList {
    all: Loaded<AddOns>,
    trouble: Option<SharedString>,
}

/// What can be done with one of them, in its menu.
#[derive(Clone, Copy)]
enum Does {
    Open,
    Review,
    EndTrial,
    Decline,
    Delete,
}

impl AddOnsList {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let topics = &[ADD_ONS, "screens"];
        Loaded::follow(cx, topics, |this: &mut Self| &mut this.all, |session| async move { session.add_ons().await });
        Self { all: Loaded::Loading, trouble: None }
    }

    fn line(
        at: usize,
        (key, sign): (SharedString, Icon),
        title: &str,
        words: &[String],
        tools: Vec<AnyElement>,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
        cx: &App,
    ) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        div()
            .id(key.clone())
            .role(gpui_kit::Role::Button)
            .aria_label(title.to_owned())
            .flex()
            .items_center()
            .gap(px(14.))
            .px(px(16.))
            .py(px(9.))
            .when(at > 0, |this| this.border_t_1().border_color(c.divider))
            .hover(|this| this.bg(c.subtle_hover))
            .active(|this| this.bg(c.subtle_pressed))
            .on_click(move |_, window, cx| on_click(window, cx))
            .child(sign.size(px(20.)).flex_none().text_color(c.accent_text))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_strong(&style).truncate().child(title.to_owned()))
                    .child(div().text_caption(&style).text_color(c.text_secondary).child(words.join(" · "))),
            )
            // A click on one of these is not one on the line.
            .children(tools.into_iter().enumerate().map(|(at, tool)| {
                div().id(("tool", at)).flex_none().on_click(|_, _, cx| cx.stop_propagation()).child(tool)
            }))
            .appears(format!("{key}-in"))
            .into_any_element()
    }

    fn arrived(at: usize, one: &Arrived, cx: &App) -> AnyElement {
        let (id, trial) = (one.id, one.trial);
        let mut words = vec![format!("From {}", one.from), ago(one.at)];
        words.extend(one.updates.is_some().then(|| "Update".to_owned()));
        words.extend(one.problem.is_some().then(|| "Can't be used here".to_owned()));
        words.extend(trial.is_some().then(|| "Trial".to_owned()));
        let arrived = one.clone();
        // Whoever tries it wants to get back to it.
        let next = match trial {
            Some(trial) => Button::new(name("open-trial", id), "Open trial")
                .on_click(move |_, _, cx| show(trying::thing(&arrived, trial), cx)),
            None => Button::new(name("review", id), "Review").on_click(move |_, window, cx| open(id, window, cx)),
        };
        let mut all = vec![(Does::Review, Picked::from("Review").icon(Icon::Info))];
        all.extend(trial.map(|_| (Does::EndTrial, Picked::from("End trial").icon(Icon::Close))));
        all.push((Does::Decline, Picked::from("Decline").icon(Icon::Delete).divided()));
        let (does, options): (Vec<_>, Vec<_>) = all.into_iter().unzip();
        let more = Button::icon_only(name("more", id), Icon::More, format!("Options for {}", one.name));
        let more = menu(name("more-menu", id), more, Anchor::TopRight, options, move |index: usize, window, cx| {
            match does[index] {
                Does::EndTrial => end_trial(id, cx),
                Does::Decline => decline(id, cx),
                _ => open(id, window, cx),
            }
        });
        let tools = vec![next.small().into_any_element(), more.into_any_element()];
        let front = (name("arrived", id), icon(&one.icon));
        Self::line(at, front, &one.name, &words, tools, move |window, cx| open(id, window, cx), cx)
    }

    fn added(at: usize, one: &Added, cx: &mut Context<Self>) -> AnyElement {
        let screen = one.screen;
        let mut words = vec![format!("From {}", one.from), seen_by(one.audience, cx).to_string()];
        words.extend(one.needs.iter().map(ToString::to_string));
        let options = vec![
            Picked::from("Open").icon(Icon::Play),
            Picked::from("Delete").icon(Icon::Delete).note("The data isn't deleted").divided(),
        ];
        let does = [Does::Open, Does::Delete];
        let more = Button::icon_only(name("more", screen), Icon::More, format!("Options for {}", one.name));
        let this = cx.weak_entity();
        let more = menu(name("more-menu", screen), more, Anchor::TopRight, options, move |index: usize, window, cx| {
            let Does::Delete = does[index] else { return go_to_screen(screen, cx) };
            let Some(half) = Screens::all(cx).read(cx).get(screen).map(|page| Half::of(page, screen, cx)) else {
                return;
            };
            let this = this.clone();
            let failed = move |words: SharedString, cx: &mut App| {
                _ = this.update(cx, |this, cx| {
                    this.trouble = Some(words);
                    cx.notify();
                });
            };
            ask_to_remove(half, failed, window, cx);
        });
        let front = (name("added", screen), icon(&one.icon));
        let tools = vec![more.into_any_element()];
        Self::line(at, front, &one.name, &words, tools, move |_, cx| go_to_screen(screen, cx), cx)
    }

    fn list(&self, all: &AddOns, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let mut lines: Vec<AnyElement> = Vec::new();
        for one in &all.arrived {
            lines.push(Self::arrived(lines.len(), one, cx));
        }
        for one in &all.added {
            lines.push(Self::added(lines.len(), one, cx));
        }
        let none = lines.is_empty().then(|| {
            let words = "Pages that a connected home sends you appear here. You can try them before you add them. To send \
                         one of yours, open it and choose Send a copy in its menu.";
            div().p(px(16.)).text_note(&style).child(words)
        });
        Card::new().flush().child(smooth("add-ons").children(lines)).children(none).into_any_element()
    }
}

impl Render for AddOnsList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let body = match &self.all {
            Loaded::Ready(all) => {
                let all = all.clone();
                self.list(&all, cx)
            }
            waiting => waiting.show(cx, |_| div().into_any_element()),
        };
        let head = div().relative().child(place(PLACE.into())).child(div().text_subtitle(&style).child(PLACE));
        let trouble = self.trouble.clone().map(|words| hub_ui::Notice::new(Tone::Critical, words));
        div().flex().flex_col().gap(px(12.)).child(head).children(trouble).child(body)
    }
}
