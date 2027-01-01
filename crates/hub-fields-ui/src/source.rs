//! Something that says what is known: what stands for it, and how to open it.

use std::rc::Rc;

use gpui_kit::App;
use hub_app::{Go, Reference, Spot, icon_of_kind};
use hub_client::protocol::{
    Audience,
    wiki::{SaidIn, WikiSource},
};
use hub_design::is_safe_link;
use hub_ui::Icon;
use uuid::Uuid;

pub fn icon(source: &WikiSource) -> Icon {
    match source.kind.as_str() {
        "memo" if source.talk.is_some() => icon_of_place(source.said_in),
        kind => icon_of_kind(kind),
    }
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
    Reference { source, id: talk, kind, part: message, at: None, audience: Audience::Home, spot: None }.way(cx)
}

/// Opens it, for whoever sees what `of` has. A memo opens as it was written down, because the conversation can be gone or
/// belong to somebody else. It has a button that leads there. A document opens where `quote` stands in it. `None` for
/// what there is only in the wiki.
pub fn way(source: &WikiSource, quote: &str, of: Audience, cx: &App) -> Option<Go> {
    if source.kind == "memo" {
        let (source, id, kind) = ("memos".into(), source.id, source.kind.clone());
        return Reference { source, id, kind, part: None, at: None, audience: of, spot: None }.way(cx);
    }
    if let Some(address) = source.address.clone().filter(|address| is_safe_link(address)) {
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
        spot: (!quote.is_empty()).then(|| Spot::Words(quote.to_owned())),
    };
    reference.way(cx)
}
