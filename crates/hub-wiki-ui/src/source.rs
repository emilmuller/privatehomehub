//! Where something on a page is known from: what a source says, and how to choose one.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, SharedString, Window, div, px};
use hub_app::{Account, online};
use hub_client::protocol::{
    Audience,
    wiki::{NewWikiSource, WikiSource},
};
pub use hub_fields_ui::source::{icon, icon_of_place, said, way};
use hub_find_ui::{Chosen, choose_source};
use hub_ui::{ActiveStyle, Icon, OnGlass, StyledText, raised};
use hub_views::wiki_sources::{details, short, title};
use jiff::tz::TimeZone;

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
