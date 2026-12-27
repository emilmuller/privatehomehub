//! Everything about one feature request: what is missing, who asked for it and in which words, and where it is on GitHub.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, SharedString, Window, div, px};
use hub_app::{Account, HomePeople, Loaded, online, open_address, seen_by, seen_by_icon, words::ago};
use hub_client::protocol::features::{FEATURES, FeatureRequest, FeatureState, Features, OnGitHub, Reason};
use hub_ui::{
    ActiveStyle, Button, Icon, Link, Style, StyledText, close_dialog, dialog_buttons, dialog_content, open_one_beside,
};
use uuid::Uuid;

use crate::{ask_assistant, delete, form, issue, open_chat, settle, share, state_icon, state_words, unfollow};

/// `repository` is the project on GitHub that it can go to.
pub fn open(request: &FeatureRequest, repository: Option<String>, window: &mut Window, cx: &mut App) {
    let (key, request) = (format!("feature:{}", request.id), request.clone());
    let make = move |_: &mut Window, cx: &mut App| cx.new(|cx| View::new(request, repository, cx));
    open_one_beside(key, "Feature request", px(540.), make, window, cx);
}

/// The same for whoever only knows its id, such as a notice.
pub fn open_by_id(id: Uuid, window: &mut Window, cx: &mut App) {
    let session = Account::session(cx);
    let answer = online(cx, async move { session.features().await });
    window
        .spawn(cx, async move |cx| {
            let Ok(Features { requests, repository }) = answer.await else { return };
            let Some(request) = requests.into_iter().find(|request| request.id == id) else { return };
            _ = cx.update(|window, cx| open(&request, repository, window, cx));
        })
        .detach();
}

struct View {
    request: FeatureRequest,
    all: Loaded<Features>,
    repository: Option<String>,
}

impl View {
    fn new(request: FeatureRequest, repository: Option<String>, cx: &mut Context<Self>) -> Self {
        let topics = &["entities", FEATURES, "feature_request_reasons"];
        Loaded::follow(cx, topics, |this: &mut Self| &mut this.all, |session| async move { session.features().await });
        Self { request, all: Loaded::Loading, repository }
    }

    fn reason(&self, at: usize, reason: &Reason, style: &Style, cx: &App) -> AnyElement {
        let c = &style.colors;
        let who = reason.person.and_then(|person| HomePeople::name(person, cx));
        let is_mine = reason.person == Some(cx.global::<Account>().me.person.id);
        let who = match who {
            _ if is_mine => "You".to_owned(),
            Some(who) => who.to_owned(),
            None => "Assistant".into(),
        };
        let words = match (reason.words.is_empty(), reason.person) {
            (true, _) => None,
            (_, Some(_)) => Some(format!("“{}”", reason.words)),
            (_, None) => Some(reason.words.clone()),
        };
        // Nobody else can open the conversation.
        let chat =
            reason.conversation.filter(|_| is_mine || self.request.audience == hub_client::protocol::Audience::Private);
        let chat = chat.map(|chat| {
            Link::new(SharedString::from(format!("reason-{at}")), "Open chat", move |_, _, cx| open_chat(chat, cx))
        });
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_caption(style)
            .text_color(c.text_secondary)
            .child(format!("{who} · {}", ago(reason.at)))
            .children(chat);
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .pl(px(12.))
            .border_l_2()
            .border_color(c.divider)
            .child(head)
            .children(words.map(|words| div().text_body(style).child(words)))
            .into_any_element()
    }

    fn github(&self, repository: &str, style: &Style, cx: &App) -> AnyElement {
        let request = self.request.clone();
        let (words, actions): (SharedString, Vec<AnyElement>) = match &self.request.on_github {
            Some(OnGitHub::Issue { number, url }) => {
                let (url, unlinked) = (url.clone(), request.clone());
                let open = Button::new("open-issue", "Open").small().on_click(move |_, _, cx| open_address(&url, cx));
                let unlink =
                    Button::new("unlink-issue", "Unlink").small().on_click(move |_, _, cx| unfollow(&unlinked, cx));
                (
                    format!("Issue #{number} in {repository}").into(),
                    vec![unlink.into_any_element(), open.into_any_element()],
                )
            }
            Some(OnGitHub::Expected { .. }) => {
                let words = "Looking for the issue. This takes up to a minute after you create it on GitHub.";
                let (home, again) = (repository.to_owned(), request.clone());
                let again = Button::new("again", "Open GitHub again")
                    .small()
                    .on_click(move |_, window, cx| crate::issue::create(&again, home.clone(), window, cx));
                (words.into(), vec![again.into_any_element()])
            }
            None => {
                let home = repository.to_owned();
                let create = Button::new("create-issue", "Create GitHub issue")
                    .small()
                    .on_click(move |_, window, cx| crate::issue::create(&request, home.clone(), window, cx));
                ("Not on GitHub".into(), vec![create.into_any_element()])
            }
        };
        part("GitHub", with_actions(words, actions, Icon::Globe, style, cx), style)
    }
}

/// A line with something to do at its end.
fn with_actions(words: SharedString, actions: Vec<AnyElement>, icon: Icon, style: &Style, _: &App) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .child(icon.size(px(16.)).text_color(style.colors.text_secondary))
        .child(div().flex_1().min_w_0().text_body(style).child(words))
        .children(actions)
        .into_any_element()
}

/// A part of the window under a quiet name.
fn part(title: &'static str, content: impl IntoElement, style: &Style) -> AnyElement {
    let title = div().text_caption(style).text_color(style.colors.text_secondary).child(title);
    div().flex().flex_col().gap(px(4.)).child(title).child(content).into_any_element()
}

impl Render for View {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        if let Loaded::Ready(all) = &self.all {
            self.repository.clone_from(&all.repository);
            if let Some(now) = all.requests.iter().find(|one| one.id == self.request.id) {
                self.request = now.clone();
            }
        }
        let request = self.request.clone();
        let is_settled = request.state.is_settled();
        let color = if is_settled { c.text_secondary } else { c.accent_text };
        let state = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(state_icon(&request).size(px(16.)).text_color(color))
            .child(div().text_body(&style).text_color(color).child(state_words(&request)))
            .children((!request.answer.is_empty()).then(|| {
                div().flex_1().min_w_0().text_body(&style).text_color(c.text_secondary).child(request.answer.clone())
            }));
        let text = |title: &'static str, words: &str| {
            (!words.is_empty()).then(|| part(title, div().text_body(&style).child(words.to_owned()), &style))
        };
        let reasons = request.reasons.iter().enumerate().map(|(at, reason)| self.reason(at, reason, &style, cx));
        let reasons: Vec<_> = reasons.collect();
        let shared = request.clone();
        let share = Button::new("share", "Share").small().on_click(move |_, window, cx| share(&shared, window, cx));
        let seen = with_actions(
            seen_by(request.audience, cx),
            vec![share.into_any_element()],
            seen_by_icon(request.audience),
            &style,
            cx,
        );
        // An issue that is there already can be opened also when this home has no project any more.
        let github = self.repository.as_deref().filter(|_| !is_settled || issue(&request).is_some());
        let github = github.map(|repository| self.github(repository, &style, cx));
        let content =
            div()
                .flex()
                .flex_col()
                .gap(px(18.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(div().text_subtitle(&style).child(request.title.clone()))
                        .child(state),
                )
                .children(text("What's missing", &request.missing))
                .children(text("How it could work", &request.idea))
                .children((!reasons.is_empty()).then(|| {
                    part("Requested", div().flex().flex_col().gap(px(12.)).pt(px(4.)).children(reasons), &style)
                }))
                .child(part("Visible to", seen, &style))
                .children(github);

        let (deleted, edited, settled, asked) = (request.clone(), request.clone(), request.clone(), request.clone());
        let delete = Button::new("delete", "Delete").on_click(move |_, window, cx| {
            delete(&deleted, cx);
            close_dialog(window, cx);
        });
        let edit = Button::new("edit", "Edit").on_click(move |_, window, cx| form::edit(&edited, window, cx));
        let (words, next) = match is_settled {
            true => ("Reopen", FeatureState::Open),
            false => ("Mark as done", FeatureState::Done),
        };
        let mark = Button::new("settle", words).on_click(move |_, _, cx| settle(&settled, next, cx));
        let ask = Button::new("ask", "Ask assistant to try again").primary().on_click(move |_, window, cx| {
            ask_assistant(&asked, cx);
            close_dialog(window, cx);
        });
        let main = if is_settled { None } else { Some(ask) };
        div().flex().flex_col().gap(px(12.)).child(dialog_content(content, window, cx)).child(dialog_buttons(
            div().flex().gap(px(8.)).child(mark).children(main),
            edit,
            Some(delete.into_any_element()),
            cx,
        ))
    }
}
