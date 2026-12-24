//! The screens for letters, invoices and invitations.
//!
//! [`page`] holds what is shown. On its left is everything somebody handed in, in the middle the [`letter`], and beside
//! it a [`proposal`] for each thing to remember. [`hand_in`] brings files to the hub, whatever page is open.

mod edit;
mod hand_in;
mod letter;
mod page;
mod proposal;

use std::rc::Rc;

use gpui_kit::{App, Context, Task, Window};
use hub_app::{Account, Hit, Loaded, Section, go_to_and, keep, online, set_badge};
use hub_client::protocol::papers::Paper;
use hub_ui::Icon;
use uuid::Uuid;

/// The tables on the hub that say what there is to see here.
const TOPICS: &[&str] = &["papers", "paper_proposals"];
const LETTER: Icon = Icon::Named("mail-open");

pub const PAPERWORK: Section =
    Section::new("paperwork", "Paperwork", LETTER, |window, cx| page::Paperwork::of(window, cx).into())
        .size(1240., 800.)
        .starts(|cx| drop(keep(cx, Waiting::new)))
        .finds(find)
        .creates("Read a letter", |window, cx| {
            page::Paperwork::of(window, cx).update(cx, |page, cx| page.choose(window, cx));
        });

/// Counts the letters that somebody has to look at, for the number on the icon.
struct Waiting(Loaded<Vec<Paper>>);

impl Waiting {
    fn new(cx: &mut Context<Self>) -> Self {
        Loaded::follow(cx, TOPICS, |this: &mut Self| &mut this.0, |session| async move { session.papers().await });
        cx.observe_self(|this, cx| {
            let count = this.0.ready().map_or(0, |papers| papers.iter().filter(|paper| paper.waits()).count());
            set_badge(PAPERWORK.id, count, cx);
        })
        .detach();
        Self(Loaded::Loading)
    }
}

/// Shows a letter from anywhere in the app.
pub fn show_paper(paper: Uuid, cx: &mut App) {
    let show = move |window: &mut Window, cx: &mut App| {
        page::Paperwork::of(window, cx).update(cx, |page, cx| page.select(paper, cx));
    };
    go_to_and(PAPERWORK.id, show, cx);
}

fn find(words: &str, cx: &mut App) -> Task<Vec<Hit>> {
    let (session, words) = (Account::session(cx), words.to_owned());
    let answer = online(cx, async move { session.papers().await });
    cx.spawn(async move |_| {
        let papers = answer.await.unwrap_or_default().into_iter();
        let fits = |paper: &Paper| {
            let all = format!("{} {} {}", paper.title, paper.sender, paper.summary).to_lowercase();
            words.split_whitespace().all(|word| all.contains(word))
        };
        let hits = papers.filter(fits).take(5).map(|paper| {
            let id = paper.id;
            Hit {
                icon: LETTER,
                color: None,
                title: paper.title.into(),
                note: paper.sender.into(),
                open: Rc::new(move |_, cx| show_paper(id, cx)),
            }
        });
        hits.collect()
    })
}

/// Shows a letter, from anywhere in the app.
pub fn show(paper: uuid::Uuid, cx: &mut App) {
    go_to_and(
        PAPERWORK.id,
        move |window, cx| {
            page::Paperwork::of(window, cx).update(cx, |page, cx| page.select(paper, cx));
        },
        cx,
    );
}
