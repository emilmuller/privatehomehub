//! What a person writes again and again.

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Focusable, SharedString, Window, div, px};
use hub_app::{Account, Loaded, did_not_work, failure, gone, on_change, online};
use hub_client::{
    Session,
    protocol::mail::{MAIL, Template, TemplateContent},
};
use hub_ui::{
    ActiveStyle, Asked, Button, Card, Field, FormGroup, Icon, LongField, Notice, Tone, close_dialog, dialog_buttons,
    dialog_content, empty_page, open_dialog, row, smooth,
};
use uuid::Uuid;

use crate::settings;

pub struct Templates {
    all: Loaded<Vec<Template>>,
}

impl Templates {
    pub fn new(cx: &mut Context<Self>) -> Self {
        on_change(cx, &[MAIL], |_, cx| Self::load(cx));
        Self::load(cx);
        Self { all: Loaded::Loading }
    }

    fn load(cx: &mut Context<Self>) {
        let session = Account::session(cx);
        Loaded::fetch(cx, |this: &mut Self| &mut this.all, async move { session.mail_templates().await });
    }

    fn remove(&mut self, template: Template, cx: &mut Context<Self>) {
        if let Some(all) = self.all.ready_mut() {
            all.retain(|one| one.id != template.id);
        }
        let (session, id) = (Account::session(cx), template.id);
        let answer = online(cx, async move { session.remove_mail_template(id).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |_, cx| match answer {
                Ok(()) => {
                    let back =
                        async move |session: Session| session.add_mail_template(&template.content).await.map(drop);
                    gone("Template deleted", back, cx);
                }
                Err(error) => {
                    did_not_work("The template couldn't be deleted.", &error, cx);
                    Self::load(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for Templates {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let new = || {
            Button::new("new-template", "New template")
                .icon(Icon::Add)
                .on_click(|_, window, cx| TemplateForm::open(None, TemplateContent::default(), window, cx))
        };
        let words = "Text you use often. Insert it from the bar below any email you write.";
        let this = cx.weak_entity();
        self.all.show(cx, |all| {
            if all.is_empty() {
                let empty = empty_page(Icon::Notes, "No templates", words, cx);
                return empty.child(div().mt(px(16.)).child(new())).into_any_element();
            }
            let rows = all.iter().enumerate().map(|(index, template)| {
                let beginning = template.content.text.split_whitespace().take(30).collect::<Vec<_>>().join(" ");
                let (known, gone, this) = (template.clone(), template.clone(), this.clone());
                let edit = Button::new(("edit-template", index), "Edit").on_click(move |_, window, cx| {
                    TemplateForm::open(Some(known.id), known.content.clone(), window, cx);
                });
                let delete = Button::icon_only(("delete-template", index), Icon::Delete, "Delete")
                    .on_click(move |_, _, cx| drop(this.update(cx, |this, cx| this.remove(gone.clone(), cx))));
                let front = Icon::Notes.size(px(20.)).text_color(cx.style().colors.accent_text);
                let actions = vec![edit.into_any_element(), delete.into_any_element()];
                row(front, template.content.name.clone(), beginning, actions, index == 0, cx)
            });
            let rows = Card::new().flush().children(rows.collect::<Vec<_>>());
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(settings::head(words, Some(new()), cx))
                .child(rows)
                .into_any_element()
        })
    }
}

pub struct TemplateForm {
    /// The one to change, or none for a new one.
    id: Option<Uuid>,
    name: Entity<InputState>,
    subject: Entity<InputState>,
    text: Entity<TextareaState>,
    busy: bool,
    trouble: Option<SharedString>,
}

impl TemplateForm {
    pub fn open(id: Option<Uuid>, content: TemplateContent, window: &mut Window, cx: &mut App) {
        let title = if id.is_some() { "Edit template" } else { "New template" };
        let make = move |window: &mut Window, cx: &mut App| {
            let form = cx.new(|cx| Self::new(id, content, window, cx));
            let focus = form.read(cx).name.focus_handle(cx);
            Asked::focused(form, focus)
        };
        open_dialog(title, px(560.), make, window, cx);
    }

    fn new(id: Option<Uuid>, content: TemplateContent, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = |example: &'static str, value: String, window: &mut Window, cx: &mut Context<Self>| {
            let state = cx.new(|cx| InputState::new(window, cx).placeholder(example));
            state.update(cx, |state, cx| state.set_value(value, window, cx));
            cx.subscribe(&state, |_, _, _: &InputEvent, cx| cx.notify()).detach();
            state
        };
        let name = field("Such as Directions to our home", content.name, window, cx);
        let subject = field("Optional", content.subject, window, cx);
        let text = cx.new(|cx| TextareaState::new(window, cx).placeholder("Write the text"));
        text.update(cx, |state, cx| state.set_value(content.text, window, cx));
        cx.subscribe(&text, |_, _, _: &InputEvent, cx| cx.notify()).detach();
        Self { id, name, subject, text, busy: false, trouble: None }
    }

    fn content(&self, cx: &App) -> TemplateContent {
        TemplateContent {
            name: self.name.read(cx).value().trim().to_owned(),
            subject: self.subject.read(cx).value().trim().to_owned(),
            text: self.text.read(cx).value().trim_end().to_owned(),
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (session, id, content) = (Account::session(cx), self.id, self.content(cx));
        (self.busy, self.trouble) = (true, None);
        let answer = online(cx, async move {
            match id {
                Some(id) => session.change_mail_template(id, &content).await,
                None => session.add_mail_template(&content).await,
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(_) => close_dialog(window, cx),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }
}

impl Render for TemplateForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.content(cx);
        let missing = match () {
            () if content.name.is_empty() => Some("Enter a name"),
            () if content.text.is_empty() => Some("Enter a text"),
            () => None,
        };
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        let fields = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                FormGroup::new()
                    .child(Field::new(&self.name, "Name"))
                    .child(Field::new(&self.subject, "Subject"))
                    .child(LongField::new(&self.text, "Text").height(px(200.))),
            )
            .child(smooth("trouble").in_gap(px(16.)).children(trouble));
        div().flex().flex_col().gap(px(20.)).child(dialog_content(fields, window, cx)).child(dialog_buttons(
            Button::new("save-template", "Save")
                .primary()
                .busy(self.busy)
                .needs(missing)
                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            Button::cancel("no-template").on_click(|_, window, cx| close_dialog(window, cx)),
            None,
            cx,
        ))
    }
}
