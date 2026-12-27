//! All pages of the wiki, by what they are about.

use std::{collections::HashSet, rc::Rc};

use gpui_kit::{App, Context, Entity};
use hub_app::{HomePeople, Loaded, keep};
use hub_client::protocol::{Audience, wiki::WikiCard};
use hub_views::wiki::subjects::{Subject, put_together};
use uuid::Uuid;

/// All pages, for the wiki and for the instructions and skills. Whoever observes it hears of every change.
pub struct Pages {
    cards: Loaded<Vec<WikiCard>>,
    subjects: Rc<[Subject]>,
}

impl Pages {
    /// The same ones for every window. A link leads to the wiki or to the assistant, depending on what the page is, so they
    /// have to be known before somebody opens either of them.
    pub fn all(cx: &mut App) -> Entity<Self> {
        keep(cx, Self::new)
    }

    fn new(cx: &mut Context<Self>) -> Self {
        // First, so that everybody else who hears of a change finds the subjects as they are by then.
        cx.observe_self(|this, cx| this.subjects = subjects(this.cards(), cx).into()).detach();
        cx.observe_global::<HomePeople>(|_, cx| cx.notify()).detach();
        Loaded::follow(cx, &["wiki"], |this: &mut Self| &mut this.cards, |session| async move { session.wiki().await });
        Self { cards: Loaded::Loading, subjects: Rc::new([]) }
    }

    pub fn loaded(&self) -> &Loaded<Vec<WikiCard>> {
        &self.cards
    }

    pub fn cards(&self) -> &[WikiCard] {
        self.cards.ready().map_or(&[], |cards| cards)
    }

    pub fn card(&self, of: Audience, id: Uuid) -> Option<&WikiCard> {
        self.cards().iter().find(|card| card.of == of && card.id == id)
    }

    pub fn subjects(&self) -> Rc<[Subject]> {
        self.subjects.clone()
    }

    pub fn subject(&self, of: Audience, id: Uuid) -> Option<&Subject> {
        self.subjects.iter().find(|subject| subject.has(of, id))
    }

    /// Shows pages in another folder before the hub has said so.
    pub fn move_to(&mut self, folder: &str, ids: &HashSet<Uuid>, cx: &mut Context<Self>) {
        for card in self.cards.ready_mut().into_iter().flatten().filter(|card| ids.contains(&card.id)) {
            folder.clone_into(&mut card.folder);
        }
        cx.notify();
    }
}

fn subjects(cards: &[WikiCard], cx: &App) -> Vec<Subject> {
    let people = HomePeople::by_name(cx);
    put_together(cards, |name| people(name))
}
