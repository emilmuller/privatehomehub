//! Labels: how they look, and the dialog to make and change them.

use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Focusable, SharedString, Window, div, px};
use hub_app::{
    Account, failure, online,
    tint::{Tint, color_dots},
};
use hub_client::protocol::{
    colors,
    mail::{Label, NewLabel},
};
use hub_ui::{
    ActiveStyle, Asked, Button, Field, FormGroup, Icon, Notice, StyledText, Sure, Tone, close_dialog, dialog_buttons,
    form_name, open_dialog, smooth,
};
use uuid::Uuid;

use crate::post::Post;

/// What stands on a conversation that has it.
pub fn chip(label: &Label, cx: &App) -> gpui_kit::Div {
    let style = cx.style();
    let tint = Tint::of(&label.color, &style);
    div()
        .flex_none()
        .max_w(px(120.))
        .px(px(6.))
        .rounded(px(5.))
        .bg(tint.soft)
        .text_color(tint.text)
        .text_fine(&style)
        .truncate()
        .child(label.name.clone())
}

/// The same where there is room for something next to its name.
pub fn large_chip(label: &Label, cx: &App) -> gpui_kit::Div {
    let style = cx.style();
    let tint = Tint::of(&label.color, &style);
    div()
        .flex()
        .items_center()
        .gap(px(2.))
        .pl(px(10.))
        .pr(px(3.))
        .py(px(2.))
        .rounded_full()
        .bg(tint.soft)
        .text_color(tint.text)
        .text_caption(&style)
        .child(label.name.clone())
}

/// What stands in front of its name in a list.
pub fn sign(label: &Label, cx: &App) -> AnyElement {
    Icon::Named("tag")
        .size(px(16.))
        .flex_none()
        .text_color(Tint::of(&label.color, &cx.style()).plain)
        .into_any_element()
}

type OnLabel = Rc<dyn Fn(Label, &mut Window, &mut App)>;

pub struct LabelForm {
    /// The one to change, or none for a new one.
    id: Option<Uuid>,
    name: Entity<InputState>,
    color: String,
    post: Entity<Post>,
    then: OnLabel,
    busy: bool,
    trouble: Option<SharedString>,
}

/// Makes a label, and hands it on to `then`.
pub fn make_label(then: impl Fn(Label, &mut Window, &mut App) + 'static, window: &mut Window, cx: &mut App) {
    LabelForm::open(None, Rc::new(then), window, cx);
}

pub fn change_label(label: Label, window: &mut Window, cx: &mut App) {
    LabelForm::open(Some(label), Rc::new(|_, _, _| {}), window, cx);
}

/// The conversations stay, so there is nothing to lose but the label itself.
pub fn remove_label(label: &Label, window: &mut Window, cx: &mut App) {
    let id = label.id;
    let remove = move |cx: &mut App| {
        let session = Account::session(cx);
        let answer = online(cx, async move { session.remove_mail_label(id).await });
        cx.spawn(async move |cx| {
            if let Err(error) = answer.await {
                cx.update(|cx| hub_app::did_not_work("The label couldn't be deleted.", &error, cx));
            }
        })
        .detach();
    };
    let words = "It will be removed from all emails. The emails themselves stay.";
    Sure::lose(format!("Delete “{}”?", label.name), words, "Delete", remove, window, cx);
}

impl LabelForm {
    fn open(label: Option<Label>, then: OnLabel, window: &mut Window, cx: &mut App) {
        let title = if label.is_some() { "Edit label" } else { "New label" };
        let make = move |window: &mut Window, cx: &mut App| {
            let form = cx.new(|cx| Self::new(label, then, window, cx));
            let focus = form.read(cx).name.focus_handle(cx);
            Asked::focused(form, focus)
        };
        open_dialog(title, px(560.), make, window, cx);
    }

    fn new(label: Option<Label>, then: OnLabel, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let post = Post::of(cx);
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Such as Travel"));
        cx.subscribe_in(&name, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.save(window, cx),
            InputEvent::Change => {
                this.trouble = None;
                cx.notify();
            }
            _ => {}
        })
        .detach();
        let color = match &label {
            Some(label) => label.color.clone(),
            None => colors::free(post.read(cx).labels.iter().map(|label| label.color.as_str())).to_owned(),
        };
        if let Some(label) = &label {
            name.update(cx, |state, cx| state.set_value(label.name.clone(), window, cx));
        }
        Self { id: label.map(|label| label.id), name, color, post, then, busy: false, trouble: None }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        if name.is_empty() || self.busy {
            return;
        }
        (self.busy, self.trouble) = (true, None);
        let (session, id, new) = (Account::session(cx), self.id, NewLabel { name, color: Some(self.color.clone()) });
        let answer = online(cx, async move {
            match id {
                Some(id) => session.change_mail_label(id, &new).await,
                None => session.add_mail_label(&new).await,
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(label) => {
                        this.post.update(cx, |post, cx| post.take_label(label.clone(), cx));
                        close_dialog(window, cx);
                        (this.then.clone())(label, window, cx);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }
}

impl Render for LabelForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_empty = self.name.read(cx).value().trim().is_empty();
        let color = Tint::of(&self.color, &cx.style()).plain;
        let tag = div().flex().flex_none().items_center().justify_center().size(px(30.));
        let tag = tag.child(Icon::Named("tag").size(px(20.)).text_color(color));
        let this = cx.weak_entity();
        let pick = move |color, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.color = color;
                cx.notify();
            });
        };
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(FormGroup::new().child(form_name(tag, Field::new(&self.name, "Name"))).child(color_dots(
                &self.color,
                pick,
                cx,
            )))
            .child(smooth("trouble").in_gap(px(16.)).children(trouble))
            .child(dialog_buttons(
                Button::new("save-label", if self.id.is_some() { "Save" } else { "Create" })
                    .primary()
                    .busy(self.busy)
                    .needs(is_empty.then_some("Enter a name"))
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                Button::cancel("no-label").on_click(|_, window, cx| close_dialog(window, cx)),
                None,
                cx,
            ))
    }
}
