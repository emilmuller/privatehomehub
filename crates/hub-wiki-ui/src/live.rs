//! Tables, lists and charts on a page that show what is in the databases. They always show how things are now.

use std::{collections::HashMap, rc::Rc};

use futures::future::BoxFuture;
use gpui_kit::prelude::*;
use gpui_kit::{App, Entity, SharedString, Window};
use hub_client::{
    Error, Session,
    protocol::{
        screens::{Look, Touch},
        wiki::WikiPage,
        wiki_data::{LiveBlock, Shows},
    },
};
use hub_elements_ui::{Live, Program, Room, ask_to_change, press};
use hub_ui::{Icon, Picked};

/// Everything of a page that shows data, by the text of its line, so that nothing begins anew when another line changes.
pub type Blocks = HashMap<String, Entity<Live>>;

/// `before` are those that are there already.
pub fn blocks(page: &WikiPage, before: Option<&Blocks>, cx: &mut App) -> Blocks {
    let mut all = Blocks::new();
    for line in page.lines.iter().filter(|line| LiveBlock::read(&line.text).is_some()) {
        let there = before.and_then(|before| before.get(&line.text)).cloned();
        let block = there.unwrap_or_else(|| block(page, line.number, cx));
        all.insert(line.text.clone(), block);
    }
    all
}

fn block(page: &WikiPage, line: u32, cx: &mut App) -> Entity<Live> {
    let (of, id) = (page.card.of, page.card.id);
    let touch = move |session: Session, touch: Touch| -> BoxFuture<'static, Result<Look, Error>> {
        Box::pin(async move { session.wiki_data(of, id, line, &touch).await })
    };
    let program = Program {
        name: for_the_ai(page, line).into(),
        room: Room::Between,
        on: None,
        widget: None,
        is_live: true,
        touch: Rc::new(touch),
        ask: Rc::new(press),
    };
    cx.new(|cx| Live::new(program, cx))
}

/// What the assistant calls it.
fn for_the_ai(page: &WikiPage, line: u32) -> String {
    format!("The live block in line {line} of the wiki page “{}”", page.card.name)
}

/// Somebody says what should be different about it.
pub fn change(page: &WikiPage, line: u32, window: &mut Window, cx: &mut App) {
    let hint = "For example: only this year, or add what each one cost";
    ask_to_change("Change with assistant", for_the_ai(page, line), hint, window, cx);
}

/// How somebody can choose to see the rows.
pub fn choices() -> Vec<Picked> {
    let words = |shows: &Shows| -> (SharedString, Icon) {
        match shows {
            Shows::Table => ("Table".into(), Icon::Table),
            Shows::List => ("List".into(), Icon::Named("list")),
            Shows::Line => ("Line chart".into(), Icon::Named("growth")),
            Shows::Bar => ("Bar chart".into(), Icon::Named("chart")),
            Shows::Donut => ("Donut chart".into(), Icon::Named("pie")),
        }
    };
    Shows::ALL.iter().map(words).map(|(words, icon)| Picked::from(words).icon(icon)).collect()
}
