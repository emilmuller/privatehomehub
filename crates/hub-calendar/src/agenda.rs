//! Puts everything there is to see between two days on one list.

use std::collections::{HashMap, HashSet};

use futures::future::{try_join, try_join_all};
use hub_dates::{
    Happening, catalogue, day_start, expand,
    holidays::{self, Holiday},
    rule_days, time_zone,
};
use hub_protocol::{
    Audience, Reader,
    calendar::{
        Agenda, AgendaRequest, Calendar, CalendarContent, CalendarProblem, EventStatus, Look, Occurrence, Participant,
        Reply, When,
    },
};
use jiff::{
    Timestamp, ToSpan,
    civil::{Date, DateTime},
    tz::TimeZone,
};
use uuid::Uuid;

use crate::{
    CalendarError, Result, Stores, Viewer, invalid,
    provide::{Asked, Provided},
    store::{LiveDay, Row, Store},
};

/// Two years and a bit, enough for every view an app has.
const MOST_DAYS: i32 = 800;
const MOST_OCCURRENCES: usize = 20_000;

/// The time somebody looks at.
struct Window {
    from: Date,
    to: Date,
    zone: TimeZone,
}

impl Window {
    fn start(&self) -> Timestamp {
        day_start(self.from, &self.zone)
    }

    fn end(&self) -> Timestamp {
        day_start(self.to, &self.zone)
    }

    /// Something that lasts whole days, as long as it touches the window.
    fn whole_days(&self, calendar: Uuid, title: String, first: Date, days: u8) -> Option<Occurrence> {
        let after = first.checked_add(i32::from(days).days()).ok()?;
        (first < self.to && after > self.from).then(|| Occurrence {
            calendar,
            event: None,
            audience: None,
            original: None,
            title,
            when: When::Days { first, last: after.saturating_sub(1.day()) },
            starts_at: day_start(first, &self.zone),
            ends_at: day_start(after, &self.zone),
            moment: None,
            location: String::new(),
            notes: String::new(),
            sky: None,
            color: None,
            icon: None,
            look: Look::Event,
            check: None,
            to_move: None,
            busy: false,
            status: EventStatus::Confirmed,
            people: vec![],
            guests: vec![],
            reminders: vec![],
            meeting: None,
        })
    }
}

/// `reader` is how whoever looks writes times and amounts.
pub(crate) async fn agenda(
    stores: &Stores,
    viewer: Option<Viewer>,
    request: &AgendaRequest,
    reader: &Reader,
) -> Result<Agenda> {
    let window = Window { from: request.from, to: request.to, zone: time_zone(&request.time_zone)? };
    let days = (request.to - request.from).get_days();
    if !(1..=MOST_DAYS).contains(&days) {
        return invalid("Select a range of one day to two years");
    }
    let all: HashMap<Uuid, Calendar> = stores.calendars().await?.into_iter().map(|c| (c.id, c)).collect();
    let wanted = if request.calendars.is_empty() { all.keys().copied().collect() } else { request.calendars.clone() };

    let home = stores.family.country().await?;
    let asker = Asker { viewer, reader, home: home.as_deref() };
    let calendars = real_calendars(&all, wanted);
    let mut events: HashMap<Audience, Vec<Uuid>> = HashMap::new();
    for calendar in calendars.iter().filter(|calendar| has_events(calendar)) {
        events.entry(calendar.audience).or_default().push(calendar.id);
    }
    // They don't depend on each other, so nobody has to wait for one after another.
    let stored = events.into_iter().map(|(audience, calendars)| stored(stores, audience, calendars, &window));
    let others = calendars.iter().filter(|calendar| !has_events(calendar));
    let others = others.map(|calendar| not_stored(stores, calendar, &all, &asker, &window));
    let (stored, others) = try_join(try_join_all(stored), try_join_all(others)).await?;
    let mut agenda = Agenda::default();
    for part in stored.into_iter().chain(others) {
        agenda.occurrences.extend(part.occurrences);
        agenda.problems.extend(part.problems);
    }
    let ids: HashSet<Uuid> = agenda.occurrences.iter().filter_map(|occurrence| occurrence.event).collect();
    let guests = stores.guests(&ids.into_iter().collect::<Vec<_>>()).await?;
    for occurrence in &mut agenda.occurrences {
        occurrence.guests = occurrence.event.and_then(|event| guests.get(&event).cloned()).unwrap_or_default();
    }
    // Marks stay in the order their calendar gave them, so that they stand in the same place on every day.
    let name = |of: &Occurrence| {
        (of.look == Look::Mark, (of.look != Look::Mark).then(|| of.title.clone()), of.calendar, of.event)
    };
    agenda.occurrences.sort_by(|a, b| {
        a.starts_at.cmp(&b.starts_at).then(b.ends_at.cmp(&a.ends_at)).then_with(|| name(a).cmp(&name(b)))
    });
    Ok(agenda)
}

/// Who asks for an agenda, how they write times and amounts, and the country they are at home in.
struct Asker<'a> {
    viewer: Option<Viewer>,
    reader: &'a Reader,
    home: Option<&'a str>,
}

/// Whether the hub keeps every event of a calendar. The others are worked out when somebody looks.
fn has_events(calendar: &Calendar) -> bool {
    use CalendarContent::*;
    matches!(calendar.details.content, Events | Followed { .. } | Connected { .. } | Shared { .. })
}

/// The events in those calendars, which all belong to the same people.
async fn stored(stores: &Stores, audience: Audience, calendars: Vec<Uuid>, window: &Window) -> Result<Agenda> {
    let (store, mut agenda) = (stores.of(audience)?, Agenda::default());
    stored_events(store, &calendars, window, &mut agenda).await?;
    agenda.problems.extend(store.out_of_date(&calendars).await?);
    Ok(agenda)
}

/// What there is in a calendar that is worked out when somebody looks.
async fn not_stored(
    stores: &Stores,
    calendar: &Calendar,
    all: &HashMap<Uuid, Calendar>,
    asker: &Asker<'_>,
    window: &Window,
) -> Result<Agenda> {
    let (id, mut agenda) = (calendar.id, Agenda::default());
    match &calendar.details.content {
        CalendarContent::SpecialDays { days } => agenda.occurrences.extend(special_days(id, days, window)),
        CalendarContent::Holidays { country, region, kind } => {
            let Some(country) = country.as_deref().or(asker.home) else { return Ok(agenda) };
            let is_home = asker.home.is_none_or(|home| home == country);
            let found = holidays::between(country, region.as_deref(), kind.as_deref(), window.from, window.to);
            let is_mark = kind.as_deref() == Some("flag-days");
            let shown = found.into_iter().filter_map(|found| holiday(id, found, is_home, is_mark, window));
            agenda.occurrences.extend(shown);
        }
        CalendarContent::Provided { by, options } => {
            let asked = Asked {
                viewer: asker.viewer,
                by: by.clone(),
                options: options.as_object().cloned().unwrap_or_default(),
                from: window.from,
                to: window.to,
                zone: window.zone.clone(),
                region: asker.reader.region(asker.home),
            };
            match stores.providers.days(&asked).await {
                Ok(found) => {
                    agenda.occurrences.extend(found.into_iter().filter_map(|found| provided(id, found, window)));
                }
                Err(reason) => agenda.problems.push(CalendarProblem { calendar: id, reason }),
            }
        }
        CalendarContent::Live { view } => {
            // Everybody knows those who live here, so the same view finds their birthdays for each of them.
            let mut known = HashSet::new();
            for store in stores.behind(calendar, view, all, asker.viewer).await? {
                let audience = Some(store.audience).filter(|audience| *audience != calendar.audience);
                match store.live_days(view).await {
                    Ok(mut days) => {
                        days.retain(|day| !known.contains(&(day.id, day.day, day.title.clone())));
                        known.extend(days.iter().map(|day| (day.id, day.day, day.title.clone())));
                        let shown = days.iter().flat_map(|day| live_day(id, day, window));
                        agenda.occurrences.extend(shown.map(|shown| Occurrence { audience, ..shown }));
                    }
                    // Somebody reshaped what is behind it. The rest of the calendar still works.
                    Err(error) => {
                        tracing::warn!("The live calendar {view} cannot be read: {error}");
                        agenda.problems.push(CalendarProblem { calendar: id, reason: in_words(&error) });
                    }
                }
            }
        }
        _ => {}
    }
    Ok(agenda)
}

fn in_words(error: &CalendarError) -> String {
    match error {
        CalendarError::Database(_) => "The source of this calendar no longer exists".into(),
        other => other.to_string(),
    }
}

/// Looks through combined calendars at the ones behind them. Each comes only once, however often it is included.
pub(crate) fn real_calendars(all: &HashMap<Uuid, Calendar>, wanted: Vec<Uuid>) -> Vec<&Calendar> {
    let (mut seen, mut queue, mut found) = (HashSet::new(), wanted, vec![]);
    while let Some(id) = queue.pop() {
        // One that was deleted, or that belongs to somebody else, is simply not there.
        let Some(calendar) = all.get(&id).filter(|_| seen.insert(id)) else { continue };
        match &calendar.details.content {
            CalendarContent::Combined { calendars } => queue.extend(calendars),
            _ => found.push(calendar),
        }
    }
    found
}

async fn stored_events(store: &Store, calendars: &[Uuid], window: &Window, agenda: &mut Agenda) -> Result<()> {
    // Time zones move an event by up to a day.
    let (from, to) = (window.from.saturating_sub(1.day()), window.to.saturating_add(1.day()));
    let rows = store.events_between(calendars, from, to).await?;
    let replaced: HashSet<(Uuid, DateTime)> = store.replaced(calendars).await?.into_iter().collect();
    put_on(rows, &replaced, window, agenda)
}

/// What happens in the time an agenda is for, of events that are not stored anywhere.
pub(crate) fn of_rows(rows: Vec<Row>, request: &AgendaRequest) -> Result<Vec<Occurrence>> {
    let window = Window { from: request.from, to: request.to, zone: time_zone(&request.time_zone)? };
    let replaced = rows.iter().filter_map(|row| row.series_id.zip(row.original)).collect();
    let mut agenda = Agenda::default();
    put_on(rows, &replaced, &window, &mut agenda)?;
    agenda.occurrences.sort_by_key(|occurrence| occurrence.starts_at);
    Ok(agenda.occurrences)
}

fn put_on(rows: Vec<Row>, replaced: &HashSet<(Uuid, DateTime)>, window: &Window, agenda: &mut Agenda) -> Result<()> {
    for row in rows {
        match expand(&row.when(), row.repeat.as_ref(), window.start(), window.end(), &window.zone) {
            Ok(found) => {
                let found = found.into_iter().filter(|happening| {
                    let start = happening.original;
                    row.repeat.is_none() || !(row.skipped.contains(&start) || replaced.contains(&(row.id, start)))
                });
                agenda.occurrences.extend(found.map(|happening| occurrence(&row, happening)));
            }
            Err(error) => agenda.problems.push(CalendarProblem {
                calendar: row.calendar_id,
                reason: format!("\"{}\" can't be shown: {error}", row.title),
            }),
        }
        if agenda.occurrences.len() > MOST_OCCURRENCES {
            return invalid("There are too many events to show at once. Select fewer days");
        }
    }
    Ok(())
}

fn occurrence(row: &Row, happening: Happening) -> Occurrence {
    Occurrence {
        calendar: row.calendar_id,
        event: Some(row.id),
        audience: None,
        original: row.original.or(row.repeat.as_ref().map(|_| happening.original)),
        title: row.title.clone(),
        when: happening.when,
        starts_at: happening.starts_at,
        ends_at: happening.ends_at,
        moment: happening.moment,
        location: row.location.clone(),
        notes: String::new(),
        sky: None,
        color: row.color.clone(),
        icon: row.icon.clone(),
        look: Look::Event,
        check: None,
        to_move: None,
        busy: row.busy,
        status: row.status,
        people: row.people.clone(),
        guests: vec![],
        reminders: row.reminders.clone(),
        meeting: row.meeting,
    }
}

/// People know the holidays where they live by the names there. Those of another country may be in a language that they
/// cannot read, so there the name in English comes first.
fn holiday(calendar: Uuid, found: Holiday, is_home: bool, is_mark: bool, window: &Window) -> Option<Occurrence> {
    let today = Timestamp::now().to_zoned_datetime(window.zone.clone()).date();
    let open = found.depends_on_moon() && found.day > today;
    let day = found.day;
    let (title, other) = if is_home || found.local_name == found.english_name {
        (found.local_name, None)
    } else {
        (found.english_name, Some(found.local_name))
    };
    let open = open.then(|| "May be a day off, depending on when the new moon is seen".to_owned());
    let more: Vec<String> = other.into_iter().chain(found.note).chain(open).collect();
    let shown = window.whole_days(calendar, title, day, 1)?;
    Some(Occurrence { location: more.join(" · "), look: if is_mark { Look::Mark } else { Look::Event }, ..shown })
}

fn provided(calendar: Uuid, found: Provided, window: &Window) -> Option<Occurrence> {
    let happening = expand(&found.when, None, window.start(), window.end(), &window.zone).ok()?.into_iter().next()?;
    Some(Occurrence {
        calendar,
        event: found.opens,
        audience: None,
        original: None,
        title: found.title,
        when: happening.when,
        starts_at: happening.starts_at,
        ends_at: happening.ends_at,
        moment: found.moment,
        location: found.location,
        notes: found.notes,
        sky: found.sky,
        color: None,
        icon: found.icon,
        look: found.look,
        check: found.check,
        to_move: found.to_move,
        busy: false,
        status: EventStatus::Confirmed,
        people: found.people.into_iter().map(|person| Participant { person, reply: Reply::Yes }).collect(),
        guests: vec![],
        reminders: found.reminders,
        meeting: None,
    })
}

fn special_days(calendar: Uuid, ids: &[String], window: &Window) -> Vec<Occurrence> {
    let days = ids.iter().filter_map(|id| catalogue::get(id));
    let found = days.flat_map(|special| {
        // Ramadan can have begun before the window.
        let from = window.from.saturating_sub(i32::from(special.days).days());
        rule_days(&special.rule, from, window.to, &window.zone).into_iter().filter_map(|found| {
            let shown = window.whole_days(calendar, special.name().into(), found.day, special.days)?;
            Some(Occurrence { moment: found.moment, icon: special.icon().map(Into::into), ..shown })
        })
    });
    found.collect()
}

fn live_day(calendar: Uuid, live: &LiveDay, window: &Window) -> Vec<Occurrence> {
    let show = |day: Date, title: String| {
        let shown = window.whole_days(calendar, title, day, 1)?;
        Some(Occurrence { event: live.id, icon: live.icon.clone(), ..shown })
    };
    if !live.yearly {
        return show(live.day, live.title.clone()).into_iter().collect();
    }
    let years = window.from.year().max(live.day.year())..=window.to.year();
    let found = years.filter_map(|year| {
        // Someone born on the 29th of February celebrates on the 28th in other years.
        let day = live.day.with().year(year).build();
        let day = day.or_else(|_| Date::new(year, live.day.month(), live.day.day() - 1)).ok()?;
        show(day, live.title.replace("{years}", &(year - live.day.year()).to_string()))
    });
    found.collect()
}
