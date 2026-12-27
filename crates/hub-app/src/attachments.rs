//! What is attached to a thing, and what it is attached to itself, wherever that thing is shown. Adding and removing
//! attachments is in `hub-attachments-ui`.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Role, SharedString, div, px};
use hub_client::{
    Session,
    protocol::{
        attachments::{ATTACHMENTS, Attachment, Attachments},
        search::{Found, Named},
    },
};
use hub_ui::{ActiveStyle, StyledText, region};
use hub_views::search::Line;
use jiff::ZonedDateTime;

use crate::{Loaded, Reference};

/// As it is now. Whatever shows the thing keeps this.
pub struct AttachmentsOf {
    of: Named,
    there: Loaded<Attachments>,
}

impl AttachmentsOf {
    /// `owner` is drawn again when something changes.
    pub fn new<V: 'static>(of: Named, owner: &mut Context<V>) -> Entity<Self> {
        let this = owner.new(|cx| {
            let named = of.clone();
            // What is attached can be anything, and gets another name or other people who see it like everything else.
            Loaded::follow_closely(
                cx,
                &[ATTACHMENTS],
                |this: &mut Self| &mut this.there,
                move |session: Session| {
                    let named = named.clone();
                    async move { session.attachments(&named).await }
                },
                |there| !there.attachments.is_empty() || !there.attached_to.is_empty(),
            );
            Self { of, there: Loaded::Loading }
        });
        owner.observe(&this, |_, _, cx| cx.notify()).detach();
        this
    }

    /// The same for an owner that shows one thing after the other.
    pub fn turn_to<V: 'static>(this: &mut Option<Entity<Self>>, of: Named, owner: &mut Context<V>) {
        if this.as_ref().is_none_or(|this| !this.read(owner).is_about(&of)) {
            *this = Some(Self::new(of, owner));
        }
    }

    pub fn is_about(&self, of: &Named) -> bool {
        self.of == *of
    }

    pub fn attachments(&self) -> &[Attachment] {
        self.there.ready().map(|there| &there.attachments[..]).unwrap_or_default()
    }

    /// Whether the hub has said by now what there is.
    pub fn is_known(&self) -> bool {
        self.there.ready().is_some()
    }

    /// Whether the hub knows nothing of it, such as an event in a calendar of somebody else.
    pub fn is_missing(&self) -> bool {
        matches!(self.there, Loaded::Failed(_))
    }

    /// A line for each thing that this is attached to, which opens it. Empty if there are none.
    pub fn attached_to(&self, cx: &App) -> Vec<AnyElement> {
        let there = self.there.ready().map(|there| &there.attached_to[..]).unwrap_or_default();
        there.iter().map(|found| line(found, cx)).collect()
    }
}

fn line(found: &Found, cx: &App) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let thing = Reference::from(found);
    let words = Line::of(found, &ZonedDateTime::now(), region());
    let way = thing.way(cx);
    let id = SharedString::from(format!("attached-to-{}-{}", found.source, found.id));
    div()
        .id(id)
        .role(Role::Link)
        .aria_label(words.title.clone())
        .flex()
        .gap(px(10.))
        .mx(px(-8.))
        .px(px(8.))
        .py(px(5.))
        .rounded(style.metrics.control_radius)
        .child(thing.icon().size(px(16.)).flex_none().mt(px(2.)).text_color(c.text_secondary))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().truncate().text_body(&style).child(words.title))
                .child(div().truncate().text_caption(&style).text_color(c.text_secondary).child(words.note)),
        )
        .when_some(way, |this, way| {
            this.cursor_pointer().hover(|this| this.bg(c.subtle_hover)).on_click(move |_, window, cx| way(window, cx))
        })
        .into_any_element()
}
