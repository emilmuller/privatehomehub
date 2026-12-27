//! One attachment in the list.

use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, Pixels, Role, SharedString, Stateful, div, px};
use hub_app::{AccessChip, Go, Reference, icon_of_kind, open_address, seen_sign};
use hub_client::protocol::{
    Audience, File, FileKind,
    attachments::{Attachable, Attached, Attachment},
    search::{Found, Named},
};
use hub_files_ui::{Shelf, open_by_id};
use hub_find_ui::Chosen;
use hub_ui::{ActiveStyle, Button, Icon, Kind, Link, StyledText, high, region, share_ring};
use hub_views::search::Line;
use jiff::ZonedDateTime;

use crate::AttachmentList;

/// The picture or the icon at the beginning.
const SIGN: Pixels = px(28.);

/// Something that is attached, or will be.
#[derive(Clone)]
pub(crate) struct Item {
    pub what: Attachable,
    name: SharedString,
    /// Where it is and when it was.
    note: SharedString,
    icon: Icon,
    /// Who can see the thing itself. Nothing for a page on the web, which is there for whoever sees that it is attached.
    audience: Option<Audience>,
    go: Option<Go>,
}

impl Item {
    pub fn of(attachment: &Attachment, cx: &App) -> Self {
        let mut item = match &attachment.what {
            Attached::Thing(found) => Self::found(found, cx),
            Attached::Web { address, title } => Self::web(address, title),
        };
        if attachment.by_assistant {
            let note = if item.note.is_empty() { String::new() } else { format!(" · {}", item.note) };
            item.note = format!("Added automatically{note}").into();
        }
        item
    }

    pub fn chosen(chosen: &Chosen, cx: &App) -> Self {
        match chosen {
            Chosen::Thing(found) => Self::found(found, cx),
            Chosen::Web(address) => Self::web(address, ""),
        }
    }

    fn found(found: &Found, cx: &App) -> Self {
        let line = Line::of(found, &ZonedDateTime::now(), region());
        let thing = Reference::from(found);
        Self {
            what: Attachable::Thing(Named { source: found.source.clone(), id: found.id }),
            name: line.title.into(),
            note: line.note.into(),
            icon: thing.icon(),
            audience: Some(found.audience),
            go: thing.way(cx),
        }
    }

    pub fn file(file: &File) -> Self {
        let id = file.id;
        let icon = match file.kind {
            FileKind::Folder => icon_of_kind("folder"),
            _ if file.is_picture() => icon_of_kind("photo"),
            _ if file.is_video() => icon_of_kind("video"),
            _ => icon_of_kind("file"),
        };
        Self {
            what: Attachable::file(id),
            name: file.title().to_owned().into(),
            note: SharedString::default(),
            icon,
            audience: Some(file.space),
            go: Some(Rc::new(move |_, cx| open_by_id(id, cx))),
        }
    }

    fn web(address: &str, title: &str) -> Self {
        let short = address.split_once("://").map_or(address, |(_, rest)| rest).trim_end_matches('/').to_owned();
        let (name, note) = if title.is_empty() { (short, String::new()) } else { (title.to_owned(), short) };
        let whole = if address.contains("://") { address.to_owned() } else { format!("https://{address}") };
        Self {
            what: Attachable::Web { address: address.to_owned(), title: title.to_owned() },
            name: name.into(),
            note: note.into(),
            icon: Icon::Globe,
            audience: None,
            go: Some(Rc::new(move |_, cx| open_address(&whole, cx))),
        }
    }

    pub fn name(&self) -> &SharedString {
        &self.name
    }

    fn sign(&self, shelf: &Shelf, cx: &mut App) -> AnyElement {
        match &self.what {
            // Also the first page of a document, if there is a picture of it.
            Attachable::Thing(named) if *named == Named::file(named.id) && self.icon != Icon::Folder => {
                shelf.square(named.id, SIGN, self.icon, cx)
            }
            _ => self.icon.size(px(16.)).text_color(cx.style().colors.text_secondary).into_any_element(),
        }
    }

    /// Who can see it, in words only if those are fewer than for what it is attached to.
    fn access(&self, id: &SharedString, place: Audience, cx: &App) -> AnyElement {
        let id = SharedString::from(format!("{id} access"));
        match (&self.what, self.audience) {
            (Attachable::Thing(named), Some(audience)) => {
                let chip = AccessChip::new(id, named.clone(), audience);
                let chip = if place.and(audience) == place { chip.icon_only() } else { chip.plain() };
                chip.into_any_element()
            }
            _ => seen_sign(id, place, cx).into_any_element(),
        }
    }
}

/// How far a file is that comes from this computer.
#[derive(Clone)]
pub(crate) enum Stage {
    /// It is uploaded with the rest of the form.
    Waits,
    /// This much of it is on the hub.
    Uploads(f32),
    Failed(SharedString),
}

impl AttachmentList {
    /// Something that the hub or the web has.
    pub(crate) fn item(&self, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let id = id_of(&item.what);
        let sign = item.sign(&self.shelf, cx);
        let access = item.access(&id, self.audience, cx);
        let gone = item.clone();
        let remove = cx.listener(move |this, _, window, cx| this.remove(&gone, window, cx));
        let remove = remove_button(&item.name).on_click(remove);
        row(&id, sign, item.name.clone(), item.note.clone().into_any_element(), item.go.clone(), cx)
            .child(access)
            .child(remove)
            .into_any_element()
    }

    /// Something that is only on this computer yet.
    pub(crate) fn upload_row(
        &self,
        number: usize,
        name: SharedString,
        stage: &Stage,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = cx.style().colors.clone();
        let (sign, note) = match stage {
            Stage::Waits => (icon(Icon::File, cx), "Uploads when you save".into_any_element()),
            Stage::Uploads(share) => {
                let words = format!("Uploading… {:.0}%", share * 100.);
                (share_ring(*share, px(18.), c.accent).into_any_element(), words.into_any_element())
            }
            Stage::Failed(why) => {
                let again = cx.listener(move |this, _: &(), window, cx| this.try_again(number, window, cx));
                let again = Link::new("try-again", "Try again", move |_, window, cx| again(&(), window, cx));
                let words = div().min_w_0().truncate().text_color(c.critical).child(why.clone());
                let words = div().flex().gap(px(8.)).child(words).children((!self.is_in_form()).then_some(again));
                (icon(Icon::Error, cx), words.into_any_element())
            }
        };
        let id = SharedString::from(format!("new-{number}"));
        let leave_out = cx.listener(move |this, _, _, cx| this.leave_out(number, cx));
        let cancel = remove_button(&name).on_click(leave_out);
        row(&id, sign, name, note, None, cx).child(cancel).into_any_element()
    }
}

fn icon(icon: Icon, cx: &App) -> AnyElement {
    icon.size(px(16.)).text_color(cx.style().colors.text_secondary).into_any_element()
}

pub(crate) fn id_of(what: &Attachable) -> SharedString {
    match what {
        Attachable::Thing(named) => format!("attached-{}-{}", named.source, named.id).into(),
        Attachable::Web { address, .. } => format!("attached-{address}").into(),
    }
}

fn remove_button(name: &str) -> Button {
    Button::icon_only("remove", Icon::Close, format!("Remove {name}")).kind(Kind::Subtle).small()
}

fn row(
    id: &SharedString,
    sign: AnyElement,
    name: SharedString,
    note: AnyElement,
    go: Option<Go>,
    cx: &App,
) -> Stateful<Div> {
    let style = cx.style();
    let c = &style.colors;
    let whole = name.clone();
    let words = div()
        .id("open")
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(px(10.))
        .child(div().flex().flex_none().items_center().justify_center().size(SIGN).child(sign))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().truncate().text_body(&style).child(name.clone()))
                .child(div().truncate().text_caption(&style).text_color(c.text_secondary).child(note)),
        )
        .when_some(go, |this, go| {
            this.role(Role::Link)
                .aria_label(name)
                .cursor_pointer()
                .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
                .on_click(move |_, window, cx| go(window, cx))
        });
    div()
        .id(id.clone())
        .flex()
        .items_center()
        .gap(px(6.))
        .min_h(high(44.))
        .mx(px(-8.))
        .pl(px(8.))
        .pr(px(4.))
        .rounded(style.metrics.control_radius)
        .hover(|this| this.bg(c.subtle_hover))
        .child(words)
}
