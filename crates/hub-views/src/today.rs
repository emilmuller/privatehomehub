//! What is the matter today, together with what somebody has just settled and the hub doesn't know yet.

use std::collections::HashMap;

use hub_protocol::{
    day::{Brief, Day},
    notices::{Notice, Thing},
};
use jiff::civil::Date;

/// The kind of what the assistant suggests, which waits for a yes.
pub const SUGGESTION: &str = "assistant:suggestion";
/// What the hub says as well once it knows.
const IS_AT_IT: &str = "The assistant is working on it";

#[derive(Debug, Default)]
pub struct Known {
    day: Option<Day>,
    /// The words on the screen. They stay for as long as they are true.
    brief: Brief,
    /// Better words for the same, until nobody is reading the others.
    better: Option<Brief>,
    /// What somebody has just settled or waved off, and from which answer on the hub knows it.
    settled: HashMap<String, Option<u64>>,
    /// Those of them that the assistant does something about now, and what that is.
    begun: HashMap<String, String>,
    asked: u64,
    answered: u64,
}

impl Known {
    /// Call it before asking the hub. Returns the number of the question, for [`take`](Self::take).
    pub fn ask(&mut self) -> u64 {
        self.asked += 1;
        self.asked
    }

    pub fn take(&mut self, number: u64, day: Day, somebody_reads: bool) {
        // Answers can overtake each other.
        if number < self.answered {
            return;
        }
        self.answered = number;
        self.settled.retain(|_, known_from| known_from.is_none_or(|from| number < from));
        self.begun.retain(|id, _| self.settled.contains_key(id));
        if day.brief.facts != self.brief.facts || self.brief.pieces.is_empty() {
            (self.brief, self.better) = (day.brief.clone(), None);
        } else if day.brief.pieces != self.brief.pieces {
            self.better = Some(day.brief.clone());
            if !somebody_reads {
                self.improve();
            }
        }
        self.day = Some(day);
    }

    /// Takes the better words, at a moment when nobody is reading. Returns whether there were any.
    pub fn improve(&mut self) -> bool {
        self.better.take().map(|better| self.brief = better).is_some()
    }

    /// Whether the hub has said what is on today.
    pub fn has_day(&self) -> bool {
        self.day.is_some()
    }

    pub fn brief(&self) -> &Brief {
        &self.brief
    }

    /// The day that matters now: today, or tomorrow when nothing is left of today.
    pub fn date(&self, today: Date) -> Date {
        // A tablet on the wall can stay on for weeks, and the answer may be from yesterday.
        self.day.as_ref().map_or(today, |day| day.date.max(today))
    }

    /// Everything that is the matter, the most important first.
    pub fn notices(&self) -> Vec<Notice> {
        let all = self.day.iter().flat_map(|day| &day.notices);
        all.filter(|notice| !self.settled.contains_key(&notice.id)).cloned().collect()
    }

    /// The same for the place that they are about. What somebody has just said yes to stays there, and says that it is
    /// being done.
    pub fn notices_about(&self, thing: &Thing) -> Vec<Notice> {
        let all = self.day.iter().flat_map(|day| &day.notices);
        let its = all.filter(|notice| notice.about.as_ref() == Some(thing));
        let now = |notice: &Notice| match (self.begun.get(&notice.id), self.settled.contains_key(&notice.id)) {
            (Some(what), true) => {
                Some(Notice { title: what.clone(), text: IS_AT_IT.into(), presses: vec![], ..notice.clone() })
            }
            (None, true) => None,
            (_, false) => Some(notice.clone()),
        };
        its.filter_map(now).collect()
    }

    /// It is gone from the screen before the hub has answered.
    pub fn settle(&mut self, notice: &str) {
        self.settled.insert(notice.into(), None);
    }

    /// The same for one with a button that somebody has pressed.
    pub fn press(&mut self, notice: &Notice, label: &str) {
        if notice.kind == SUGGESTION {
            self.begun.insert(notice.id.clone(), label.into());
        }
        self.settle(&notice.id);
    }

    /// The hub has done it, so the answer to the question that was just asked is the first without it.
    pub fn is_known(&mut self, notice: &str) {
        if let Some(known_from) = self.settled.get_mut(notice) {
            *known_from = Some(self.asked);
        }
    }

    /// The hub could not do it, so it is there again.
    pub fn failed(&mut self, notice: &str) {
        self.settled.remove(notice);
        self.begun.remove(notice);
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::{
        day::Piece,
        notices::{ThingKind, Weight},
    };
    use jiff::civil::date;

    use super::*;

    fn notice(id: &str, kind: &str) -> Notice {
        Notice {
            id: id.into(),
            kind: kind.into(),
            icon: String::new(),
            title: "Book the dentist".into(),
            text: "For Leo.".into(),
            weight: Weight::Note,
            at: None,
            people: vec![],
            private: false,
            about: Some(Thing { kind: ThingKind::Event, id: "dentist".into() }),
            opens: None,
            presses: vec![],
        }
    }

    fn day(notices: &[Notice], brief: Brief) -> Day {
        Day { date: date(2026, 12, 26), brief, notices: notices.to_vec() }
    }

    fn ids(notices: &[Notice]) -> Vec<&str> {
        notices.iter().map(|notice| notice.id.as_str()).collect()
    }

    #[test]
    fn what_somebody_settled_stays_away_until_the_hub_knows_it() {
        let (late, idea) = (notice("late", "chores:late"), notice("idea", SUGGESTION));
        let all = day(&[late.clone(), idea.clone()], Brief::default());
        let (mut known, about) = (Known::default(), late.about.clone().unwrap());
        let first = known.ask();
        known.take(first, all.clone(), true);
        known.press(&late, "Done");
        known.press(&idea, "Book it");
        assert!(known.notices().is_empty());
        let there = known.notices_about(&about);
        assert_eq!((ids(&there), &*there[0].title, &*there[0].text), (vec!["idea"], "Book it", IS_AT_IT));

        // Asked before the hub had done it, and answered after that.
        let before = known.ask();
        let after = known.ask();
        known.is_known("late");
        known.take(before, all.clone(), true);
        assert!(known.notices().is_empty());
        known.failed("idea");
        assert_eq!(ids(&known.notices()), ["idea"]);
        known.take(after, all.clone(), true);
        assert_eq!(ids(&known.notices()), ["late", "idea"], "it is late once more");
        known.take(before, day(&[], Brief::default()), true);
        assert_eq!(known.notices().len(), 2, "an older answer");
        assert_eq!(known.date(date(2026, 12, 30)), date(2026, 12, 30));
    }

    #[test]
    fn better_words_wait_until_nobody_reads() {
        let brief = |text: &str| Brief {
            pieces: vec![Piece { text: text.into(), opens: None }],
            facts: "one".into(),
            ..Brief::default()
        };
        let mut known = Known::default();
        known.take(1, day(&[], brief("A quiet day")), true);
        known.take(2, day(&[], brief("A quiet day at home")), true);
        assert_eq!(known.brief().text(), "A quiet day");
        assert!(known.improve() && !known.improve());
        assert_eq!(known.brief().text(), "A quiet day at home");
        known.take(3, day(&[], brief("Quiet")), false);
        assert_eq!(known.brief().text(), "Quiet");
    }
}
