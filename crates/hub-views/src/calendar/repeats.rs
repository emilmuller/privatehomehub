//! Choosing how something repeats, the same way for an event and for a task.

use hub_dates::{
    begin_rule, describe_task, end_on, move_rule,
    read::read_task,
    rule::{self, Fields, InMonth, LAST, Unit},
    without_end,
};
use hub_protocol::calendar::{ReadText, Repeat, Shift, SpecialDay, TaskRepeat, When};
use jiff::{
    ToSpan, ZonedDateTime,
    civil::{Date, Weekday},
    tz::TimeZone,
};

/// So many times are shown in advance.
const AHEAD: usize = 3;

/// Some time after completion, for things that need it again when they needed it a while ago.
pub const AFTER_DONE: [(u32, Unit); 6] =
    [(1, Unit::Week), (2, Unit::Week), (1, Unit::Month), (3, Unit::Month), (6, Unit::Month), (1, Unit::Year)];

const MOST: u32 = 1000;

/// How something repeats, or that it does not.
///
/// People think of the days, and the date follows from them: whoever presses Monday means the first Monday from the day that
/// they asked for, or from today. So the first day is worked out anew from there each time, and is back where it was when
/// they change their mind.
#[derive(Debug, Clone)]
pub struct Repeats {
    /// When somebody wanted it to be. Nothing if they have not said a day yet.
    asked: Option<When>,
    /// When it is the first time.
    when: When,
    /// Without its last day, which is in `ends`.
    repeat: Option<TaskRepeat>,
    /// The same as it stands in the fields, if they can say it.
    fields: Option<Fields>,
    ends: Option<Date>,
    /// What it was when somebody opened it, and on which day. The hub moves it along with an event that is moved.
    kept: Option<(TaskRepeat, Date)>,
    /// What nobody has chosen. It follows from the date, and the first thing that somebody chooses there replaces it.
    open: Vec<Part>,
    is_task: bool,
    zone: TimeZone,
    preview: Option<Preview>,
}

/// What there is to choose in a repeat.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Part {
    Weekdays,
    InMonth,
    Months,
}

impl Part {
    const ALL: [Self; 3] = [Self::Weekdays, Self::InMonth, Self::Months];
}

/// The kinds of repeats that people know.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Way {
    Daily,
    Weekly,
    Monthly,
    Yearly,
    /// Some time after somebody has done it. Only for a task.
    AfterDone,
}

impl Way {
    const ALL: [Self; 5] = [Self::Daily, Self::Weekly, Self::Monthly, Self::Yearly, Self::AfterDone];

    pub fn name(self) -> &'static str {
        match self {
            Self::Daily => "Daily",
            Self::Weekly => "Weekly",
            Self::Monthly => "Monthly",
            Self::Yearly => "Yearly",
            Self::AfterDone => "After completion",
        }
    }
}

impl Repeats {
    /// For an event.
    pub fn of_event(repeat: Option<Repeat>, when: When, zone: TimeZone) -> Self {
        let repeat = repeat.map(|repeat| TaskRepeat { repeat, after_done: false });
        Self::new(repeat, Some(when), false, zone)
    }

    /// For a task, which can also be due again some time after it was done, and may have no day yet.
    pub fn of_task(repeat: Option<TaskRepeat>, due: Option<Date>, zone: TimeZone) -> Self {
        Self::new(repeat, due.map(whole_day), true, zone)
    }

    fn new(repeat: Option<TaskRepeat>, asked: Option<When>, is_task: bool, zone: TimeZone) -> Self {
        let when = asked.clone().unwrap_or_else(|| today(&zone));
        let kept = repeat.clone().map(|repeat| (repeat, when.start().date()));
        let mut this = Self {
            asked,
            when,
            repeat: None,
            fields: None,
            ends: None,
            kept,
            open: vec![],
            is_task,
            zone,
            preview: None,
        };
        this.take(repeat);
        this.preview = this.look_ahead();
        this
    }

    /// The day that stands in the field for the date. Nothing if nobody has said one and it does not repeat.
    pub fn day(&self) -> Option<Date> {
        match (&self.repeat, &self.asked) {
            (Some(_), _) => Some(self.starts()),
            (None, asked) => asked.as_ref().map(|asked| asked.start().date()),
        }
    }

    /// The first day.
    pub fn starts(&self) -> Date {
        self.when.start().date()
    }

    /// The day that somebody asked for, if it begins on another one because it cannot be on that one.
    pub fn moved_from(&self) -> Option<Date> {
        self.repeat.as_ref()?;
        let asked = self.asked.as_ref()?.start().date();
        (asked != self.starts()).then_some(asked)
    }

    /// The last day, if there is one.
    pub fn ends(&self) -> Option<Date> {
        self.ends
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
        match (self.is_task, self.repeat.as_ref()?.after_done) {
            (false, _) => None,
            (true, false) => Some("If a task is missed, the next date replaces it."),
            (true, true) => Some("The next due date is set when the task is completed. Until then, it stays overdue."),
        }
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

    /// Sets it from outside, such as from a sentence, with its last day in the rule. Says whether it begins on another day
    /// now, as everything below that changes it.
    pub fn set(&mut self, repeat: Option<TaskRepeat>) -> bool {
        self.change(|this| {
            this.take(repeat);
            this.open.clear();
        })
    }

    /// The same with the day that the sentence says, or none.
    pub fn say(&mut self, repeat: Option<TaskRepeat>, day: Option<Date>) -> bool {
        let shown = self.day();
        self.asked = None;
        self.set(repeat);
        // A day that follows from the repeat is not one that somebody asked for.
        if day != self.day() {
            self.asked = day.map(whole_day);
            self.look();
        }
        self.day() != shown
    }

    /// Sets how it repeats, and leaves the last day as it is.
    pub fn choose(&mut self, repeat: TaskRepeat) -> bool {
        self.change(|this| {
            this.put(Some(repeat));
            this.open.clear();
        })
    }

    pub fn end(&mut self, last: Option<Date>) -> bool {
        self.change(|this| this.ends = last)
    }

    /// What there is to choose from.
    pub fn ways(&self) -> &'static [Way] {
        if self.is_task { &Way::ALL } else { &Way::ALL[..4] }
    }

    /// Nothing if it does not repeat, or in a way that only words can say.
    pub fn way(&self) -> Option<Way> {
        if self.is_after_done() {
            return Some(Way::AfterDone);
        }
        Some(match self.fields.as_ref()?.unit {
            Unit::Day => Way::Daily,
            Unit::Week => Way::Weekly,
            Unit::Month => Way::Monthly,
            Unit::Year => Way::Yearly,
        })
    }

    /// What stands in the fields.
    pub fn fields(&self) -> Option<&Fields> {
        self.fields.as_ref()
    }

    /// Goes to another kind. The days in it follow from the date until somebody chooses some.
    pub fn go(&mut self, way: Way) -> bool {
        if self.way() == Some(way) {
            return false;
        }
        let day = self.asked.as_ref().map_or_else(|| today(&self.zone).start().date(), |asked| asked.start().date());
        let unit = match way {
            Way::Daily => Unit::Day,
            Way::Weekly => Unit::Week,
            Way::Monthly => Unit::Month,
            Way::Yearly => Unit::Year,
            Way::AfterDone => return self.after(1, Unit::Month),
        };
        self.change(|this| {
            this.put_fields(Fields { unit, ..Fields::starting(day) }, false);
            this.open = Part::ALL.to_vec();
        })
    }

    /// Some time after somebody has done it.
    pub fn after(&mut self, every: u32, unit: Unit) -> bool {
        let day = self.starts();
        self.change(|this| {
            this.put_fields(Fields { every, unit, ..Fields::starting(day) }, true);
            this.open.clear();
        })
    }

    /// Every week becomes every two weeks, and so on.
    pub fn step(&mut self, by: i32) -> bool {
        if self.fields.is_none() {
            self.go(Way::Weekly);
        }
        let Some(mut fields) = self.fields.clone() else { return false };
        fields.every = fields.every.saturating_add_signed(by).clamp(1, MOST);
        let after_done = self.is_after_done();
        self.change(|this| this.put_fields(fields, after_done))
    }

    /// Adds a day of the week, or takes it away. Without any day it does not repeat.
    pub fn toggle_weekday(&mut self, day: Weekday) -> bool {
        self.pick(Unit::Week, Part::Weekdays, |fields, is_new| toggle(&mut fields.weekdays, day, is_new))
    }

    /// From Monday to Friday, or not any more.
    pub fn toggle_workdays(&mut self) -> bool {
        let workdays: Vec<_> = (0..5).filter_map(|day| Weekday::from_monday_zero_offset(day).ok()).collect();
        self.pick(Unit::Week, Part::Weekdays, |fields, _| {
            fields.weekdays = if is_workdays(&fields.weekdays) { vec![] } else { workdays };
        })
    }

    /// Adds a day of the month by its number, or takes it away.
    pub fn toggle_day(&mut self, day: i8) -> bool {
        self.pick_in_month(|fields, is_new| match &mut fields.in_month {
            InMonth::Days(days) => toggle(days, day, is_new),
            nth => *nth = InMonth::Days(vec![day]),
        })
    }

    /// The same for its place, such as the first or the last Monday.
    pub fn toggle_nth(&mut self, nth: i8) -> bool {
        let weekday = self.starts().weekday();
        self.pick_in_month(|fields, is_new| match &mut fields.in_month {
            InMonth::Nth(all, _) => toggle(all, nth, is_new),
            days => *days = InMonth::Nth(vec![nth], weekday),
        })
    }

    /// Which day of the week it is, for the first or the last one of the month.
    pub fn set_nth_weekday(&mut self, weekday: Weekday) -> bool {
        self.pick_in_month(|fields, _| match &mut fields.in_month {
            InMonth::Nth(_, day) => *day = weekday,
            days => *days = InMonth::Nth(vec![1], weekday),
        })
    }

    /// Whether a day of the month is one by its number or by its place.
    pub fn count_by_place(&mut self, by_place: bool) -> bool {
        let Some(mut fields) = self.fields.clone() else { return false };
        if matches!(fields.in_month, InMonth::Nth(..)) == by_place {
            return false;
        }
        let day = self.starts();
        fields.in_month = if by_place { InMonth::nth(day) } else { InMonth::Days(vec![day.day()]) };
        self.change(|this| {
            this.put_fields(fields, false);
            this.open.push(Part::InMonth);
        })
    }

    /// Adds a month of the year, or takes it away.
    pub fn toggle_month(&mut self, month: i8) -> bool {
        self.pick(Unit::Year, Part::Months, |fields, is_new| toggle(&mut fields.months, month, is_new))
    }

    fn pick_in_month(&mut self, change: impl FnOnce(&mut Fields, bool)) -> bool {
        let unit = if self.way() == Some(Way::Yearly) { Unit::Year } else { Unit::Month };
        self.pick(unit, Part::InMonth, change)
    }

    /// Somebody chooses a day. `change` also hears whether what stands there only follows from the date.
    fn pick(&mut self, unit: Unit, part: Part, change: impl FnOnce(&mut Fields, bool)) -> bool {
        let known = self.fields.clone().filter(|fields| fields.unit == unit && !self.is_after_done());
        if known.is_none() {
            self.open = Part::ALL.to_vec();
        }
        let mut fields = known.unwrap_or_else(|| {
            let day = self.starts();
            Fields { unit, weekdays: vec![], ..Fields::starting(day) }
        });
        change(&mut fields, self.open.contains(&part));
        self.change(|this| {
            this.open.retain(|open| *open != part);
            match fields.is_empty() {
                true => this.take(None),
                false => this.put_fields(fields, false),
            }
        })
    }

    /// Somebody chose another time, or none. Days that they chose stay, and it begins on the first of them. Otherwise the
    /// repeat goes along: every Tuesday becomes every Wednesday.
    pub fn follow(&mut self, asked: Option<When>) -> bool {
        let day = asked.as_ref().map(|asked| asked.start().date());
        if day == self.day() {
            // Only its time is another one, or its length.
            if let Some(asked) = asked.filter(|asked| *asked != self.when) {
                let before = self.asked.as_ref().map(|before| before.start().date());
                self.asked = Some(before.map_or_else(|| asked.clone(), |before| on_day(&asked, before)));
                self.when = asked;
                self.preview = self.look_ahead();
            }
            return false;
        }
        let from = self.starts();
        self.asked = asked;
        let to = self.asked.clone().unwrap_or_else(|| today(&self.zone)).start().date();
        if let Some(known) = &mut self.repeat
            && (self.open.len() == Part::ALL.len() || self.kept.is_some())
            // Several days a week are those days, whichever is the first. An event that was there is moved by the hub.
            && (rule::weekdays(&known.repeat) < 2 || self.kept.is_some() && !self.is_task)
        {
            known.repeat = move_rule(&known.repeat, from, to);
            self.fields = Fields::read(&known.repeat, to);
        }
        self.look();
        self.day() != day
    }

    /// How many days before or after a special day it is.
    pub fn shifted(&self) -> Option<i32> {
        let Some(TaskRepeat { repeat: Repeat::Days { days, .. }, .. }) = &self.repeat else { return None };
        Some(match days.shifts.last() {
            Some(Shift::Days { days }) => *days,
            _ => 0,
        })
    }

    /// The day before or after a special day, or further from it.
    pub fn shift(&mut self, by: i32) -> bool {
        self.change(|this| {
            let Some(TaskRepeat { repeat: Repeat::Days { days, .. }, .. }) = &mut this.repeat else { return };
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
        })
    }

    /// Reads what somebody types, such as `every 3 weeks on Monday until June` or `3 months after completion`. Nothing if
    /// that is no repeat, and otherwise whether it begins on another day.
    pub fn read(&mut self, text: String, time_zone: String, clock_24: bool) -> Option<bool> {
        let day = self.asked.as_ref().map_or_else(|| today(&self.zone).start().date(), |asked| asked.start().date());
        let typed = ReadText { text, now: day.at(0, 0, 0, 0), time_zone, clock_24 };
        let (_, repeat) = read_task(&typed, &[]).ok()?;
        let repeat = repeat.filter(|repeat| self.is_task || !repeat.after_done)?;
        Some(self.set(Some(repeat)))
    }

    /// The last day that something gets if nobody has said which.
    pub fn usual_end(&self) -> Date {
        self.ends.unwrap_or_else(|| self.starts().saturating_add(3.months()))
    }

    fn take(&mut self, repeat: Option<TaskRepeat>) {
        let (repeat, ends) = match repeat {
            None => (None, None),
            Some(TaskRepeat { repeat, after_done }) => {
                let (repeat, ends) = without_end(&repeat);
                (Some(TaskRepeat { repeat, after_done }), ends)
            }
        };
        self.put(repeat);
        self.ends = ends;
    }

    fn put(&mut self, repeat: Option<TaskRepeat>) {
        let day = self.starts();
        self.fields = repeat.as_ref().and_then(|repeat| Fields::read(&repeat.repeat, day));
        self.repeat = repeat;
    }

    fn put_fields(&mut self, fields: Fields, after_done: bool) {
        let repeat = if after_done { fields.distance() } else { fields.repeat() };
        self.repeat = Some(TaskRepeat { repeat, after_done });
        self.fields = Some(fields);
    }

    fn change(&mut self, change: impl FnOnce(&mut Self)) -> bool {
        let shown = self.day();
        change(self);
        self.kept = None;
        self.look();
        self.day() != shown
    }

    /// Works out the first day anew, from the one that somebody asked for.
    fn look(&mut self) {
        self.when = self.asked.clone().unwrap_or_else(|| today(&self.zone));
        self.preview = self.look_ahead();
        if let Some(preview) = &self.preview {
            self.when = preview.first.clone();
        }
    }

    fn look_ahead(&self) -> Option<Preview> {
        Preview::of(self.repeat.as_ref()?, self.ends, &self.when, &self.zone)
    }
}

/// Whether these are the days from Monday to Friday, and no other.
pub fn is_workdays(days: &[Weekday]) -> bool {
    days.len() == 5 && !days.contains(&Weekday::Saturday) && !days.contains(&Weekday::Sunday)
}

/// The numbers for the days of a month, with [`LAST`] for its last one.
pub fn days_of_month() -> impl Iterator<Item = i8> {
    (1..=31).chain([LAST])
}

/// What only follows from the date is replaced by the first thing that somebody chooses.
fn toggle<T: PartialEq>(all: &mut Vec<T>, one: T, is_guess: bool) {
    match all.iter().position(|known| *known == one) {
        Some(at) => _ = all.remove(at),
        None if is_guess => *all = vec![one],
        None => all.push(one),
    }
}

fn whole_day(day: Date) -> When {
    When::Days { first: day, last: day }
}

fn today(zone: &TimeZone) -> When {
    whole_day(ZonedDateTime::now().with_time_zone(zone.clone()).date())
}

/// The same on another day.
fn on_day(when: &When, day: Date) -> When {
    let mut when = when.clone();
    match &mut when {
        When::Days { first, last } => (*first, *last) = (day, day.saturating_add(*last - *first)),
        When::Times { start, end, .. } => {
            let moved = day.to_datetime(start.time());
            (*start, *end) = (moved, moved.saturating_add(*end - *start));
        }
    }
    when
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
        let (first, whole) = begin_rule(when, &whole, zone).ok()?;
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
    use jiff::civil::date;

    use super::*;

    /// 22 December 2026 is a Tuesday.
    const TUESDAY: Date = date(2026, 12, 22);

    fn event(rule: Option<&str>) -> Repeats {
        let repeat = rule.map(|rule| Repeat::Rule { rule: rule.into() });
        Repeats::of_event(repeat, whole_day(TUESDAY), TimeZone::UTC)
    }

    fn task(rule: Option<&str>, due: Option<Date>) -> Repeats {
        let repeat = |rule: &str| TaskRepeat { repeat: Repeat::Rule { rule: rule.into() }, after_done: false };
        Repeats::of_task(rule.map(repeat), due, TimeZone::UTC)
    }

    fn words(repeats: &Repeats) -> &str {
        repeats.preview().map_or("", |preview| &preview.words)
    }

    fn rule(repeats: &Repeats) -> String {
        match repeats.value() {
            Some(TaskRepeat { repeat: Repeat::Rule { rule }, .. }) => rule,
            other => format!("{other:?}"),
        }
    }

    #[test]
    fn the_date_follows_the_days_that_somebody_chooses() {
        let mut chore = task(None, Some(TUESDAY));
        assert!(chore.toggle_weekday(Weekday::Monday));
        assert_eq!((words(&chore), chore.day()), ("Every Monday", Some(date(2026, 12, 28))));
        assert_eq!(chore.moved_from(), Some(TUESDAY));
        assert_eq!(chore.preview().unwrap().next_days(TUESDAY), "Mon 28 Dec   ·   Mon 4 Jan 2027   ·   Mon 11 Jan");
        // Tuesdays and Thursdays: the day that they asked for is one of them after all.
        chore.toggle_weekday(Weekday::Thursday);
        assert_eq!(chore.day(), Some(date(2026, 12, 24)));
        assert!(chore.toggle_weekday(Weekday::Tuesday));
        chore.toggle_weekday(Weekday::Monday);
        assert_eq!((words(&chore), chore.day()), ("Every Tuesday and Thursday", Some(TUESDAY)));
        assert_eq!(chore.moved_from(), None);
        // Every other Friday.
        chore.set(None);
        chore.toggle_weekday(Weekday::Friday);
        chore.step(1);
        assert_eq!((words(&chore), chore.day()), ("Every 2 weeks on Friday", Some(date(2026, 12, 25))));
        // The Friday of this week is over, and it is not two weeks until the next one.
        let mut saturday = task(None, Some(date(2026, 12, 26)));
        saturday.toggle_weekday(Weekday::Friday);
        saturday.step(1);
        assert_eq!((words(&saturday), saturday.day()), ("Every 2 weeks on Friday", Some(date(2027, 1, 1))));
        // Without any day it does not repeat, and is back on the day that they asked for.
        assert!(chore.toggle_weekday(Weekday::Friday));
        assert_eq!((chore.value(), chore.day()), (None, Some(TUESDAY)));
    }

    #[test]
    fn without_a_date_it_begins_on_the_next_day_that_fits() {
        let mut chore = task(None, None);
        assert_eq!(chore.day(), None);
        assert!(chore.toggle_weekday(Weekday::Monday));
        let day = chore.day().unwrap();
        assert_eq!((day.weekday(), chore.moved_from()), (Weekday::Monday, None));
        assert!(chore.set(None));
        assert_eq!(chore.day(), None, "nobody asked for a day");
    }

    #[test]
    fn what_follows_from_the_date_makes_room_for_what_somebody_chooses() {
        let mut chore = task(None, Some(TUESDAY));
        chore.go(Way::Monthly);
        assert_eq!(words(&chore), "Every month on the 22nd");
        chore.toggle_day(1);
        assert_eq!((words(&chore), chore.day()), ("Every month on the 1st", Some(date(2027, 1, 1))));
        chore.toggle_day(15);
        assert_eq!(words(&chore), "Every month on the 1st and 15th");
        chore.count_by_place(true);
        chore.toggle_nth(LAST);
        chore.set_nth_weekday(Weekday::Sunday);
        assert_eq!((words(&chore), chore.day()), ("Every month on the last Sunday", Some(date(2026, 12, 27))));

        let mut service = task(None, Some(TUESDAY));
        service.go(Way::Yearly);
        assert_eq!(words(&service), "Every year on 22 December");
        for month in [3, 9] {
            service.toggle_month(month);
        }
        service.toggle_day(1);
        assert_eq!(rule(&service), "FREQ=YEARLY;BYMONTH=3,9;BYMONTHDAY=1");
        assert_eq!(service.day(), Some(date(2027, 3, 1)));
    }

    #[test]
    fn it_can_count_from_when_it_was_done() {
        let mut filter = task(None, Some(TUESDAY));
        filter.go(Way::AfterDone);
        filter.after(3, Unit::Month);
        assert_eq!((words(&filter), filter.day()), ("3 months after completion", Some(TUESDAY)));
        assert_eq!(filter.way(), Some(Way::AfterDone));
        filter.step(-1);
        assert_eq!(words(&filter), "2 months after completion");
        filter.toggle_weekday(Weekday::Monday);
        assert_eq!(words(&filter), "Every Monday");
        assert_eq!(event(None).ways().len(), 4, "nobody completes an event");
    }

    #[test]
    fn a_repeat_goes_along_with_its_day_unless_somebody_chose_the_days() {
        let mut weekly = event(None);
        weekly.go(Way::Weekly);
        let wednesday = TUESDAY.tomorrow().unwrap();
        assert!(!weekly.follow(Some(whole_day(wednesday))));
        assert_eq!((words(&weekly), weekly.day()), ("Every Wednesday", Some(wednesday)));

        weekly.set(None);
        weekly.toggle_weekday(Weekday::Monday);
        assert!(weekly.follow(Some(whole_day(date(2027, 1, 1)))), "Mondays stay Mondays");
        assert_eq!((words(&weekly), weekly.day()), ("Every Monday", Some(date(2027, 1, 4))));
    }

    #[test]
    fn a_new_time_does_not_forget_the_day() {
        let at = |day: Date, hour| When::Times {
            start: day.at(hour, 0, 0, 0),
            end: day.at(hour + 1, 0, 0, 0),
            time_zone: "UTC".into(),
            end_time_zone: None,
        };
        let mut swim = Repeats::of_event(None, at(TUESDAY, 9), TimeZone::UTC);
        assert!(swim.toggle_weekday(Weekday::Friday));
        let friday = date(2026, 12, 25);
        assert!(!swim.follow(Some(at(friday, 17))));
        assert_eq!((swim.when.clone(), swim.moved_from()), (at(friday, 17), Some(TUESDAY)));
        swim.set(None);
        assert_eq!(swim.day(), Some(TUESDAY));
    }

    #[test]
    fn what_nobody_changed_keeps_its_rule() {
        let mut kept = event(Some("FREQ=WEEKLY;UNTIL=20270202"));
        assert_eq!(rule(&kept), "FREQ=WEEKLY;UNTIL=20270202");
        assert_eq!(kept.ends(), Some(date(2027, 2, 2)));
        kept.end(None);
        assert!(!rule(&kept).contains("UNTIL"));
        // A task that somebody moved this time only is still on its own days.
        let moved = task(Some("FREQ=WEEKLY;BYDAY=MO"), Some(TUESDAY));
        assert_eq!((moved.day(), words(&moved)), (Some(TUESDAY), "Every Monday"));
    }

    #[test]
    fn what_somebody_types_stands_in_the_fields() {
        let mut chore = task(None, Some(TUESDAY));
        let mut read = |text: &str| {
            let is_read = chore.read(text.into(), "UTC".into(), true).is_some();
            (is_read, words(&chore).to_owned())
        };
        assert_eq!(read("every 3 weeks on Monday"), (true, "Every 3 weeks on Monday".into()));
        assert_eq!(read("now and then"), (false, "Every 3 weeks on Monday".into()));
        assert_eq!(read("3 months after completion"), (true, "3 months after completion".into()));
        assert_eq!(read("every full moon"), (true, "Every full moon".into()));
        assert_eq!((chore.way(), chore.is_special(), chore.shifted()), (None, true, Some(0)));
        assert!(event(None).read("3 months after completion".into(), "UTC".into(), true).is_none());
    }

    #[test]
    fn a_sentence_says_the_day_or_leaves_it_to_the_repeat() {
        let mondays = TaskRepeat { repeat: Repeat::Rule { rule: "FREQ=WEEKLY;BYDAY=MO".into() }, after_done: false };
        let mut chore = task(None, None);
        chore.toggle_weekday(Weekday::Monday);
        let next = chore.day();
        assert!(!chore.say(Some(mondays.clone()), next));
        chore.say(Some(mondays), Some(date(2030, 1, 7)));
        assert_eq!(chore.day(), Some(date(2030, 1, 7)));
        assert!(chore.say(None, None));
        assert_eq!((chore.day(), chore.value()), (None, None));
    }
}
