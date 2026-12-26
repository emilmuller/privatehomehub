//! Choosing how something repeats, the same way for an event and for a task.

use hub_dates::{
    common_repeats, describe_task, end_on, move_rule,
    read::read_event,
    rule::{self, Fields, InMonth},
    tidy_rule, without_end,
};
use hub_protocol::calendar::{ReadText, Repeat, Shift, SpecialDay, TaskRepeat, When};
use jiff::{
    ToSpan,
    civil::{Date, Weekday},
    tz::TimeZone,
};

/// So many times are shown in advance.
const AHEAD: usize = 4;

/// How often tasks are due again after they were done, as rules.
const AFTER_DONE: [&str; 5] =
    ["FREQ=WEEKLY", "FREQ=WEEKLY;INTERVAL=2", "FREQ=MONTHLY", "FREQ=MONTHLY;INTERVAL=3", "FREQ=YEARLY"];

/// How something repeats, or that it does not. Whatever changes it says on which day it begins, if that is another one
/// now: it cannot begin on a day that it does not happen on.
#[derive(Debug, Clone)]
pub struct Repeats {
    /// When it is the first time.
    when: When,
    /// Without its last day, which is in `ends`.
    repeat: Option<TaskRepeat>,
    ends: Option<Date>,
    /// What it was when somebody opened it, and on which day. The hub moves it along with an event that is moved.
    kept: Option<(TaskRepeat, Date)>,
    is_task: bool,
    zone: TimeZone,
    preview: Option<Preview>,
}

/// One of the usual repeats.
#[derive(Debug, Clone, PartialEq)]
pub struct Usual {
    pub name: String,
    pub repeat: TaskRepeat,
}

impl Repeats {
    /// For an event.
    pub fn of_event(repeat: Option<Repeat>, when: When, zone: TimeZone) -> Self {
        let repeat = repeat.map(|repeat| TaskRepeat { repeat, after_done: false });
        Self::new(repeat, when, false, zone)
    }

    /// For a task, which can also be due again some time after it was done.
    pub fn of_task(repeat: Option<TaskRepeat>, due: Date, zone: TimeZone) -> Self {
        Self::new(repeat, When::Days { first: due, last: due }, true, zone)
    }

    fn new(repeat: Option<TaskRepeat>, when: When, is_task: bool, zone: TimeZone) -> Self {
        let kept = repeat.clone().map(|repeat| (repeat, when.start().date()));
        let mut this = Self { when, repeat: None, ends: None, kept, is_task, zone, preview: None };
        this.take(repeat);
        this.preview = this.look_ahead();
        this
    }

    pub fn when(&self) -> &When {
        &self.when
    }

    /// The first day.
    pub fn starts(&self) -> Date {
        self.when.start().date()
    }

    /// The last day, if there is one.
    pub fn ends(&self) -> Option<Date> {
        self.ends
    }

    /// The last day, or the one that it gets if nobody says which.
    pub fn usual_end(&self) -> Date {
        self.ends.unwrap_or_else(|| usual_end(self.starts()))
    }

    /// Without its last day.
    pub fn repeat(&self) -> Option<&TaskRepeat> {
        self.repeat.as_ref()
    }

    /// Whether it is due again some time after somebody has done it.
    pub fn is_after_done(&self) -> bool {
        self.repeat.as_ref().is_some_and(|repeat| repeat.after_done)
    }

    /// Whether it is on a special day, which can be shifted.
    pub fn is_special(&self) -> bool {
        matches!(&self.repeat, Some(TaskRepeat { repeat: Repeat::Days { .. }, .. }))
    }

    pub fn preview(&self) -> Option<&Preview> {
        self.preview.as_ref()
    }

    /// What happens when somebody is late.
    pub fn late(&self) -> Option<&'static str> {
        late(self.is_after_done(), self.is_task)
    }

    /// What the hub gets.
    pub fn value(&self) -> Option<TaskRepeat> {
        if let Some((kept, day)) = &self.kept
            && (!self.is_task || *day == self.starts())
        {
            return Some(kept.clone());
        }
        let TaskRepeat { repeat, after_done } = self.repeat.clone()?;
        let repeat = self.ends.map_or_else(|| repeat.clone(), |last| end_on(&self.when, &repeat, last));
        Some(TaskRepeat { repeat, after_done })
    }

    /// Sets it, with its last day in the rule.
    pub fn set(&mut self, repeat: Option<TaskRepeat>) -> Option<Date> {
        self.take(repeat);
        self.changed()
    }

    /// Sets how it repeats from what somebody put together.
    pub fn set_custom(&mut self, custom: &Custom) -> Option<Date> {
        (self.repeat, self.ends) = (Some(custom.repeat()), custom.ends);
        self.changed()
    }

    /// Sets it, and leaves the last day as it is.
    pub fn choose(&mut self, repeat: TaskRepeat) -> Option<Date> {
        self.repeat = Some(repeat);
        self.changed()
    }

    pub fn end(&mut self, last: Option<Date>) -> Option<Date> {
        self.ends = last;
        self.changed()
    }

    /// It begins at another time now, and the repeat goes along: every Tuesday becomes every Wednesday.
    pub fn follow(&mut self, when: When) -> Option<Date> {
        if self.when == when {
            return None;
        }
        let (from, to) = (self.starts(), when.start().date());
        self.when = when;
        if let Some(known) = &mut self.repeat
            // Several days a week are those days, whichever is the first. An event that was there is moved by the hub.
            && (rule::weekdays(&known.repeat) < 2 || self.kept.is_some() && !self.is_task)
        {
            known.repeat = move_rule(&known.repeat, from, to);
        }
        self.look()
    }

    /// The day before or after a special day, or further from it.
    pub fn shift(&mut self, by: i32) -> Option<Date> {
        if let Some(TaskRepeat { repeat: Repeat::Days { days, .. }, .. }) = &mut self.repeat {
            let shift = match days.shifts.last() {
                Some(Shift::Days { days: shift }) => {
                    let shift = *shift;
                    days.shifts.pop();
                    shift
                }
                _ => 0,
            };
            let shift = (shift + by).clamp(-180, 180);
            if shift != 0 {
                days.shifts.push(Shift::Days { days: shift });
            }
        }
        self.changed()
    }

    /// The usual repeats of its day. For a task, those that count from when it was done come last.
    pub fn usual(&self) -> Vec<Usual> {
        let of = |rule: String, after_done| TaskRepeat { repeat: Repeat::Rule { rule }, after_done };
        let common = common_repeats(self.starts());
        let common = common.into_iter().map(|(name, rule)| Usual { name, repeat: of(rule, false) });
        let after = AFTER_DONE.into_iter().filter(|_| self.is_task).map(|rule| {
            let repeat = of(rule.into(), true);
            Usual { name: describe_task(&repeat, self.starts()), repeat }
        });
        common.chain(after).collect()
    }

    /// Which of the usual ones it is.
    pub fn which(&self, usual: &[Usual]) -> Option<usize> {
        let mine = self.repeat.as_ref().filter(|_| self.ends.is_none())?;
        usual.iter().position(|Usual { repeat, .. }| match (&repeat.repeat, &mine.repeat) {
            (Repeat::Rule { rule }, Repeat::Rule { rule: chosen }) => {
                repeat.after_done == mine.after_done && rule::is_same(chosen, rule)
            }
            _ => false,
        })
    }

    fn take(&mut self, repeat: Option<TaskRepeat>) {
        (self.repeat, self.ends) = match repeat {
            None => (None, None),
            Some(TaskRepeat { repeat, after_done }) => {
                let (repeat, ends) = without_end(&repeat);
                (Some(TaskRepeat { repeat, after_done }), ends)
            }
        };
    }

    fn changed(&mut self) -> Option<Date> {
        self.kept = None;
        self.look()
    }

    fn look(&mut self) -> Option<Date> {
        self.preview = self.look_ahead();
        let first = self.preview.as_ref().map(|preview| &preview.first).filter(|first| **first != self.when)?;
        self.when = first.clone();
        Some(self.starts())
    }

    fn look_ahead(&self) -> Option<Preview> {
        Preview::of(self.repeat.as_ref()?, self.ends, &self.when, &self.zone)
    }
}

/// What a repeat does.
#[derive(Debug, Clone, PartialEq)]
pub struct Preview {
    first: When,
    /// Such as `Every full moon`.
    pub words: String,
    /// The first few times.
    pub days: Vec<Date>,
}

impl Preview {
    fn of(repeat: &TaskRepeat, ends: Option<Date>, when: &When, zone: &TimeZone) -> Option<Self> {
        let start = when.start().date();
        let whole = ends.map_or_else(|| repeat.repeat.clone(), |last| end_on(when, &repeat.repeat, last));
        if repeat.after_done {
            let whole = TaskRepeat { repeat: whole, after_done: true };
            return Some(Self { first: when.clone(), words: describe_task(&whole, start), days: vec![] });
        }
        let (first, whole) = tidy_rule(when, &whole, zone).ok()?;
        let next = hub_dates::next(&first, &whole, AHEAD, zone).ok()?;
        Some(Self {
            words: hub_dates::describe(&first, &whole),
            days: next.into_iter().map(|happening| happening.when.start().date()).collect(),
            first,
        })
    }

    /// Such as `Fri 25 Dec   ·   Fri 1 Jan 2027`.
    pub fn next_days(&self, today: Date) -> String {
        let mut words: Vec<String> = Vec::new();
        let mut year = today.year();
        for day in &self.days {
            let with_year = year != day.year();
            words.push(day.strftime(if with_year { "%a %-d %b %Y" } else { "%a %-d %b" }).to_string());
            year = day.year();
        }
        words.join("   ·   ")
    }
}

fn late(after_done: bool, is_task: bool) -> Option<&'static str> {
    match (is_task, after_done) {
        (false, _) => None,
        (true, false) => Some("If a task is missed, the next date replaces it."),
        (true, true) => Some("The next due date is set when the task is completed. Until then, it stays overdue."),
    }
}

/// The last day that something gets if nobody has said which.
fn usual_end(start: Date) -> Date {
    start.saturating_add(3.months())
}

/// A repeat that is not among the usual ones. People put it together from fields or type it.
#[derive(Debug, Clone)]
pub struct Custom {
    when: When,
    zone: TimeZone,
    is_task: bool,
    fields: Fields,
    pub after_done: bool,
    /// What the fields cannot say. It counts until somebody changes one of them.
    typed: Option<Repeat>,
    pub ends: Option<Date>,
}

impl Custom {
    /// Begins with what is chosen now.
    pub fn new(now: &Repeats) -> Self {
        let day = now.starts();
        let read = now.repeat.as_ref().and_then(|repeat| Fields::read(&repeat.repeat, day));
        let typed = now.repeat.as_ref().filter(|_| read.is_none()).map(|repeat| repeat.repeat.clone());
        Self {
            when: now.when.clone(),
            zone: now.zone.clone(),
            is_task: now.is_task,
            fields: read.unwrap_or_else(|| Fields::starting(day)),
            after_done: now.is_after_done(),
            typed,
            ends: now.ends,
        }
    }

    pub fn day(&self) -> Date {
        self.when.start().date()
    }

    pub fn usual_end(&self) -> Date {
        self.ends.unwrap_or_else(|| usual_end(self.day()))
    }

    /// What the fields show. Nothing as long as they cannot say how it repeats.
    pub fn fields(&self) -> Option<&Fields> {
        self.typed.is_none().then_some(&self.fields)
    }

    /// Whether it can count from when somebody has done it. Whatever comes with the moon does not come some time after
    /// anything.
    pub fn can_count_from_done(&self) -> bool {
        self.is_task && !matches!(self.typed, Some(Repeat::Days { .. }))
    }

    /// What happens when somebody is late.
    pub fn late(&self) -> Option<&'static str> {
        late(self.after_done, self.is_task)
    }

    /// Changes the fields, which say how it repeats from then on.
    pub fn by_fields(&mut self, change: impl FnOnce(&mut Fields)) {
        change(&mut self.fields);
        self.typed = None;
    }

    /// Adds a day of the week, or takes it away. It has to be on some day.
    pub fn toggle(&mut self, day: Weekday) {
        self.by_fields(|fields| match fields.weekdays.iter().position(|known| *known == day) {
            Some(at) if fields.weekdays.len() > 1 => _ = fields.weekdays.remove(at),
            Some(_) => {}
            None => fields.weekdays.push(day),
        });
    }

    /// The days of the month to choose from.
    pub fn days_of_month(&self) -> Vec<InMonth> {
        let mut choices = InMonth::choices(self.day());
        if !choices.contains(&self.fields.in_month) {
            choices.push(self.fields.in_month);
        }
        choices
    }

    /// Reads what somebody types, such as `every 3 weeks on Monday until June`. Says whether it makes sense.
    pub fn read(&mut self, text: String, time_zone: String, clock_24: bool) -> bool {
        let typed = ReadText { text, now: self.day().at(0, 0, 0, 0), time_zone, clock_24 };
        let Some(repeat) = read_event(&typed, &[]).ok().and_then(|draft| draft.repeat) else { return false };
        let (repeat, ends) = without_end(&repeat);
        self.ends = ends;
        match Fields::read(&repeat, self.day()) {
            Some(fields) => self.by_fields(|all| *all = fields),
            None => {
                self.after_done &= matches!(repeat, Repeat::Rule { .. });
                self.typed = Some(repeat);
            }
        }
        true
    }

    /// Without its last day, which is in `ends`.
    pub fn repeat(&self) -> TaskRepeat {
        let repeat = match &self.typed {
            Some(typed) => typed.clone(),
            None if self.after_done => self.fields.distance(),
            None => self.fields.repeat(self.day()),
        };
        TaskRepeat { repeat, after_done: self.after_done }
    }

    /// Nothing if it never happens.
    pub fn preview(&self) -> Option<Preview> {
        Preview::of(&self.repeat(), self.ends, &self.when, &self.zone)
    }
}

/// The feasts, moon phases and other days that move around and fit what somebody searches for. Days that are called that
/// come first, and after them the ones that have to do with it.
pub fn special_days<'a>(days: &'a [SpecialDay], search: &str) -> Vec<&'a SpecialDay> {
    let wanted = search.trim().to_lowercase();
    let fits = |day: &&SpecialDay| {
        wanted.is_empty()
            || [&day.name, &day.tradition, &day.about].iter().any(|text| text.to_lowercase().contains(&wanted))
    };
    let mut found: Vec<_> = days.iter().filter(fits).collect();
    found.sort_by_key(|day| !wanted.is_empty() && !day.name.to_lowercase().contains(&wanted));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 22 December 2026 is a Tuesday.
    const TUESDAY: Date = jiff::civil::date(2026, 12, 22);

    fn event(rule: Option<&str>) -> Repeats {
        let repeat = rule.map(|rule| Repeat::Rule { rule: rule.into() });
        Repeats::of_event(repeat, When::Days { first: TUESDAY, last: TUESDAY }, TimeZone::UTC)
    }

    fn rule(repeats: &Repeats) -> String {
        match repeats.value() {
            Some(TaskRepeat { repeat: Repeat::Rule { rule }, .. }) => rule,
            other => format!("{other:?}"),
        }
    }

    #[test]
    fn a_repeat_goes_along_with_its_day() {
        let mut weekly = event(None);
        assert_eq!(weekly.value(), None);
        let usual = weekly.usual();
        let at = usual.iter().position(|usual| usual.name == "Every Tuesday").unwrap();
        assert_eq!(weekly.choose(usual[at].repeat.clone()), None);
        assert_eq!(weekly.which(&usual), Some(at));
        assert_eq!(
            weekly.preview().unwrap().next_days(TUESDAY),
            "Tue 22 Dec   ·   Tue 29 Dec   ·   Tue 5 Jan 2027   ·   Tue 12 Jan"
        );

        let wednesday = TUESDAY.tomorrow().unwrap();
        assert_eq!(weekly.follow(When::Days { first: wednesday, last: wednesday }), None);
        assert!(weekly.preview().unwrap().next_days(TUESDAY).starts_with("Wed 23 Dec"));
    }

    #[test]
    fn it_begins_on_a_day_that_it_happens_on() {
        let mut fridays = event(None);
        let friday = TaskRepeat { repeat: Repeat::Rule { rule: "FREQ=WEEKLY;BYDAY=FR".into() }, after_done: false };
        assert_eq!(fridays.set(Some(friday)), Some(jiff::civil::date(2026, 12, 25)));
        assert_eq!(fridays.starts(), jiff::civil::date(2026, 12, 25));
    }

    #[test]
    fn an_event_that_nobody_changed_keeps_its_rule() {
        let mut kept = event(Some("FREQ=WEEKLY;UNTIL=20270202"));
        assert_eq!(rule(&kept), "FREQ=WEEKLY;UNTIL=20270202");
        assert_eq!(kept.ends(), Some(jiff::civil::date(2027, 2, 2)));
        kept.end(None);
        assert!(!rule(&kept).contains("UNTIL"));
    }

    #[test]
    fn fields_and_words_say_the_same() {
        let mut custom = Custom::new(&event(None));
        assert!(custom.read("every 3 weeks on Monday".into(), "UTC".into(), true));
        assert_eq!(
            custom.fields().map(|fields| (fields.every, fields.weekdays.clone())),
            Some((3, vec![Weekday::Monday]))
        );
        custom.toggle(Weekday::Monday);
        assert_eq!(custom.fields().unwrap().weekdays, [Weekday::Monday], "it has to be on some day");
        custom.toggle(Weekday::Friday);
        assert_eq!(custom.fields().unwrap().weekdays, [Weekday::Monday, Weekday::Friday]);
        assert!(!custom.read("now and then".into(), "UTC".into(), true));
        assert!(custom.preview().is_some());
    }
}
