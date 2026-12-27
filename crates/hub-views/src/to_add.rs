//! What somebody typed in the field for everything, read as something to do: on which list it goes, who does it and when.

use hub_dates::{
    task::{self, ListWords, ReadTask, like_a_sentence, name_of_task},
    who::Doer,
};
use hub_protocol::{
    Audience, Person,
    calendar::{Calendar, CalendarContent, ReadText, When},
    screens::{Turns, fills},
    to_dos::{ListKind, NewTask, TaskList},
};
use hub_words::{Region, listed};
use jiff::{ZonedDateTime, civil::Date};
use uuid::Uuid;

use crate::{
    calendar::{self, guests::in_short, repeats::Repeats},
    search::is_question,
};

/// A sentence, as something for a list.
#[derive(Debug, Clone, PartialEq)]
pub struct ToDo {
    /// With everyone at home whom it names.
    whole: ReadTask,
    /// Without anybody else. Their names stay in what it is called.
    own: ReadTask,
    /// The list it belongs on.
    list: Option<Uuid>,
}

/// Something about it that is worth a glance before it is saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fact {
    When(String),
    Reminder(String),
    Repeats(String),
    Who(String),
    /// It, or some of it, is on the list and not done yet.
    IsThere(String),
}

impl Fact {
    pub fn words(&self) -> &str {
        match self {
            Self::When(words)
            | Self::Reminder(words)
            | Self::Repeats(words)
            | Self::Who(words)
            | Self::IsThere(words) => words,
        }
    }
}

impl ToDo {
    /// `me` is whoever types it.
    pub fn read(typed: &ReadText, people: &[Person], me: Uuid, lists: &[TaskList]) -> Self {
        let doers: Vec<Doer> =
            people.iter().map(|person| Doer { name: &person.name, is_me: person.id == me }).collect();
        // What to buy is for everyone, unless there is only a list of their own for it.
        let mut order: Vec<&TaskList> = lists.iter().collect();
        order.sort_by_key(|list| match (list.kind, list.audience) {
            (ListKind::Shopping, Audience::Home) => 0,
            (ListKind::Tasks, _) => 1,
            (ListKind::Shopping, _) => 2,
        });
        let words: Vec<_> = order.iter().map(|list| words_of(list)).collect();
        let whole = task::read(typed, &doers, &words);
        let is_for_others = whole.is_for_all || whole.who.iter().any(|at| !doers[*at].is_me);
        let own = if is_for_others { task::read(typed, &[], &words) } else { whole.clone() };
        let wanted = if is_for_others { Audience::Home } else { Audience::Private };
        let tasks = || lists.iter().filter(|list| list.kind == ListKind::Tasks);
        // Nobody else sees it before somebody wants that.
        let usual = || tasks().find(|list| list.audience == wanted).or_else(|| tasks().next());
        let list = whole.list.map(|at| order[at]).or_else(usual).map(|list| list.id);
        Self { whole, own, list }
    }

    /// Whether it is something to do, and not something that happens and belongs in a calendar.
    pub fn is_to_do(&self) -> bool {
        self.whole.is_to_do
    }

    /// Whether they more likely want to add this than to find it, which they do if it is there and they say nothing new.
    pub fn is_likely(&self, words: &str, lists: &[TaskList]) -> bool {
        let is_there = || {
            let list = lists.iter().find(|list| Some(list.id) == self.list);
            let says_more = self.whole.day.is_some() || !self.whole.who.is_empty();
            !says_more && list.is_some_and(|list| self.things(list).iter().all(|name| is_open(name, list)))
        };
        self.whole.is_clear && !is_question(words) && !is_there()
    }

    pub fn day(&self) -> Option<Date> {
        self.whole.day
    }

    /// Whether it says what to do, and not only when or who.
    pub fn has_title(&self) -> bool {
        !self.whole.title.is_empty() && !self.own.title.is_empty()
    }

    /// The one it belongs on, because of what it is and who does it.
    pub fn list(&self) -> Option<Uuid> {
        self.list
    }

    /// What it is on this list. Only what everyone at home sees can be for somebody else.
    fn on(&self, list: &TaskList) -> &ReadTask {
        if list.audience == Audience::Home { &self.whole } else { &self.own }
    }

    /// What it is called there.
    pub fn title(&self, list: &TaskList) -> String {
        match list.kind {
            ListKind::Tasks => self.on(list).title.clone(),
            ListKind::Shopping => like_a_sentence(&listed(self.things(list))),
        }
    }

    /// Several things to buy are several lines on the list.
    fn things(&self, list: &TaskList) -> Vec<String> {
        let title = &self.on(list).title;
        match list.kind {
            ListKind::Tasks => vec![title.clone()],
            ListKind::Shopping => task::things(title, &list.words),
        }
    }

    /// What it is called in a calendar, if the words said more than that, such as `remind me to`.
    pub fn title_of_event(&self) -> Option<&str> {
        let is_said = self.whole.is_to_do && self.whole.who.is_empty() && self.whole.list.is_none();
        is_said.then_some(&*self.whole.title)
    }

    /// The names are those of `people` it was read with.
    pub fn facts(
        &self,
        list: &TaskList,
        people: &[Person],
        me: Uuid,
        now: &ZonedDateTime,
        region: &Region,
    ) -> Vec<Fact> {
        let task = self.on(list);
        let when = task.day.map(|day| {
            let day = calendar::when(&When::Days { first: day, last: day }, now, region);
            Fact::When(task.time.map_or(day.clone(), |time| format!("{day} at {}", region.time(time))))
        });
        let reminder = task.time.map(|time| Fact::Reminder(format!("Reminder at {}", region.time(time))));
        let repeats = task.repeat.clone().and_then(|repeat| {
            let repeats = Repeats::of_task(Some(repeat), task.day, now.time_zone().clone());
            repeats.preview().map(|preview| Fact::Repeats(preview.words.clone()))
        });
        let doers = task.who.iter().filter_map(|at| people.get(*at));
        let names: Vec<&str> = doers.map(|one| if one.id == me { "You" } else { first(&one.name) }).collect();
        let who = (!names.is_empty()).then(|| {
            let together = match task.turns {
                _ if names.len() < 2 || task.repeat.is_none() => "",
                Some(Turns::Together) => " together",
                _ => " take turns",
            };
            Fact::Who(format!("{}{together}", in_short(names.iter().copied())))
        });
        [when, reminder, repeats, who, self.is_there(list)].into_iter().flatten().collect()
    }

    /// What nobody has to add again.
    fn is_there(&self, list: &TaskList) -> Option<Fact> {
        let things = self.things(list);
        let there: Vec<&String> = things.iter().filter(|name| is_open(name, list)).collect();
        let is = if there.len() == 1 { "is" } else { "are" };
        Some(Fact::IsThere(match there.len() {
            0 => return None,
            all if all == things.len() => "Already on the list".to_owned(),
            _ => format!("{} {is} already on the list", like_a_sentence(&listed(there))),
        }))
    }

    /// What to send to the hub.
    pub fn tasks(&self, list: &TaskList, people: &[Person]) -> Vec<NewTask> {
        let task = self.on(list);
        let doers: Vec<Uuid> = task.who.iter().filter_map(|at| Some(people.get(*at)?.id)).collect();
        let (who, people) = match doers.as_slice() {
            [one] => (Some(*one), vec![]),
            _ => (None, doers),
        };
        let new = |name| NewTask {
            name,
            due: task.day,
            time: task.time,
            repeat: task.repeat.clone(),
            who,
            people: people.clone(),
            turns: task.turns,
            list: Some(list.id),
            ..NewTask::default()
        };
        let names = self.things(list).into_iter();
        names.map(|name| new(if list.kind == ListKind::Shopping { like_a_sentence(&name) } else { name })).collect()
    }
}

fn words_of(list: &TaskList) -> ListWords<'_> {
    let TaskList { name, words, tasks, audience, .. } = list;
    ListWords { name, words, tasks, is_private: *audience == Audience::Private }
}

/// Whether something by this name is on the list and not done yet.
fn is_open(name: &str, list: &TaskList) -> bool {
    let name = name_of_task(name);
    list.open.iter().any(|open| name_of_task(open) == name)
}

fn first(name: &str) -> &str {
    name.split_whitespace().next().unwrap_or(name)
}

/// Whether this calendar only shows what is on one of the lists, so that both are the same place.
pub fn is_of_a_list(calendar: &Calendar, lists: &[TaskList]) -> bool {
    let CalendarContent::Provided { by, .. } = &calendar.details.content else { return false };
    lists.iter().filter_map(|list| list.page).any(|page| *by == fills(page))
}

#[cfg(test)]
mod tests {
    use hub_dates::task::words_to_buy;
    use jiff::civil::date;

    use super::*;

    const ME: Uuid = Uuid::from_u128(1);
    const EMMA: Uuid = Uuid::from_u128(2);

    fn family() -> Vec<Person> {
        let person = |id, name: &str| Person { id, name: name.into() };
        vec![person(ME, "Bob Berg"), person(EMMA, "Emma Berg")]
    }

    fn lists() -> Vec<TaskList> {
        let list = |name: &str, kind, audience| TaskList {
            id: Uuid::from_u128(
                format!("{name} {audience:?}")
                    .bytes()
                    .fold(0, |all: u128, byte| all.wrapping_mul(257) + u128::from(byte)),
            ),
            name: name.into(),
            kind,
            audience,
            page: None,
            words: if kind == ListKind::Shopping { words_to_buy() } else { vec![] },
            tasks: if name == "Chores" { words(&["water the plants", "wash the car"]) } else { vec![] },
            open: words(match name {
                "Chores" => &["water the plants"],
                "Shopping" => &["coffee", "saffron"],
                _ => &[],
            }),
            is_for_packing: false,
        };
        vec![
            list("Tasks", ListKind::Tasks, Audience::Private),
            list("Presents", ListKind::Shopping, Audience::Private),
            list("Chores", ListKind::Tasks, Audience::Home),
            list("Shopping", ListKind::Shopping, Audience::Home),
        ]
    }

    fn sunday() -> ZonedDateTime {
        date(2026, 12, 27).at(10, 0, 0, 0).in_tz("Europe/Oslo").unwrap()
    }

    fn read(text: &str) -> ToDo {
        let now = sunday().datetime();
        let typed = ReadText { text: text.into(), now, time_zone: "Europe/Oslo".into(), clock_24: true };
        ToDo::read(&typed, &family(), ME, &lists())
    }

    /// Which list it goes on, what is on it then, and what is worth knowing about it.
    fn added(text: &str, on: Option<&str>) -> (String, Vec<String>, Vec<String>) {
        let (people, lists, to_do) = (family(), lists(), read(text));
        let is_it = |list: &&TaskList| on.map_or(Some(list.id) == to_do.list(), |name| list.name == name);
        let list = lists.iter().find(is_it).unwrap();
        let region = Region::from_locale("nb-NO");
        let facts = to_do.facts(list, &people, ME, &sunday(), &region);
        let names = to_do.tasks(list, &people).into_iter().map(|task| task.name).collect();
        (list.name.clone(), names, facts.iter().map(|fact| fact.words().to_owned()).collect())
    }

    #[test]
    fn what_to_do_goes_where_those_who_do_it_see_it() {
        for (text, list, names, facts) in [
            ("buy milk", "Shopping", &["Milk"][..], &[][..]),
            ("milk, eggs and bread", "Shopping", &["Milk", "Eggs", "Bread"], &[]),
            ("emma empties the dishwasher today", "Chores", &["Empty the dishwasher"], &["Today", "Emma"]),
            (
                "remind me tomorrow at 9 to call the dentist",
                "Tasks",
                &["Call the dentist"],
                &["Tomorrow at 09:00", "Reminder at 09:00"],
            ),
            (
                "me and Emma clean the bathroom every Sunday",
                "Chores",
                &["Clean the bathroom"],
                &["Today", "Every Sunday", "You and Emma together"],
            ),
            ("we have to clean the garage", "Chores", &["Clean the garage"], &[]),
            ("photos from Spain", "Tasks", &["photos from Spain"], &[]),
        ] {
            let (is_list, are_names, are_facts) = added(text, None);
            assert_eq!((&*is_list, are_names, are_facts), (list, words(names), words(facts)), "{text}");
        }
    }

    /// The same task goes where it was before, and nobody has to add it again while it is there.
    #[test]
    fn a_task_goes_where_it_was_before() {
        for (text, list, facts) in [
            (
                "water the plants every Saturday",
                "Chores",
                &["Saturday 2 January", "Every Saturday", "Already on the list"][..],
            ),
            ("wash the car tomorrow", "Chores", &["Tomorrow"]),
            ("buy coffee", "Shopping", &["Already on the list"]),
            ("buy coffee, saffron and bread", "Shopping", &["Coffee and saffron are already on the list"]),
            ("buy coffee and bread", "Shopping", &["Coffee is already on the list"]),
        ] {
            let (is_list, _, are_facts) = added(text, None);
            assert_eq!((&*is_list, are_facts), (list, words(facts)), "{text}");
        }
        for (text, is_likely) in [
            ("water the plants", false),
            ("Water the plants every Saturday", true),
            ("Emma waters the plants", true),
            ("wash the car", true),
            ("buy coffee", false),
            ("buy coffee and bread", true),
        ] {
            assert_eq!(read(text).is_likely(text, &lists()), is_likely, "{text}");
        }
    }

    /// Nobody else sees a list of one's own, so nothing on it can be for them.
    #[test]
    fn on_a_list_of_ones_own_the_others_are_only_words() {
        let (_, names, facts) = added("emma empties the dishwasher tomorrow", Some("Tasks"));
        assert_eq!((names, facts), (words(&["Emma empties the dishwasher"]), words(&["Tomorrow"])));
        let (_, names, facts) = added("I'll clean the bathroom tomorrow", Some("Tasks"));
        assert_eq!((names, facts), (words(&["Clean the bathroom"]), words(&["Tomorrow", "You"])));
    }

    fn words(all: &[&str]) -> Vec<String> {
        all.iter().map(|word| (*word).to_owned()).collect()
    }
}
