//! What keeps happening because somebody said so, whichever part of the hub does it: the scheduled tasks, the mail rules.
//!
//! The instructions in the wiki show all of it. What is there for an instruction stands right below it, so that people
//! see what became of what they told their assistant.

use futures::future::BoxFuture;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ElementId, Entity, Global, Pixels};
use hub_client::{Error, Session, protocol::wiki::InstructionIn};
use hub_ui::{ActiveStyle, Icon, progress_ring};
use uuid::Uuid;

use crate::{Loaded, keep};

/// One of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    pub id: Uuid,
    pub icon: Icon,
    pub title: String,
    /// When it does what.
    pub about: String,
    pub state: StandingState,
    pub there_for: Option<ThereFor>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandingState {
    On,
    Paused,
    /// The assistant works out what it has to do.
    SettingUp,
    /// It waits for an answer.
    Asks,
    Failed,
    /// It was only for once.
    Done,
}

impl StandingState {
    /// The icon of something in this state.
    pub fn sign(self, icon: Icon, key: impl Into<ElementId>, size: Pixels, cx: &App) -> AnyElement {
        let c = &cx.style().colors;
        match self {
            Self::On | Self::Asks => icon.size(size).text_color(c.accent_text).into_any_element(),
            Self::Paused => icon.size(size).text_color(c.text_disabled).into_any_element(),
            Self::SettingUp => progress_ring(key, size, cx).into_any_element(),
            Self::Failed => Icon::Warning.size(size).text_color(c.waiting_text).into_any_element(),
            Self::Done => Icon::Success.size(size).text_color(c.accent_text).into_any_element(),
        }
    }
}

/// Why it is there. It goes away together with this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThereFor {
    Instruction(InstructionIn),
    /// Something else that keeps happening, such as the task that needs a rule.
    Standing(Uuid),
}

/// All that one part of the hub does like this.
#[derive(Clone, Copy)]
pub struct StandingKind {
    /// What people call them, such as `Mail rules`.
    pub name: &'static str,
    /// Where they come from, in a sentence.
    pub about: &'static str,
    /// What stands there while there are none.
    pub none: &'static str,
    /// What the hub says when something about them changes, see [`on_change`](crate::on_change).
    pub topics: &'static [&'static str],
    pub fetch: fn(Session) -> BoxFuture<'static, Result<Vec<Standing>, Error>>,
    pub open: fn(Uuid, &mut App),
    /// Opens the page with all of them.
    pub open_all: fn(&mut App),
}

#[derive(Default)]
struct Kinds(Vec<StandingKind>);

impl Global for Kinds {}

/// Adds a kind. Call it when the section [starts](crate::Section::starts).
pub fn offer_standing(kind: StandingKind, cx: &mut App) {
    let kinds = &mut cx.default_global::<Kinds>().0;
    if kinds.iter().all(|other| other.name != kind.name) {
        kinds.push(kind);
    }
}

/// All of them, as they are on the hub now.
pub struct Standings(Vec<(StandingKind, Loaded<Vec<Standing>>)>);

impl Standings {
    pub fn of(cx: &mut App) -> Entity<Self> {
        let kinds = cx.default_global::<Kinds>().0.clone();
        keep(cx, |cx| {
            for (index, kind) in kinds.iter().enumerate() {
                Loaded::follow(cx, kind.topics, move |this: &mut Self| &mut this.0[index].1, kind.fetch);
            }
            Self(kinds.into_iter().map(|kind| (kind, Loaded::Loading)).collect())
        })
    }

    fn all(&self) -> impl Iterator<Item = (StandingKind, &Standing)> {
        self.0.iter().flat_map(|(kind, all)| all.ready().into_iter().flatten().map(|one| (*kind, one)))
    }

    /// What is there for one thing, such as an instruction.
    pub fn there_for(&self, why: ThereFor) -> Vec<(StandingKind, &Standing)> {
        self.all().filter(|(_, one)| one.there_for == Some(why)).collect()
    }

    /// Those of each kind that do not stand below anything else. A kind that has all of its own below something is not
    /// among them.
    pub fn on_their_own(&self) -> Vec<(StandingKind, Loaded<Vec<Standing>>)> {
        let is_own = |one: &&Standing| match one.there_for {
            None => true,
            Some(ThereFor::Instruction(_)) => false,
            Some(ThereFor::Standing(id)) => self.all().all(|(_, other)| other.id != id),
        };
        let own = |all: &Loaded<Vec<Standing>>| match all {
            Loaded::Ready(all) => Loaded::Ready(all.iter().filter(is_own).cloned().collect()),
            other => other.clone(),
        };
        let has_own = |(all, own): (&Loaded<Vec<Standing>>, &Loaded<Vec<Standing>>)| {
            all.ready().is_none_or(Vec::is_empty) || own.ready().is_some_and(|own| !own.is_empty())
        };
        let kinds = self.0.iter().map(|(kind, all)| (*kind, all, own(all)));
        kinds.filter(|(_, all, own)| has_own((all, own))).map(|(kind, _, own)| (kind, own)).collect()
    }
}

#[cfg(test)]
mod tests {
    use hub_client::protocol::{Audience, wiki::Instruction};

    use super::*;

    const TASKS: StandingKind = StandingKind {
        name: "Scheduled tasks",
        about: "",
        none: "No scheduled tasks",
        topics: &[],
        fetch: |_| Box::pin(async { Ok(vec![]) }),
        open: |_, _| {},
        open_all: |_| {},
    };
    const RULES: StandingKind = StandingKind { name: "Mail rules", ..TASKS };

    fn one(id: u128, there_for: Option<ThereFor>) -> Standing {
        let (id, state) = (Uuid::from_u128(id), StandingState::On);
        Standing { id, icon: Icon::Clock, title: String::new(), about: String::new(), state, there_for }
    }

    #[test]
    fn everything_stands_below_what_it_is_there_for() {
        let at = Instruction { page: Uuid::from_u128(9), line: 3 };
        let line = ThereFor::Instruction(InstructionIn { of: Audience::Private, at });
        let task = |id| Some(ThereFor::Standing(Uuid::from_u128(id)));
        let all = Standings(vec![
            (TASKS, Loaded::Ready(vec![one(1, Some(line)), one(2, None)])),
            // The task of the last one is over, so it is not among them anymore.
            (RULES, Loaded::Ready(vec![one(3, task(1)), one(4, task(2)), one(5, None), one(6, task(7))])),
        ]);
        let ids = |why: ThereFor| -> Vec<u128> {
            all.there_for(why).into_iter().map(|(_, one)| one.id.as_u128()).collect()
        };
        assert_eq!(ids(line), [1]);
        assert_eq!(ids(ThereFor::Standing(Uuid::from_u128(1))), [3]);
        assert_eq!(ids(ThereFor::Standing(Uuid::from_u128(2))), [4]);
        let own: Vec<Vec<u128>> = all
            .on_their_own()
            .into_iter()
            .map(|(_, all)| all.ready().unwrap().iter().map(|one| one.id.as_u128()).collect())
            .collect();
        assert_eq!(own, [vec![2], vec![5, 6]]);
        let nothing = Standings(vec![(TASKS, Loaded::Ready(vec![one(1, Some(line))])), (RULES, Loaded::Ready(vec![]))]);
        let names: Vec<&str> = nothing.on_their_own().into_iter().map(|(kind, _)| kind.name).collect();
        assert_eq!(names, ["Mail rules"]);
    }
}
