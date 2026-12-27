//! Attachments in pages and answers that the AI makes, and in their forms.

use gpui_kit::prelude::*;
use gpui_kit::{AnyView, App, Context, Entity, SharedString, Task, Window, div, px};
use hub_app::stands;
use hub_client::{
    Error,
    protocol::{Audience, attachments::ChangeAttachments, screens::Part, search::Named},
};
use hub_elements_ui::{Attached, Live};
use hub_ui::{ActiveStyle, StyledText, form_block};
use uuid::Uuid;

use crate::AttachmentList;

/// Draws the part that is about what is attached to something.
pub fn element(part: &Part, _: &mut Window, cx: &mut Context<Live>) -> Option<AnyView> {
    let Part::Attachments { id, title } = part else { return None };
    let (of, title) = (Named::thing(*id), title.clone());
    Some(Live::with(cx, |cx| {
        let list = AttachmentList::new(of.clone(), Audience::Private, cx);
        cx.observe(&list, |_: &mut OnPage, _, cx| cx.notify()).detach();
        OnPage { of, title: title.map_or("Attachments".into(), Into::into), list }
    }))
}

/// Whoever adds a file has to know who gets to see it, so the list is for the same people as the thing.
fn follow(list: &Entity<AttachmentList>, of: &Named, cx: &mut App) {
    if let Some(Some(there)) = stands(of, cx) {
        list.update(cx, |list, cx| list.is_for(there.audience, cx));
    }
}

struct OnPage {
    of: Named,
    title: SharedString,
    list: Entity<AttachmentList>,
}

impl Render for OnPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        follow(&self.list, &self.of, cx);
        let style = cx.style();
        let title = div().text_strong(&style).pb(px(4.)).child(self.title.clone());
        let inside = div().id("attachments").w_full().px(px(16.)).py(px(12.)).child(title).child(self.list.clone());
        AttachmentList::takes_drops(&self.list, inside, cx)
    }
}

/// What is attached to the thing with this id, in a form that is about it.
pub fn in_form(id: Uuid, cx: &mut App) -> Box<dyn Attached> {
    let of = Named::thing(id);
    let list = AttachmentList::for_form(Some(of.clone()), Audience::Private, cx);
    Box::new(InForm(cx.new(|cx| {
        cx.observe(&list, |_, _, cx| cx.notify()).detach();
        Rows { of, list }
    })))
}

struct InForm(Entity<Rows>);

struct Rows {
    of: Named,
    list: Entity<AttachmentList>,
}

impl Attached for InForm {
    fn view(&self) -> AnyView {
        self.0.clone().into()
    }

    fn upload(&self, cx: &mut App) -> Task<Result<ChangeAttachments, Error>> {
        let list = self.0.read(cx).list.clone();
        list.update(cx, |list, cx| list.upload_all(cx))
    }
}

impl Render for Rows {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        follow(&self.list, &self.of, cx);
        let rows = form_block().py(px(4.)).id("attachments").child(self.list.clone());
        AttachmentList::takes_drops(&self.list, rows, cx)
    }
}
