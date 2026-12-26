//! Where something is known from: what it is called, and how to open it.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, SharedString, Window, div, px};
use hub_app::{Account, Go, Reference, icon_of_kind, online};
use hub_client::protocol::{
    Audience,
    wiki::{NewWikiSource, SaidIn, WikiSource},
};
use hub_elements_ui::links::is_safe;
use hub_find_ui::{Chosen, choose_source};
use hub_ui::{ActiveStyle, Icon, OnGlass, StyledText, raised};
use hub_views::wiki_sources::{details, short, title};
use jiff::tz::TimeZone;
use uuid::Uuid;

pub fn icon(source: &WikiSource) -> Icon {
    match source.kind.as_str() {
        "memo" if source.talk.is_some() => icon_of_place(source.said_in),
        kind => icon_of_kind(kind),
    }
}

/// Asks for a source for a page that these people read. The hub makes sure that all of them can see it, and keeps what a
/// page on the web says now.
pub fn ask(page: Audience, then: impl Fn(WikiSource, &mut App) + Clone + 'static, window: &mut Window, cx: &mut App) {
    let take = move |chosen: Chosen, cx: &mut App| {
        let new = match chosen {
            Chosen::Thing(found) => NewWikiSource::Thing { source: found.source, id: found.id },
            Chosen::Web(address) => NewWikiSource::Web { address },
        };
        let (session, then) = (Account::session(cx), then.clone());
        let added = online(cx, async move { session.add_wiki_source(page, &new).await });
        cx.spawn(async move |cx| {
            let source = added.await?;
            cx.update(|cx| then(source, cx));
            Ok(())
        })
    };
    choose_source(page, take, window, cx);
}

/// What stands for a place where somebody said something.
pub fn icon_of_place(place: SaidIn) -> Icon {
    match place {
        SaidIn::Assistant => Icon::Assistant,
        SaidIn::Chat => Icon::Comment,
        SaidIn::Post => icon_of_kind("post"),
    }
}

/// Opens what was said, for whoever can read that chat or post.
pub fn said(talk: Uuid, message: Option<Uuid>, place: SaidIn, cx: &App) -> Option<Go> {
    let (source, kind) = match place {
        SaidIn::Assistant => ("conversations", "conversation"),
        SaidIn::Chat => ("messages", "chat"),
        SaidIn::Post => ("posts", "post"),
    };
    let (source, kind) = (source.into(), kind.into());
    Reference { source, id: talk, kind, part: message, at: None, audience: Audience::Home }.way(cx)
}

/// Opens it. `None` for what there is only in the wiki.
pub fn way(source: &WikiSource, cx: &App) -> Option<Go> {
    if let Some(address) = source.address.clone().filter(|address| is_safe(address)) {
        return Some(Rc::new(move |_, cx| cx.open_url(&address)));
    }
    if let Some(talk) = source.talk {
        return said(talk, source.message, source.said_in, cx);
    }
    let reference = Reference {
        source: source.part.clone()?,
        id: source.thing?,
        kind: source.kind.clone(),
        part: None,
        at: source.at,
        audience: Audience::Home,
    };
    reference.way(cx)
}

/// What a source is and says, for the pointer over its number in the text.
pub struct Preview {
    source: WikiSource,
    quote: String,
    changed: bool,
}

impl Preview {
    pub fn new(source: WikiSource, quote: String, changed: bool) -> Self {
        Self { source, quote, changed }
    }
}

impl Render for Preview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        // The words of a memo are its title already.
        let quote = (!self.quote.is_empty() && self.source.kind != "memo").then(|| {
            div().text_caption(&style).text_color(c.text).child(SharedString::from(format!("“{}”", short(&self.quote))))
        });
        div().p(px(6.)).child(
            div()
                .max_w(px(360.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .px(px(12.))
                .py(px(10.))
                .on_glass(raised(px(10.)))
                .font_family(style.text_font.clone())
                .child(
                    div()
                        .flex()
                        .gap(px(9.))
                        .child(icon(&self.source).size(px(16.)).flex_none().mt(px(2.)).text_color(c.accent_text))
                        .child(
                            div()
                                .min_w_0()
                                .child(div().text_body(&style).child(title(&self.source)))
                                .child(div().text_caption(&style).child(details(&self.source, &TimeZone::system()))),
                        ),
                )
                .children(quote)
                .when(self.changed, |this| this.child(changed_since(cx))),
        )
    }
}

/// The source does not say so any more.
pub fn changed_since(cx: &App) -> AnyElement {
    let style = cx.style();
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_caption(&style)
        .text_color(style.colors.waiting_text)
        .child(Icon::Warning.size(px(13.)).flex_none())
        .child("The source has changed and no longer says this")
        .into_any_element()
}
