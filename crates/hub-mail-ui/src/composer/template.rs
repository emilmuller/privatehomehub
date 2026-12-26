//! Texts that somebody uses often, put into what they write.

use hub_client::protocol::mail::{Template, TemplateContent};

use super::*;
use crate::templates::TemplateForm;

impl Composer {
    fn put_template(&mut self, template: &Template, window: &mut Window, cx: &mut Context<Self>) {
        let content = &template.content;
        if self.draft.thread.is_none() && self.subject.read(cx).value().trim().is_empty() {
            self.subject.update(cx, |state, cx| state.set_value(content.subject.clone(), window, cx));
        }
        self.text.update(cx, |state, cx| {
            state.replace(content.text.clone(), window, cx);
            state.focus(window, cx);
        });
        self.save_soon(cx);
    }

    pub(super) fn templates_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let known = self.post.read(cx).templates.clone();
        let has_text = !self.text.read(cx).value().trim().is_empty();
        let mut options: Vec<Picked> = known.iter().map(|one| Picked::from(one.content.name.clone())).collect();
        if let Some(first) = options.first_mut() {
            *first = first.clone().heading("Insert template");
        }
        let save = Picked::from(if has_text { "Save as template" } else { "New template" }).icon(Icon::Add);
        options.push(if known.is_empty() { save } else { save.divided() });
        let this = cx.weak_entity();
        let button = Button::icon_only("templates", Icon::Named("notes"), "Templates");
        menu("templates-menu", button, Anchor::BottomLeft, options, move |index, window, cx| {
            let Some(this) = this.upgrade() else { return };
            if let Some(template) = known.get(index) {
                return this.update(cx, |this, cx| this.put_template(template, window, cx));
            }
            let content = this.read(cx).content(cx);
            let subject = if this.read(cx).draft.thread.is_some() { String::new() } else { content.subject };
            let content = TemplateContent { name: String::new(), subject, text: content.text };
            TemplateForm::open(None, content, window, cx);
        })
    }
}
