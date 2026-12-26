//! Takes a feature request to GitHub. People read and change exactly what will be there, are told what is private in it,
//! and see issues that ask for the same already. They create the issue themselves, on GitHub.

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, failure, online, open_address};
use hub_client::protocol::features::{FeatureRequest, KnownIssue, NewIssue, PrivateKind, PrivateWord, private_in};
use hub_ui::{
    ActiveStyle, Button, Field, Kind, Link, LongField, Notice, Style, StyledText, Tone, close_dialog, dialog_buttons,
    open_dialog, progress_ring, smooth,
};
use uuid::Uuid;

pub fn create(request: &FeatureRequest, repository: String, window: &mut Window, cx: &mut App) {
    let id = request.id;
    let make = move |window: &mut Window, cx: &mut App| cx.new(|cx| Issue::new(id, repository, window, cx));
    open_dialog("Create GitHub issue", px(600.), make, window, cx);
}

struct Issue {
    id: Uuid,
    repository: String,
    title: Entity<InputState>,
    body: Entity<TextareaState>,
    private: Vec<PrivateWord>,
    /// Issues that ask for the same. None while the hub is looking for them.
    similar: Option<Vec<KnownIssue>>,
    is_there: bool,
    busy: bool,
    trouble: Option<SharedString>,
}

impl Issue {
    fn new(id: Uuid, repository: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let title = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&title, window, |_, _, _: &InputEvent, _, cx| cx.notify()).detach();
        let body = cx.new(|cx| TextareaState::new(window, cx));
        cx.observe(&body, |_, _, cx| cx.notify()).detach();
        let session = Account::session(cx);
        let draft = online(cx, async move { session.issue_draft(id).await });
        cx.spawn_in(window, async move |this, cx| {
            let draft = draft.await;
            _ = this.update_in(cx, |this, window, cx| {
                match draft {
                    Ok(draft) => {
                        this.title.update(cx, |field, cx| field.set_value(draft.title, window, cx));
                        this.body.update(cx, |field, cx| field.set_value(draft.body, window, cx));
                        (this.private, this.is_there) = (draft.private, true);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
        let session = Account::session(cx);
        let similar = online(cx, async move { session.similar_issues(id).await });
        cx.spawn(async move |this, cx| {
            // Without an answer, nobody is kept from creating one.
            let similar = similar.await.unwrap_or_default();
            _ = this.update(cx, |this, cx| {
                this.similar = Some(similar);
                cx.notify();
            });
        })
        .detach();
        Self {
            id,
            repository,
            title,
            body,
            private: vec![],
            similar: None,
            is_there: false,
            busy: false,
            trouble: None,
        }
    }

    fn go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.is_there {
            return;
        }
        let issue = NewIssue {
            title: self.title.read(cx).value().trim().to_owned(),
            body: self.body.read(cx).value().trim().to_owned(),
        };
        (self.busy, self.trouble) = (true, None);
        let (session, id) = (Account::session(cx), self.id);
        let answer = online(cx, async move { session.issue_page(id, &issue).await });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(page) => {
                        open_address(&page.url, cx);
                        close_dialog(window, cx);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn follow(&mut self, number: u64, window: &mut Window, cx: &mut Context<Self>) {
        let (session, id) = (Account::session(cx), self.id);
        let answer = online(cx, async move { session.follow_issue(id, Some(number)).await });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            _ = this.update_in(cx, |this, window, cx| {
                match answer {
                    Ok(_) => close_dialog(window, cx),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// What somebody may not want everyone to know.
    fn warning(&self, cx: &App) -> Option<Notice> {
        let text = format!("{}\n{}", self.title.read(cx).value(), self.body.read(cx).value());
        let found = private_in(&text, &self.private);
        let what = |private: &PrivateWord| match private.is {
            PrivateKind::Name => format!("{}, the name of someone at home", private.word),
            PrivateKind::Address => format!("{}, a part of your address", private.word),
            PrivateKind::Email => format!("{}, an email address", private.word),
            PrivateKind::Phone => format!("{}, a phone number", private.word),
        };
        let list: Vec<String> = found.iter().map(what).collect();
        (!list.is_empty()).then(|| Notice::new(Tone::Caution, "This text has private details").text(list.join("\n")))
    }

    fn similar(&self, style: &Style, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = &style.colors;
        let Some(similar) = &self.similar else {
            let words = div().text_caption(style).text_color(c.text_secondary).child("Looking for similar issues");
            let ring = progress_ring("similar", px(14.), cx);
            return Some(div().flex().items_center().gap(px(8.)).child(ring).child(words).into_any_element());
        };
        if similar.is_empty() {
            return None;
        }
        let lines = similar.iter().enumerate().map(|(at, issue)| {
            let (number, url) = (issue.number, issue.url.clone());
            let title = format!("#{number} {}", issue.title);
            let follow = Button::new(SharedString::from(format!("follow-{at}")), "Use this issue")
                .small()
                .on_click(cx.listener(move |this, _, window, cx| this.follow(number, window, cx)));
            let link =
                Link::new(SharedString::from(format!("similar-{at}")), title, move |_, _, cx| open_address(&url, cx));
            let state = if issue.is_open { "Open" } else { "Closed" };
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().flex_1().min_w_0().text_body(style).child(link))
                .child(div().text_caption(style).text_color(c.text_secondary).child(state))
                .child(follow)
        });
        let lines: Vec<_> = lines.collect();
        let title = div().text_strong(style).child("Someone may have requested this already");
        Some(div().flex().flex_col().gap(px(8.)).child(title).children(lines).into_any_element())
    }
}

impl Render for Issue {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let is_empty = self.title.read(cx).value().trim().is_empty();
        let about = format!(
            "Your browser opens {} on GitHub with this text. Nothing is public until you select Create there. After that, \
             anyone can read it.",
            self.repository
        );
        let go = Button::new("go", "Continue on GitHub")
            .kind(Kind::Primary)
            .needs((self.is_there && is_empty).then_some("Enter a title"))
            .busy(self.busy || !self.is_there && self.trouble.is_none())
            .on_click(cx.listener(|this, _, window, cx| this.go(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        let similar = self.similar(&style, cx);
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().text_note(&style).text_color(style.colors.text_secondary).child(about))
            .child(Field::new(&self.title, "Title"))
            .child(LongField::new(&self.body, "Description").height(px(220.)))
            .child(smooth("warning").in_gap(px(16.)).children(self.warning(cx)))
            .child(smooth("similar").in_gap(px(16.)).children(similar))
            .child(
                smooth("trouble")
                    .in_gap(px(16.))
                    .children(self.trouble.clone().map(|words| Notice::new(Tone::Critical, words))),
            )
            .child(dialog_buttons(go, cancel, None, cx))
    }
}
