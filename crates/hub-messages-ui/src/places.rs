//! Where everybody is at this moment. Apart from the chats, because somebody who walks sends a position every few
//! seconds, and only what shows it should be drawn again.

use std::{collections::HashMap, time::Duration};

use gpui_kit::{App, AppContext, Context, Entity, SharedString, Subscription};
use hub_app::keep;
use hub_client::messenger::Position;
use hub_map_ui::Pieces;
use hub_position::Problem;
use jiff::Timestamp;
use uuid::Uuid;

use crate::{chats::Chats, whereabouts::Somebody};

/// How often what is said about time is looked at again while somebody shares where they are.
const TICK: Duration = Duration::from_secs(20);

#[derive(Default)]
pub struct Places {
    /// By share.
    positions: HashMap<Uuid, Position>,
    /// Why this device cannot say where it is.
    lost: Option<Problem>,
    is_ticking: bool,
}

impl Places {
    /// The ones of whoever is signed in. Observe them to draw again when somebody moves or time goes on.
    pub fn of(cx: &mut App) -> Entity<Self> {
        keep(cx, |_| Self::default())
    }

    /// Where whoever shares this is, or was last.
    pub fn position(&self, share: Uuid) -> Option<Position> {
        self.positions.get(&share).copied()
    }

    pub fn lost(&self) -> Option<Problem> {
        self.lost
    }

    pub fn hear(&mut self, positions: HashMap<Uuid, Position>, cx: &mut Context<Self>) {
        if self.positions != positions {
            self.positions = positions;
            cx.notify();
        }
    }

    pub fn set_lost(&mut self, lost: Option<Problem>, cx: &mut Context<Self>) {
        self.lost = lost;
        cx.notify();
    }

    /// Time goes on while somebody shares where they are, also when nothing else happens.
    pub fn tick(&mut self, cx: &mut Context<Self>) {
        if self.is_ticking {
            return;
        }
        self.is_ticking = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let goes_on = this.update(cx, |this, cx| {
                    cx.notify();
                    this.is_ticking = Chats::of(cx).read(cx).view().sharing(Timestamp::now()).next().is_some();
                    this.is_ticking
                });
                if !goes_on.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }
}

/// What a view says about where people are. It is only drawn again when that is something else, and not with every step
/// that somebody takes.
pub struct Steady<T> {
    now: Entity<T>,
    _changes: [Subscription; 3],
}

impl<T: PartialEq + 'static> Steady<T> {
    pub fn new<V: 'static>(say: impl Fn(&mut App) -> T + Clone + 'static, cx: &mut Context<V>) -> Self {
        let first = say(cx);
        let now = cx.new(|_| first);
        cx.observe(&now, |_, _, cx| cx.notify()).detach();
        let again = {
            let now = now.clone();
            move |cx: &mut App| {
                let new = say(cx);
                now.update(cx, |now, cx| {
                    if *now != new {
                        *now = new;
                        cx.notify();
                    }
                });
            }
        };
        let (chats, places, pieces) = (Chats::of(cx), Places::of(cx), Pieces::of(cx));
        let (first, second, third) = (again.clone(), again.clone(), again);
        let changes = [
            cx.observe(&chats, move |_, _, cx| first(cx)),
            cx.observe(&places, move |_, _, cx| second(cx)),
            cx.observe(&pieces, move |_, _, cx| third(cx)),
        ];
        Self { now, _changes: changes }
    }

    pub fn get<'a>(&self, cx: &'a App) -> &'a T {
        self.now.read(cx)
    }
}

/// Where people are, in as few words as possible, by person.
pub type InShort = HashMap<Uuid, SharedString>;

pub fn where_people_are(cx: &mut App) -> InShort {
    let all = Somebody::all(cx);
    let people = all.into_iter().filter_map(|somebody| Some((somebody.person?, somebody)));
    let people: Vec<_> = people.collect();
    let mut short = InShort::new();
    for (person, somebody) in people {
        let words = somebody.words(cx);
        let first = words.split([',', '·']).next().unwrap_or(&words).trim().to_owned();
        short.insert(person, first.into());
    }
    short
}
