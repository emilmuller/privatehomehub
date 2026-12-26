//! What somebody sees of an add-on before they add it: who sent it, what it does, what it can access and what it saves.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, SharedString, Window, div, px};
use hub_app::{Account, Loaded, failure, online, seen_by, seen_by_icon, show, visible_to, words::ago};
use hub_client::protocol::{
    Audience,
    add_ons::{ADD_ONS, Arrived, Review, is_for_everyone},
};
use hub_ui::{
    ActiveStyle, AppIcon, Button, Icon, Notice, Style, StyledText, Tone, close_dialog, dialog_buttons, dialog_content,
    open_one_beside, smooth,
};
use uuid::Uuid;

use crate::{
    add, build_own, decline, is_added,
    parts::{code, libraries, line, part, permissions, saves, trouble},
    trying,
};

/// Shows the one with this id, next to where somebody clicked.
pub fn open(id: Uuid, window: &mut Window, cx: &mut App) {
    let make = move |_: &mut Window, cx: &mut App| cx.new(|cx| View::new(id, cx));
    open_one_beside(format!("add-on:{id}"), "Add-on", px(560.), make, window, cx);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Busy {
    Tries,
    Adds,
}

struct View {
    id: Uuid,
    review: Loaded<Review>,
    /// Who gets it, once somebody has said so.
    audience: Option<Audience>,
    busy: Option<Busy>,
    trouble: Option<SharedString>,
}

impl View {
    fn new(id: Uuid, cx: &mut Context<Self>) -> Self {
        Loaded::follow(
            cx,
            &[ADD_ONS, "screens"],
            |this: &mut Self| &mut this.review,
            move |session| async move { session.review_add_on(id).await },
        );
        Self { id, review: Loaded::Loading, audience: None, busy: None, trouble: None }
    }

    /// An update is for those who have it, and some pages only work for everyone.
    fn given(&self, arrived: &Arrived) -> Option<Audience> {
        let is_for_everyone = || self.review.ready().is_some_and(|review| is_for_everyone(&review.contents.needs));
        match &arrived.updates {
            Some(updates) => Some(updates.audience),
            None => is_for_everyone().then_some(Audience::Home),
        }
    }

    fn audience(&self, arrived: &Arrived) -> Audience {
        self.given(arrived).or(self.audience).unwrap_or(Audience::OF_NEW)
    }

    fn try_out(&mut self, arrived: Arrived, window: &mut Window, cx: &mut Context<Self>) {
        let (session, id, audience) = (Account::session(cx), self.id, self.audience(&arrived));
        let trial = online(cx, async move { session.try_add_on(id, audience).await });
        self.wait(Busy::Tries, window, cx, trial, move |trial, cx| show(trying::thing(&arrived, trial), cx));
    }

    fn add(&mut self, arrived: &Arrived, window: &mut Window, cx: &mut Context<Self>) {
        let (audience, is_new) = (self.audience(arrived), arrived.updates.is_none());
        let added = online(cx, add(Account::session(cx), self.id, audience));
        self.wait(Busy::Adds, window, cx, added, move |added, cx| is_added(&added, is_new, cx));
    }

    /// Closes the dialog when it is done, and says what went wrong if it is not.
    fn wait<T: 'static>(
        &mut self,
        busy: Busy,
        window: &mut Window,
        cx: &mut Context<Self>,
        answer: impl Future<Output = Result<T, hub_client::Error>> + 'static,
        then: impl FnOnce(T, &mut App) + 'static,
    ) {
        (self.busy, self.trouble) = (Some(busy), None);
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                match answer {
                    Ok(done) => {
                        close_dialog(window, cx);
                        then(done, cx);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn head(arrived: &Arrived, style: &Style) -> AnyElement {
        let c = &style.colors;
        let from = format!("From {} · {}", arrived.from, ago(arrived.at));
        let words = div()
            .flex_1()
            .min_w_0()
            .child(div().text_subtitle(style).child(arrived.name.clone()))
            .child(div().text_caption(style).text_color(c.text_secondary).child(from));
        let note = (!arrived.note.is_empty()).then(|| {
            let note = div().pl(px(12.)).border_l_2().border_color(c.divider).text_body(style);
            note.child(arrived.note.clone())
        });
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .child(AppIcon::new(hub_elements_ui::icon(&arrived.icon), px(40.)))
                    .child(words),
            )
            .children((!arrived.about.is_empty()).then(|| div().text_body(style).child(arrived.about.clone())))
            .children(note)
            .into_any_element()
    }

    /// What somebody should know that is out of the ordinary.
    fn notices(review: &Review) -> Vec<Notice> {
        let mut notices = Vec::new();
        if let Some(problem) = &review.arrived.problem {
            notices.push(Notice::new(Tone::Critical, "This add-on can't be used here").text(problem.clone()));
        }
        if let Some(updates) = &review.arrived.updates {
            let mut words = vec!["What is saved on the page is kept.".to_owned()];
            if !updates.new_needs.is_empty() {
                let needs: Vec<String> = updates.new_needs.iter().map(ToString::to_string).collect();
                words.push(format!("New permissions: {}.", needs.join(", ")));
            }
            if updates.is_changed_here {
                words.push("Your own changes to the page are replaced.".into());
            }
            let tone =
                if updates.new_needs.is_empty() && !updates.is_changed_here { Tone::Info } else { Tone::Caution };
            notices.push(Notice::new(tone, "This is an update of a page you have").text(words.join(" ")));
        }
        if !review.known_kinds.is_empty() {
            let kinds = review.known_kinds.join(", ");
            let words = format!(
                "Your home already saves something under the same name: {kinds}. The add-on can view and edit it."
            );
            notices.push(Notice::new(Tone::Caution, "It also finds data you already have").text(words));
        }
        notices
    }

    fn who(&self, arrived: &Arrived, style: &Style, cx: &mut Context<Self>) -> AnyElement {
        let audience = self.audience(arrived);
        if self.given(arrived).is_some() {
            return part("Visible to", line(seen_by_icon(audience), seen_by(audience, cx), style), style);
        }
        let this = cx.weak_entity();
        visible_to("audience", audience, cx, move |audience, _, cx| {
            _ = this.update(cx, |this, cx| {
                this.audience = Some(audience);
                cx.notify();
            });
        })
        .into_any_element()
    }
}

impl Render for View {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let review = match &self.review {
            Loaded::Ready(review) => review.clone(),
            waiting => return waiting.show(cx, |_| div().into_any_element()),
        };
        let arrived = review.arrived.clone();
        let works = arrived.problem.is_none();
        let own = {
            let arrived = arrived.clone();
            let build = Button::new("own", "Build your own").small().on_click(move |_, window, cx| {
                build_own(&arrived, cx);
                close_dialog(window, cx);
            });
            let words = "Your assistant can read how it works and build a page that fits your home.";
            let words = div().flex_1().min_w_0().text_note(&style).child(words);
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(Icon::Assistant.size(px(16.)).flex_none().text_color(style.colors.text_secondary))
                .child(words)
                .child(build)
        };
        let content = div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(Self::head(&arrived, &style))
            .children(Self::notices(&review))
            .when(works, |this| {
                this.child(permissions(&review.contents.needs, &style))
                    .children(saves(&review.contents, &style))
                    .children(libraries(&review.contents, &style))
            })
            .child(own)
            .when(works, |this| this.child(self.who(&arrived, &style, cx)))
            .child(code(&review.contents, &style));

        let id = self.id;
        let no = Button::new("decline", "Decline").on_click(move |_, window, cx| {
            decline(id, cx);
            close_dialog(window, cx);
        });
        let (tried, added) = (arrived.clone(), arrived.clone());
        let is_trying = arrived.trial.is_some();
        let attempt = Button::new("try", if is_trying { "Open trial" } else { "Try" })
            .busy(self.busy == Some(Busy::Tries))
            .needs((!works).then_some("This add-on can't be used here"))
            .on_click(cx.listener(move |this, _, window, cx| this.try_out(tried.clone(), window, cx)));
        let add = Button::new("add", if arrived.updates.is_some() { "Update" } else { "Add" })
            .primary()
            .busy(self.busy == Some(Busy::Adds))
            .needs((!works).then_some("This add-on can't be used here"))
            .on_click(cx.listener(move |this, _, window, cx| this.add(&added, window, cx)));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(dialog_content(content, window, cx))
            .child(smooth("trouble").in_gap(px(12.)).children(trouble(self.trouble.clone())))
            .child(dialog_buttons(add, attempt, Some(no.into_any_element()), cx))
            .into_any_element()
    }
}
