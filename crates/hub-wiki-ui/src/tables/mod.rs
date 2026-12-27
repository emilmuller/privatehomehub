//! The tables of the databases, which belong to the wiki like its pages. [`AllTables`] lists them. [`table`] shows one of
//! them and lets people change it, in a [`grid`] or in the form of a [`row`] or a [`column`].

mod column;
mod grid;
mod row;
mod table;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, EventEmitter, Role, SharedString, Window, div, px};
use hub_app::{AccessChip, Fact, Loaded, seen_by, seen_by_option, seen_by_whom, words::many};
use hub_client::protocol::{Audience, tables::TableCard};
use hub_ui::{
    ActiveStyle, Button, Card, Choice, Icon, Kind, PAGE_EDGE, Reachable, Scrolls, StyledText, Toolbar, page_column,
    screen, section, smooth,
};

pub use table::TablePage;

use crate::{reading::Leads, sign::sign_of_table};

/// All tables that this person can see.
pub struct AllTables {
    tables: Loaded<Vec<TableCard>>,
    /// Whether those are shown too that are empty, and those that the hub keeps for itself.
    has_all: bool,
}

impl EventEmitter<Leads> for AllTables {}

impl AllTables {
    pub fn new(cx: &mut Context<Self>) -> Self {
        // The assistant can make a new one at any time, and every change to one can add a row.
        Loaded::follow_closely(
            cx,
            &["wiki"],
            |this: &mut Self| &mut this.tables,
            |session| async move { session.tables().await },
            |_| true,
        );
        Self { tables: Loaded::Loading, has_all: false }
    }

    fn line(&self, at: usize, card: &TableCard, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let name = card.name.clone();
        let about = Some(card.about.clone()).filter(|about| !about.is_empty());
        let seen_by = card.seen_by.iter().enumerate().map(|(at, of)| {
            AccessChip::of(("seen-by", at), *of, seen_by_whom(*of, cx), [Fact::in_the_database()]).icon_only()
        });
        div()
            .id(SharedString::from(card.name.clone()))
            .role(Role::Button)
            .aria_label(card.title.clone())
            .flex()
            .items_center()
            .gap(px(14.))
            .px(px(16.))
            .py(px(11.))
            .when(at > 0, |this| this.border_t_1().border_color(c.divider))
            .hover(|this| this.bg(c.subtle_hover))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Leads::Table(name.clone()))))
            .reachable(cx)
            .child(sign_of_table(card, px(24.), cx))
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
            .child(div().flex_none().flex().gap(px(6.)).children(seen_by.collect::<Vec<_>>()))
            .child(div().flex_none().text_caption(&style).child(many(card.rows as usize, "row", "rows")))
            .child(Icon::ChevronRight.size(px(14.)).flex_none().text_color(c.text_tertiary))
            .into_any_element()
    }

    /// Those that this is true for. Nothing if there are none.
    fn those(&self, is_wanted: impl Fn(&TableCard) -> bool, cx: &mut Context<Self>) -> Option<Card> {
        let tables = self.tables.ready().map_or(&[][..], |tables| tables);
        let cards = tables.iter().filter(|card| is_wanted(card)).enumerate();
        let lines: Vec<AnyElement> = cards.map(|(at, card)| self.line(at, card, cx)).collect();
        (!lines.is_empty()).then(|| Card::new().flush().children(lines))
    }

    fn all(&self, tables: &[TableCard], cx: &mut Context<Self>) -> AnyElement {
        let has_all = self.has_all;
        let own = self.those(|card| !card.is_from_hub, cx).unwrap_or_else(|| {
            let words = "No tables yet. Ask your assistant to keep track of something, such as what you read or when the \
                         filters were changed.";
            Card::new().child(div().text_note(&cx.style()).child(words))
        });
        let is_used = |card: &TableCard| card.is_from_hub && !card.is_system() && card.rows > 0;
        let is_built_in = move |card: &TableCard| is_used(card) || (has_all && card.is_from_hub && !card.is_system());
        let built_in = self.those(is_built_in, cx).map(|lines| {
            let about = "Your apps keep their data here. Edit it in the app, such as an event in the calendar.";
            section("Built-in tables", about, cx).child(lines)
        });
        let system = has_all.then(|| self.those(TableCard::is_system, cx)).flatten().map(|lines| {
            let about = "The hub needs these tables to work. Their names and descriptions are for your assistant and for \
                         developers.";
            section("System tables", about, cx).child(lines)
        });
        let more = tables.iter().any(|card| card.is_from_hub && !is_used(card)).then(|| {
            let label = if has_all { "Show fewer tables".into() } else { format!("Show all {} tables", tables.len()) };
            let turn = Button::new("all-tables", label).kind(Kind::Subtle).on_click(cx.listener(|this, _, _, cx| {
                this.has_all = !this.has_all;
                cx.notify();
            }));
            div().flex().ml(px(-10.)).child(turn)
        });
        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(section("Custom tables", "", cx).child(own))
            .children(built_in)
            .children(more)
            .child(smooth("system-tables").children(system))
            .into_any_element()
    }
}

impl Render for AllTables {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let body = match self.tables.ready() {
            Some(tables) => {
                let tables = tables.clone();
                self.all(&tables, cx)
            }
            None => self.tables.show(cx, |_| div().into_any_element()),
        };
        let about = "What your assistant keeps in rows and columns, such as services, payments or readings. Each table is \
                     here once, and its rows say who can see them. You can also show a table or a chart of it on a page.";
        let content = div().id("wiki-tables").size_full().scrolls().px(PAGE_EDGE).pt(px(18.)).pb(px(48.)).child(
            page_column()
                .gap(px(14.))
                .child(div().text_body(&style).text_color(c.text_secondary).child(about))
                .child(body),
        );
        screen(Toolbar::new("Tables").inner(), content, cx)
    }
}

/// Everybody who sees something, in words: “Everyone at home and Parents”.
fn all_of(of: &[Audience], cx: &App) -> String {
    let names: Vec<String> = of.iter().map(|of| seen_by(*of, cx).to_string()).collect();
    match names.split_last() {
        Some((last, before)) if !before.is_empty() => format!("{} and {last}", before.join(", ")),
        _ => names.concat(),
    }
}

/// Who should see something new, among those who have the table.
fn seen_by_one_of(of: &[Audience], chosen: usize, cx: &App) -> Choice {
    let options = of.iter().map(|of| seen_by_option(*of, cx)).collect();
    Choice::new("visible-to", options, Some(chosen)).label("Visible to")
}
