//! The tables of the databases, which belong to the wiki like its pages. [`AllTables`] lists them. [`table`] shows one of
//! them and lets people change it, in a [`grid`] or in the form of a [`row`], which also shows its [`origins`].

mod grid;
mod origins;
mod row;
mod table;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, EventEmitter, Role, Window, div, px};
use hub_app::{Loaded, audiences, seen_by, words::many};
use hub_client::protocol::tables::TableCard;
use hub_ui::{
    ActiveStyle, Button, Card, Icon, Kind, PAGE_EDGE, Reachable, Scrolls, StyledText, Toolbar, page_column, screen,
    section,
};

pub use table::TablePage;

use crate::{reading::Leads, sign::sign_of_table};

/// All tables that this person can see.
pub struct AllTables {
    tables: Loaded<Vec<TableCard>>,
    /// Whether those are shown too that every hub has.
    has_built_in: bool,
}

impl EventEmitter<Leads> for AllTables {}

impl AllTables {
    pub fn new(cx: &mut Context<Self>) -> Self {
        // The assistant can make a new one at any time, and every change to one can add a row.
        Loaded::follow_closely(
            cx,
            &["wiki"],
            |this: &mut Self| &mut this.tables,
            |session| async move { session.wiki_tables().await },
            |_| true,
        );
        Self { tables: Loaded::Loading, has_built_in: false }
    }

    fn line(&self, at: usize, card: &TableCard, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let (of, name) = (card.of, card.name.clone());
        let about = Some(card.about.clone()).filter(|about| !about.is_empty());
        div()
            .id(card.name.clone())
            .role(Role::Button)
            .aria_label(card.title.clone())
            .flex()
            .items_center()
            .gap(px(14.))
            .px(px(16.))
            .py(px(11.))
            .when(at > 0, |this| this.border_t_1().border_color(c.divider))
            .hover(|this| this.bg(c.subtle_hover))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Leads::Table(of, name.clone()))))
            .reachable(cx)
            .child(sign_of_table(card, px(22.), cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(div().text_strong(&style).truncate().child(card.title.clone()))
                    .children(about.map(|about| div().text_caption(&style).truncate().child(about))),
            )
            .child(div().flex_none().text_caption(&style).child(many(card.rows as usize, "row", "rows")))
            .child(Icon::ChevronRight.size(px(14.)).flex_none().text_color(c.text_tertiary))
            .into_any_element()
    }

    /// Those that this is true for, below the name of everyone who can see them.
    fn groups(&self, is_wanted: impl Fn(&TableCard) -> bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let tables = self.tables.ready().map_or(&[][..], |tables| tables);
        let mut groups = Vec::new();
        for of in audiences(cx) {
            let cards = tables.iter().filter(|card| card.of == of && is_wanted(card)).enumerate();
            let lines: Vec<AnyElement> = cards.map(|(at, card)| self.line(at, card, cx)).collect();
            if !lines.is_empty() {
                groups.push(
                    section(seen_by(of, cx), "", cx).child(Card::new().flush().children(lines)).into_any_element(),
                );
            }
        }
        groups
    }
}

impl Render for AllTables {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let body = if self.tables.ready().is_some() {
            let own = self.groups(|card| !card.is_from_hub, cx);
            let nothing = own.is_empty().then(|| {
                let words = "No tables yet. Ask your assistant to keep track of something, such as what you read or \
                             when the filters were changed.";
                Card::new().child(div().text_note(&style).child(words))
            });
            let label = if self.has_built_in { "Hide built-in tables" } else { "Show built-in tables" };
            let turn = Button::new("built-in", label).kind(Kind::Subtle).on_click(cx.listener(|this, _, _, cx| {
                this.has_built_in = !this.has_built_in;
                cx.notify();
            }));
            let built_in = if self.has_built_in { self.groups(|card| card.is_from_hub, cx) } else { Vec::new() };
            let note = self.has_built_in.then(|| {
                let words = "Your apps keep their data in these tables. Change it in the app, such as an event in the \
                             calendar.";
                div().text_note(&style).child(words)
            });
            div()
                .flex()
                .flex_col()
                .gap(px(26.))
                .children(own)
                .children(nothing)
                .child(div().flex().child(turn))
                .children(note)
                .children(built_in)
                .into_any_element()
        } else {
            self.tables.show(cx, |_| div().into_any_element())
        };
        let about = "What your assistant keeps in rows and columns, such as services, payments or readings. You can \
                     change everything here, and show a table or a chart of it on a page.";
        let content = div().id("wiki-tables").size_full().scrolls().px(PAGE_EDGE).pt(px(18.)).pb(px(48.)).child(
            page_column()
                .gap(px(26.))
                .child(div().text_body(&style).text_color(c.text_secondary).child(about))
                .child(body),
        );
        screen(Toolbar::new("Tables").inner(), content, cx)
    }
}
