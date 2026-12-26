//! Notes that are no longer on the wall. They can be restored for a few weeks.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Context, SharedString, Window, div, px};
use hub_app::{Account, Loaded, can_restore, failure, online, tint::Tint, words::ago};
use hub_client::protocol::{DAYS_NOTES_ARE_KEPT, Post, changes::DeletedBy};
use hub_ui::{ActiveStyle, Button, Icon, Kind, Scrolls, StyledText, open_one_beside, wide};
use hub_written::in_short;
use uuid::Uuid;

use crate::{TOPICS, news::in_short as photos_in_words};

pub fn open(window: &mut Window, cx: &mut App) {
    let make = |_: &mut Window, cx: &mut App| cx.new(History::new);
    open_one_beside("note-history", "Note history", px(520.), make, window, cx);
}

struct History {
    notes: Loaded<Vec<Post>>,
    trouble: Option<SharedString>,
}

impl History {
    fn new(cx: &mut Context<Self>) -> Self {
        let fetch = |session: hub_client::Session| async move { session.removed_notes().await };
        Loaded::follow(cx, TOPICS, |this: &mut Self| &mut this.notes, fetch);
        Self { notes: Loaded::Loading, trouble: None }
    }

    /// Asks the hub for something. The list hears of it like everybody else.
    fn ask<T: Send + 'static, F>(
        &mut self,
        does: impl FnOnce(hub_client::Session) -> F,
        then: impl FnOnce(T, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) where
        F: Future<Output = Result<T, hub_client::Error>> + Send + 'static,
    {
        self.trouble = None;
        let answer = online(cx, does(Account::session(cx)));
        cx.spawn(async move |this, cx| match answer.await {
            Ok(done) => cx.update(|cx| then(done, cx)),
            Err(error) => {
                let _ = this.update(cx, |this, cx| {
                    this.trouble = Some(failure(&error, cx));
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

<<<<<<< HEAD
    fn delete(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.ask(
            |session| async move { session.delete_post(id).await },
            |DeletedBy { change }, cx| can_restore("Note deleted", change, cx),
=======
    fn delete(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let act = move |cx: &mut App| {
            let delete = |this: &mut Self, cx: &mut Context<Self>| {
                this.ask(|session| async move { session.delete_post(id).await }, cx);
            };
            let _ = this.update(cx, delete);
        };
        Sure::lose(
            "Delete this note?",
            "This deletes the note and its comments for everyone.",
            "Delete",
            act,
            window,
>>>>>>> origin/main
            cx,
        );
    }

    fn row(&self, note: &Post, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let id = note.id;
        let its = note.note.as_ref();
        let tint = Tint::of(its.map(|note| note.color.as_str()).unwrap_or_default(), &style);
        let at = its.and_then(|note| note.removed_at).unwrap_or(note.at);
        let how = match its.and_then(|note| note.removed_by.as_ref()) {
            Some(who) => format!("Removed by {} {}", who.first_name(), ago(at)),
            None => format!("Removed automatically {}", ago(at)),
        };
        let words = if note.text.is_empty() { photos_in_words(note) } else { in_short(&note.text) };
        let restore = cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.ask(|session| async move { session.put_on_wall(id).await }, |_, _| {}, cx);
        });
        let may_delete = note.is_mine || cx.global::<Account>().me.role.is_in_charge();
        let delete = may_delete.then(|| {
            Button::icon_only("delete", Icon::Delete, "Delete")
                .kind(Kind::Subtle)
                .on_click(cx.listener(move |this, _, _, cx| this.delete(id, cx)))
        });
        div()
            .id(id)
            .flex()
            .items_center()
            .gap(px(12.))
            .py(px(10.))
            .child(div().flex_none().w(px(4.)).h(px(36.)).rounded_full().bg(tint.solid))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_body(&style).line_clamp(2).child(words))
                    .child(div().text_caption(&style).child(format!("{} · {how}", note.author.first_name()))),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .child(Button::new("restore", "Restore").small().on_click(restore))
                    .children(delete),
            )
            .into_any_element()
    }
}

impl Render for History {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let notes = self.notes.ready().cloned().unwrap_or_default();
        let rows: Vec<AnyElement> = notes.iter().map(|note| self.row(note, cx)).collect();
        let list = self.notes.show(cx, |notes| -> AnyElement {
            if notes.is_empty() {
                return div().py(px(36.)).text_center().text_note(&style).child("No removed notes").into_any_element();
            }
            div().id("removed").max_h(wide(440.)).scrolls().children(rows).into_any_element()
        });
        let kept = format!("Notes are deleted {DAYS_NOTES_ARE_KEPT} days after they're removed.");
        let trouble = self.trouble.clone();
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().text_note(&style).child(kept))
            .children(trouble.map(|words| div().text_caption(&style).text_color(style.colors.critical).child(words)))
            .child(list)
    }
}
