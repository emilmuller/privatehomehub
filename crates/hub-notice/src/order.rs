//! What comes first. It is decided here and nowhere else, so that every app and the assistant agree.

use std::collections::{HashMap, HashSet};

use hub_protocol::notices::{Notice, ThingKind, Weight};
use jiff::Timestamp;

/// Nobody reads more than this about one day. What stands on the thing that it is about comes on top.
const MOST: usize = 12;

/// Somebody who waves off so many of a kind, and never uses one, does not want it in front.
const ENOUGH: u32 = 3;

/// What somebody did with earlier notices.
#[derive(Debug, Default)]
pub struct Known {
    pub waved_off: HashSet<String>,
    /// Kinds that they do not want to hear of.
    pub unwanted: HashSet<String>,
    pub habits: HashMap<String, Habit>,
}

/// What somebody did with a kind of notice lately.
#[derive(Debug, Clone, Copy, Default)]
pub struct Habit {
    pub waved_off: u32,
    pub pressed: u32,
}

impl Habit {
    fn is_tired_of_it(self) -> bool {
        self.pressed == 0 && self.waved_off >= ENOUGH
    }
}

impl Known {
    /// Whether they have not said that they do not want to hear of it.
    pub fn wants(&self, notice: &Notice) -> bool {
        // Somebody who never wants to hear of batteries still has to hear of smoke, whatever its kind is called.
        let is_wanted = notice.weight == Weight::Danger || !self.unwanted.contains(&notice.kind);
        is_wanted && !self.waved_off.contains(&notice.id)
    }
}

/// Leaves out what is not wanted and what was noticed twice, and puts the rest in order.
pub fn arrange(mut notices: Vec<Notice>, known: &Known, now: Timestamp) -> Vec<Notice> {
    notices.retain(|notice| known.wants(notice));
    let is_tired_of = |notice: &Notice| known.habits.get(&notice.kind).is_some_and(|habit| habit.is_tired_of_it());
    for notice in &mut notices {
        if notice.weight == Weight::Matters && is_tired_of(notice) {
            notice.weight = Weight::Note;
        }
    }
    // What can be settled comes before what there is only to know. Then what has a time comes before what has none, the
    // next one first. What has begun counts as now.
    notices.sort_by_cached_key(|notice| {
        let at = notice.at.map_or(Timestamp::MAX, |at| at.max(now));
        (std::cmp::Reverse(notice.weight), is_tired_of(notice), notice.presses.is_empty(), at, notice.id.clone())
    });

    let mut arranged: Vec<Notice> = Vec::new();
    for notice in notices {
        let is_known =
            arranged.iter().any(|earlier| part(earlier) != part(&notice) && is_about_the_same(earlier, &notice));
        if !is_known {
            arranged.push(notice);
        }
    }
    let kept = arranged.into_iter().enumerate().filter(|(place, notice)| *place < MOST || is_shown_there(notice));
    kept.map(|(_, notice)| notice).collect()
}

/// Whether people see it on the thing that it is about, however much else there is.
fn is_shown_there(notice: &Notice) -> bool {
    notice.about.as_ref().is_some_and(|about| about.kind == ThingKind::Post)
}

fn part(notice: &Notice) -> &str {
    notice.id.split(':').next().unwrap_or_default()
}

/// A part knows itself whether two of its own notices say the same, so this is only for those of different parts.
fn is_about_the_same(one: &Notice, other: &Notice) -> bool {
    match (&one.about, &other.about) {
        (Some(one), Some(other)) => one.is_same(other),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use hub_protocol::notices::{Does, Press, Thing};

    use super::*;

    fn notice(id: &str, weight: Weight) -> Notice {
        Notice {
            id: id.into(),
            kind: id.split_once('#').map_or(id, |(kind, _)| kind).into(),
            icon: "🦷".into(),
            title: "Something is the matter".into(),
            text: String::new(),
            weight,
            at: None,
            people: vec![],
            private: false,
            about: None,
            opens: None,
            presses: vec![],
        }
    }

    fn ids(notices: &[Notice]) -> Vec<&str> {
        notices.iter().map(|notice| notice.id.as_str()).collect()
    }

    fn at(notice: Notice, hour: i64) -> Notice {
        Notice { at: Some(Timestamp::from_second(hour * 3600).unwrap()), ..notice }
    }

    fn about(notice: Notice, id: &str) -> Notice {
        Notice { about: Some(Thing::new(ThingKind::Event, id)), ..notice }
    }

    const NOW: Timestamp = Timestamp::UNIX_EPOCH;

    #[test]
    fn what_matters_most_and_soonest_comes_first() {
        let notices = vec![
            notice("letters:waits#1", Weight::Matters),
            at(notice("day:rain#1", Weight::Note), 1),
            at(notice("day:two-at-once#2", Weight::Matters), 9),
            at(notice("day:two-at-once#1", Weight::Matters), 5),
            at(notice("day:nobody-free#1", Weight::Urgent), 20),
        ];
        let arranged = arrange(notices, &Known::default(), NOW);
        let expected = ["day:nobody-free#1", "day:two-at-once#1", "day:two-at-once#2", "letters:waits#1", "day:rain#1"];
        assert_eq!(ids(&arranged), expected);
    }

    #[test]
    fn what_can_be_settled_comes_before_what_there_is_only_to_know() {
        let ask = Press { label: "Ask Rose".into(), does: Does::Ask("Can Rose take Leo?".into()) };
        let lift = Notice { presses: vec![ask], ..at(notice("day:nobody-free#1", Weight::Matters), 9) };
        let snow = |weight| at(notice("day:snow#1", weight), 5);
        let arranged = |weight| arrange(vec![snow(weight), lift.clone()], &Known::default(), NOW);
        assert_eq!(ids(&arranged(Weight::Matters)), ["day:nobody-free#1", "day:snow#1"]);
        assert_eq!(ids(&arranged(Weight::Urgent)), ["day:snow#1", "day:nobody-free#1"]);
    }

    #[test]
    fn what_was_waved_off_stays_away() {
        let notices = || vec![notice("day:rain#1", Weight::Note), notice("day:rain#2", Weight::Note)];
        let known = Known { waved_off: ["day:rain#1".into()].into(), ..Known::default() };
        assert_eq!(ids(&arrange(notices(), &known, NOW)), ["day:rain#2"]);
        let known = Known { unwanted: ["day:rain".into()].into(), ..Known::default() };
        assert!(arrange(notices(), &known, NOW).is_empty());
    }

    #[test]
    fn nobody_can_turn_off_danger() {
        let known = Known { unwanted: ["house:smoke".into()].into(), ..Known::default() };
        let notices = vec![notice("day:nobody-free#1", Weight::Urgent), notice("house:smoke#1", Weight::Danger)];
        assert_eq!(ids(&arrange(notices, &known, NOW)), ["house:smoke#1", "day:nobody-free#1"]);
    }

    #[test]
    fn what_somebody_always_waves_off_moves_to_the_back() {
        let notices = || vec![at(notice("day:rain#1", Weight::Matters), 1), notice("letters:waits#1", Weight::Matters)];
        let known = |waved_off, pressed| Known {
            habits: [("day:rain".into(), Habit { waved_off, pressed })].into(),
            ..Known::default()
        };
        assert_eq!(ids(&arrange(notices(), &known(3, 0), NOW)), ["letters:waits#1", "day:rain#1"]);
        assert_eq!(ids(&arrange(notices(), &known(9, 1), NOW)), ["day:rain#1", "letters:waits#1"]);
        let urgent = vec![notice("day:rain#1", Weight::Urgent), notice("letters:waits#1", Weight::Matters)];
        assert_eq!(ids(&arrange(urgent, &known(9, 0), NOW)), ["day:rain#1", "letters:waits#1"]);
    }

    #[test]
    fn two_parts_that_notice_the_same_are_heard_once() {
        let notices = vec![
            about(notice("assistant:found#1", Weight::Note), "7"),
            about(notice("day:nobody-free#1", Weight::Matters), "7@2027-01-04"),
            about(notice("day:invited#1", Weight::Note), "7@2027-01-04"),
        ];
        assert_eq!(ids(&arrange(notices, &Known::default(), NOW)), ["day:nobody-free#1", "day:invited#1"]);
    }

    #[test]
    fn what_stands_on_a_post_is_there_however_much_else_there_is() {
        let mut all: Vec<_> = (0..20).map(|n| notice(&format!("chores#{n}"), Weight::Urgent)).collect();
        let post = Some(Thing { kind: ThingKind::Post, id: "milk".into() });
        all.push(Notice { about: post, ..notice("assistant#milk", Weight::Note) });
        let arranged = arrange(all, &Known::default(), NOW);
        assert_eq!((arranged.len(), arranged.last().unwrap().id.as_str()), (MOST + 1, "assistant#milk"));
    }
}
