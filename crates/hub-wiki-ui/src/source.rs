//! Where something is known from: what it is called, and how to open it.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, SharedString, Window, div, px};
use hub_app::{Account, Go, Reference, icon_of_kind, kind_in_words, online};
use hub_client::protocol::{
    Audience,
    wiki::{NewWikiSource, WikiSource},
};
use hub_elements_ui::links::is_safe;
use hub_find_ui::{Chosen, choose_source};
use hub_ui::{ActiveStyle, Icon, StyledText};
use jiff::tz::TimeZone;
use uuid::Uuid;

/// Longer words are cut, because this is for a glance.
const LONGEST: usize = 280;

pub fn icon(source: &WikiSource) -> Icon {
    match source.kind.as_str() {
        "memo" if source.is_chat => Icon::Comment,
        "memo" if source.talk.is_some() => Icon::Assistant,
        kind => icon_of_kind(kind),
    }
}

/// What it says in short: its name, or the words themselves.
pub fn title(source: &WikiSource) -> SharedString {
    match (source.kind.as_str(), &source.by) {
        ("hand", Some(by)) => format!("Added by {by}").into(),
        ("hand", None) => "Added by hand".into(),
        ("shared", Some(by)) => format!("Shared by {by}").into(),
        ("memo", _) if !source.text.is_empty() => format!("“{}”", short(&source.text)).into(),
        _ if source.title.is_empty() => kind_in_words(&source.kind).into(),
        _ => short(&source.title).into(),
    }
}

/// What it is, who said so, and when.
pub fn details(source: &WikiSource) -> SharedString {
    let mut words = Vec::new();
    match source.kind.as_str() {
        "hand" | "shared" => {}
        "memo" => {
            words.extend(source.by.clone());
            if source.talk.is_some() {
                words.push(if source.is_chat { "Chat" } else { "Assistant" }.into());
            }
        }
        "web" => words.push(host(source.address.as_deref().unwrap_or_default()).to_owned()),
        kind => {
            words.push(kind_in_words(kind));
            words.extend(source.by.clone());
        }
    }
    if let Some(at) = source.at {
        words.push(at.to_zoned_datetime(TimeZone::system()).strftime("%-d %B %Y").to_string());
    }
    if source.outside {
        words.push("From outside your home".into());
    }
    words.join(" · ").into()
}

/// The number that each source of a page has for whoever reads it. Somebody who wrote on the page twice in one day is one
/// source to them.
pub fn numbers(sources: &[WikiSource]) -> Vec<u32> {
    let mut seen: Vec<(SharedString, SharedString)> = Vec::new();
    let number = |source: &WikiSource| {
        let words = (title(source), details(source));
        let is_person = matches!(source.kind.as_str(), "hand" | "shared");
        let known = seen.iter().position(|seen| is_person && *seen == words);
        let at = known.unwrap_or_else(|| {
            seen.push(words);
            seen.len() - 1
        });
        at as u32 + 1
    };
    sources.iter().map(number).collect()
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

/// What to say to the hub to have it on a page for other people as well. `None` for what somebody wrote themselves.
pub fn again(source: &WikiSource) -> Option<NewWikiSource> {
    if let Some(address) = source.address.clone() {
        return Some(NewWikiSource::Web { address });
    }
    match (&source.part, source.thing) {
        (Some(part), Some(id)) => Some(NewWikiSource::Thing { source: part.clone(), id }),
        _ => (source.kind == "memo").then(|| NewWikiSource::Thing { source: "memos".into(), id: source.id }),
    }
}

/// Opens what was said, for whoever can read that chat.
pub fn said(talk: Uuid, message: Option<Uuid>, is_chat: bool, cx: &App) -> Option<Go> {
    let (source, kind) = if is_chat { ("messages", "chat") } else { ("conversations", "conversation") };
    let (source, kind) = (source.into(), kind.into());
    Reference { source, id: talk, kind, part: message, at: None, audience: Audience::Home }.way(cx)
}

/// Opens it. `None` for what there is only in the wiki.
pub fn way(source: &WikiSource, cx: &App) -> Option<Go> {
    if let Some(address) = source.address.clone().filter(|address| is_safe(address)) {
        return Some(Rc::new(move |_, cx| cx.open_url(&address)));
    }
    if let Some(talk) = source.talk {
        return said(talk, source.message, source.is_chat, cx);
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

fn host(address: &str) -> &str {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    host.strip_prefix("www.").unwrap_or(host)
}

pub fn short(text: &str) -> String {
    shortened(text, LONGEST)
}

pub fn shortened(text: &str, longest: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match text.char_indices().nth(longest) {
        Some((at, _)) => format!("{}…", text[..at].trim_end()),
        None => text,
    }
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
                .rounded(px(10.))
                .bg(c.flyout)
                .border_1()
                .border_color(c.flyout_border)
                .shadow_lg()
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
                                .child(div().text_caption(&style).child(details(&self.source))),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_person_is_one_source_a_day() {
        let source = |kind: &str, by: &str, at: &str| WikiSource {
            id: Uuid::now_v7(),
            kind: kind.into(),
            title: "Contract.pdf".into(),
            part: None,
            thing: None,
            address: None,
            text: String::new(),
            by: Some(by.into()),
            at: Some(at.parse().unwrap()),
            talk: None,
            message: None,
            is_chat: false,
            outside: false,
        };
        let sources = [
            source("hand", "Emma", "2026-05-04T11:00:00Z"),
            source("file", "Emma", "2026-05-04T11:00:00Z"),
            source("hand", "Emma", "2026-05-04T12:00:00Z"),
            source("hand", "Leo", "2026-05-04T12:00:00Z"),
            source("hand", "Emma", "2026-05-08T12:00:00Z"),
            // Two files can have one name.
            source("file", "Emma", "2026-05-04T11:00:00Z"),
        ];
        assert_eq!(numbers(&sources), [1, 2, 1, 3, 4, 5]);
    }
}
