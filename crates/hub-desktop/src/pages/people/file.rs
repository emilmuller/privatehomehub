//! A file with contacts that somebody opened in another program, such as one that came with an email.

use std::path::PathBuf;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Window, div, px};
use hub_app::{Account, Handed, HandedKind, Handles, did_not_work, go_to_and, online};
use hub_client::protocol::{
    Audience,
    contacts::{ContactsFile, ImportContacts},
};
use hub_ui::{
    ActiveStyle, Avatar, Button, Icon, Scrolls, StyledText, close_dialog, dialog_buttons, dialog_content, high,
    open_dialog,
};

use super::{Here, PEOPLE, People, ways};

pub const HANDLES: &[Handles] = &[Handles {
    kinds: &[HandedKind::File("vcf", "Contact file")],
    icon: Icon::People,
    name: "Contact files",
    about: "Shows who is in the file, and adds them to your contacts",
    open: |handed, cx| {
        if let Handed::File(path) = handed {
            look_into(path, cx);
        }
    },
    is_ready: |_| true,
}];

fn look_into(path: PathBuf, cx: &mut App) {
    let session = Account::session(cx);
    let looked = online(cx, async move {
        // Old phones do not always write UTF-8.
        let text = String::from_utf8_lossy(&tokio::fs::read(&path).await?).into_owned();
        let file = ImportContacts { audience: Audience::Private, text };
        Ok((session.look_into_contacts(&file).await?, file.text))
    });
    cx.spawn(async move |cx| {
        let looked = looked.await;
        cx.update(|cx| match looked {
            Ok((file, text)) => go_to_and(PEOPLE.id, |window, cx| ask(file, text, window, cx), cx),
            Err(error) => did_not_work("Couldn't open the contact file.", &error, cx),
        });
    })
    .detach();
}

fn ask(mut file: ContactsFile, text: String, window: &mut Window, cx: &mut App) {
    People::of(window, cx).update(cx, |this, cx| this.go(Here::Contacts, cx));
    if file.count == 1
        && let Some(contact) = file.contacts.pop()
    {
        // They can change it before they save it.
        return ways::add_from_card(contact, window, cx);
    }
    open_dialog("Import contacts", px(420.), |_, cx| cx.new(|_| Import { file, text }), window, cx);
}

/// Shows who is in a file before they become contacts.
struct Import {
    file: ContactsFile,
    text: String,
}

impl Render for Import {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let rows =
            self.file.contacts.iter().map(|contact| {
                let reach = contact.ways.phones.iter().chain(&contact.ways.emails).map(|way| way.value.clone()).next();
                div().flex().items_center().gap(px(10.)).child(Avatar::new(contact.name.clone()).size(px(32.))).child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_body(&style).truncate().child(contact.name.clone()))
                        .children(reach.map(|reach| {
                            div().text_caption(&style).text_color(c.text_secondary).truncate().child(reach)
                        })),
                )
            });
        let rows: Vec<_> = rows.collect();
        let more = self.file.count - self.file.contacts.len();
        let content = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .pb(px(12.))
            .child(
                div()
                    .id("contacts")
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .max_h(high(340.))
                    .scrolls()
                    .children(rows)
                    .when(more > 0, |this| this.child(div().text_caption(&style).child(format!("And {more} more")))),
            )
            .child(
                div()
                    .text_caption(&style)
                    .text_color(c.text_secondary)
                    .child("Only you see them. Contacts you already have are updated."),
            );
        let import = cx.listener(|this, _, window, cx| {
            let text = std::mem::take(&mut this.text);
            close_dialog(window, cx);
            let bring = move |window: &mut Window, cx: &mut App| {
                let contacts = People::of(window, cx).read(cx).contacts.clone();
                contacts.update(cx, |contacts, cx| contacts.bring(text, cx));
            };
            go_to_and(PEOPLE.id, bring, cx);
        });
        let main = Button::new("import", format!("Import {} contacts", self.file.count)).primary().on_click(import);
        let cancel = Button::new("cancel", "Cancel").on_click(|_, window, cx| close_dialog(window, cx));
        div().flex().flex_col().child(dialog_content(content, window, cx)).child(dialog_buttons(main, cancel, None, cx))
    }
}
