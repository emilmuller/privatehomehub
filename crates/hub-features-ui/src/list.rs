//! All feature requests that somebody can see, the open ones first.

use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Context, SharedString, Window, div, px};
use hub_app::{Loaded, open_address, seen_by, words::ago};
use hub_client::protocol::features::{FEATURES, FeatureRequest, FeatureState, Features, OnGitHub};
use hub_ui::{ActiveStyle, Button, Card, Icon, Picked, StyledText, menu, motion::Rise, place, smooth};

use crate::{ask_assistant, delete, form, issue, name, open, settle, share, state_icon, state_words, times};

/// How many there are to see before somebody asks for more.
const FEW: usize = 6;

pub struct Requests {
    all: Loaded<Features>,
    shows_all: bool,
    shows_settled: bool,
}

/// What can be done with one of them, in its menu.
#[derive(Clone, Copy)]
enum Does {
    Open,
    Ask,
    ToGitHub,
    SeeOnGitHub,
    Share,
    Edit,
    Settle(FeatureState),
    Delete,
}

impl Requests {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let topics = &["entities", FEATURES, "feature_request_reasons"];
        Loaded::follow(
            cx,
            topics,
            |this: &mut Self| &mut this.all,
            |session| async move { session.features().await },
        );
        Self { all: Loaded::Loading, shows_all: false, shows_settled: false }
    }

    fn options(request: &FeatureRequest, repository: Option<&str>) -> AnyElement {
        let mut all = vec![
            (Does::Open, Picked::from("View details").icon(Icon::Info)),
            (Does::Edit, Picked::from("Edit").icon(Icon::Edit)),
            (Does::Share, Picked::from("Share").icon(Icon::People)),
        ];
        if !request.state.is_settled() {
            all.push((Does::Ask, Picked::from("Ask assistant to try again").icon(Icon::Assistant).divided()));
        }
        match (issue(request), repository) {
            (Some((number, _)), _) => {
                all.push((Does::SeeOnGitHub, Picked::from(format!("Open issue #{number}")).icon(Icon::Globe)));
            }
            (None, Some(_)) if !request.state.is_settled() => {
                all.push((Does::ToGitHub, Picked::from("Create GitHub issue").icon(Icon::Globe)));
            }
            _ => {}
        }
        if request.state.is_settled() {
            all.push((Does::Settle(FeatureState::Open), Picked::from("Reopen").icon(Icon::Undo).divided()));
        } else {
            all.push((Does::Settle(FeatureState::Done), Picked::from("Mark as done").icon(Icon::Check).divided()));
        }
        all.push((Does::Delete, Picked::from("Delete").icon(Icon::Delete)));
        let (does, options): (Vec<_>, Vec<_>) = all.into_iter().unzip();
        let button = Button::icon_only(name("more", request.id), Icon::More, format!("Options for {}", request.title));
        let (request, repository) = (request.clone(), repository.map(str::to_owned));
        let pick = move |index: usize, window: &mut Window, cx: &mut App| match does[index] {
            Does::Open => open(&request, repository.clone(), window, cx),
            Does::Edit => form::edit(&request, window, cx),
            Does::Share => share(&request, window, cx),
            Does::Ask => ask_assistant(&request, cx),
            Does::ToGitHub => crate::issue::create(&request, repository.clone().unwrap_or_default(), window, cx),
            Does::SeeOnGitHub => {
                if let Some((_, url)) = issue(&request) {
                    open_address(&url, cx);
                }
            }
            Does::Settle(state) => settle(&request, state, cx),
            Does::Delete => delete(&request, cx),
        };
        menu(name("more-menu", request.id), button, Anchor::TopRight, options, pick).into_any_element()
    }

    fn line(at: usize, request: &FeatureRequest, repository: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let mut words: Vec<SharedString> = Vec::new();
        if request.state != FeatureState::Open {
            words.push(state_words(request).into());
        }
        if request.reasons.len() > 1 {
            words.push(times(request).into());
        }
        if let Some(last) = request.reasons.first() {
            words.push(ago(last.at).into());
        }
        words.push(seen_by(request.audience, cx));
        match &request.on_github {
            Some(OnGitHub::Issue { number, .. }) => words.push(format!("GitHub #{number}").into()),
            Some(OnGitHub::Expected { .. }) => words.push("Looking for the issue on GitHub".into()),
            None => {}
        }
        let color = match request.state {
            FeatureState::Open | FeatureState::Coming => c.accent_text,
            FeatureState::Done | FeatureState::Declined => c.text_tertiary,
        };
        let (opened, home) = (request.clone(), repository.map(str::to_owned));
        div()
            .id(name("feature", request.id))
            .role(gpui_kit::Role::Button)
            .aria_label(request.title.clone())
            .flex()
            .items_center()
            .gap(px(14.))
            .px(px(16.))
            .py(px(9.))
            .when(at > 0, |this| this.border_t_1().border_color(c.divider))
            .hover(|this| this.bg(c.subtle_hover))
            .active(|this| this.bg(c.subtle_pressed))
            .on_click(move |_, window, cx| open(&opened, home.clone(), window, cx))
            .child(state_icon(request).size(px(20.)).text_color(color))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .when(request.state.is_settled(), |this| this.opacity(0.75))
                    .child(div().text_strong(&style).line_clamp(2).child(request.title.clone()))
                    .child(
                        div()
                            .text_caption(&style)
                            .text_color(c.text_secondary)
                            .child(words.iter().map(SharedString::as_ref).collect::<Vec<_>>().join(" · ")),
                    ),
            )
            .child(Self::options(request, repository))
            .rise(name("feature-in", request.id), at)
            .into_any_element()
    }

    fn list(&self, features: &Features, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let (settled, open): (Vec<_>, Vec<_>) =
            features.requests.iter().partition::<Vec<&FeatureRequest>, _>(|request| request.state.is_settled());
        let repository = features.repository.as_deref();
        let few = if self.shows_all { open.len() } else { FEW };
        let shown = open.iter().take(few).chain(settled.iter().filter(|_| self.shows_settled));
        let lines: Vec<_> =
            shown.enumerate().map(|(at, request)| Self::line(at, request, repository, cx)).collect();
        let none = lines.is_empty().then(|| {
            let words = "When your assistant can't do something yet, it adds it here so that it can be built. You can add \
                         requests, too.";
            div().p(px(16.)).text_note(&style).text_color(c.text_secondary).child(words)
        });
        let more = (open.len() > few).then(|| {
            Button::new("all-features", format!("Show all {}", open.len())).small().on_click(cx.listener(
                |this, _, _, cx| {
                    this.shows_all = true;
                    cx.notify();
                },
            ))
        });
        let old = (!settled.is_empty()).then(|| {
            let words = match self.shows_settled {
                true => "Hide closed".to_owned(),
                false => format!("Show {} closed", settled.len()),
            };
            Button::new("closed-features", words).small().on_click(cx.listener(|this, _, _, cx| {
                this.shows_settled = !this.shows_settled;
                cx.notify();
            }))
        });
        let has_more = more.is_some() || old.is_some();
        let below = has_more.then(|| {
            let below = div().flex().justify_center().gap(px(8.)).py(px(8.));
            below.border_t_1().border_color(c.divider).children(more).children(old)
        });
        Card::new().flush().child(smooth("features").children(lines)).children(none).children(below).into_any_element()
    }
}

impl Render for Requests {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let body = match &self.all {
            Loaded::Ready(features) => {
                let features = features.clone();
                self.list(&features, cx)
            }
            waiting => waiting.show(cx, |_| div().into_any_element()),
        };
        let add = Button::new("add-feature", "New request").icon(Icon::Add).on_click(|_, window, cx| form::add(window, cx));
        let head = div()
            .relative()
            .flex()
            .items_center()
            .justify_between()
            .child(place("Feature requests".into()))
            .child(div().text_subtitle(&style).child("Feature requests"))
            .child(add);
        div().flex().flex_col().gap(px(12.)).child(head).child(body)
    }
}
