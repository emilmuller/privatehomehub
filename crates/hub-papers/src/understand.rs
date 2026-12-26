//! Has a model read a letter, and turns what it wrote down into proposals.

use futures::future::BoxFuture;
use hub_ai::{Content, Message, Reply, Stop, ToolDefinition};
use hub_protocol::{
    Audience,
    calendar::{Calendar, CalendarContent, EventDetails, EventStatus, Participant, Repeat, Reply as Answer, When},
    papers::Suggested,
    to_dos::{ListKind, NewTask, TaskList},
};
use jiff::{
    ToSpan,
    civil::{Date, DateTime},
};
use uuid::Uuid;

use crate::{
    form::{Form, INSTRUCTIONS, Kind, TOOL, Thing, tool},
    letter::{Letter, MOST_PAGES},
    pay,
    settle::{self, Settled, settle},
};

/// Asks the model once: instructions, tools and messages.
pub type Ask =
    dyn for<'a> Fn(&'a str, &'a [ToolDefinition], &'a [Message]) -> BoxFuture<'a, anyhow::Result<Reply>> + Send + Sync;

/// What the hub knows already.
pub struct Known {
    pub today: Date,
    pub time_zone: String,
    /// Everybody at home.
    pub people: Vec<(Uuid, String)>,
    /// All calendars that somebody can add to.
    pub calendars: Vec<Calendar>,
    /// All lists that somebody can add to.
    pub lists: Vec<TaskList>,
    /// It came by email, which nobody else at home knows of. Whoever got it can still pick a shared calendar themselves.
    pub is_email: bool,
}

impl Known {
    /// The calendars that a proposal can go into. What is in an email only goes where others see it if its owner says so.
    fn offered(&self) -> impl Iterator<Item = &Calendar> {
        let only_own = self.is_email && !self.is_shared_email();
        self.calendars.iter().filter(move |calendar| !only_own || calendar.audience == Audience::Private)
    }

    fn is_shared_email(&self) -> bool {
        self.is_email && self.calendars.iter().all(|calendar| calendar.audience != Audience::Private)
    }
}

#[derive(Debug)]
pub struct Understood {
    pub title: String,
    pub sender: String,
    pub summary: String,
    pub text: String,
    pub written: Option<Date>,
    pub found: Vec<Found>,
}

#[derive(Debug)]
pub struct Found {
    pub what: Suggested,
    pub quote: String,
    pub doubt: Option<String>,
}

impl Found {
    /// When it takes place or is due. A task may have no day.
    fn starts(&self) -> Option<DateTime> {
        match &self.what {
            Suggested::Event(details) => Some(details.when.start()),
            Suggested::Task(task) => task.due.map(|due| due.at(0, 0, 0, 0)),
        }
    }
}

/// How often a model may try to fill in the form. Small ones sometimes get it wrong the first time.
const TRIES: usize = 3;

const NO_DAY_TO_COUNT_FROM: &str = "\
Something is due a number of days after the letter, but `written` does not say when the letter is from, or it is a day \
that has not come yet. Look for the date of the letter or invoice once more. Then call sort_letter again with all of \
it, and with `written` if there is such a date.";

/// When the letter is from. One from the future has a date that was read wrong.
fn written(form: &Form, known: &Known) -> Option<Date> {
    let day = settle(form.written.as_ref()?, known.today)?.date;
    (day <= known.today.saturating_add(2.days())).then_some(day)
}

/// Whether something is due "within 14 days".
fn counts_from_letter(form: &Form) -> bool {
    form.things.iter().any(|thing| thing.day.as_ref().is_some_and(|day| day.days_after_letter.is_some()))
}

pub async fn understand(ask: &Ask, letter: Letter, known: &Known) -> anyhow::Result<Understood> {
    let (is_text, is_cut, text) = (letter.is_text(), letter.is_cut, letter.text());
    let mut content = vec![Content::Text { text: format!("{}\n\nThe letter:", about_home(known)) }];
    content.extend(letter.content);
    content.push(Content::Text { text: "That was the letter. Call sort_letter now.".into() });
    let mut messages = vec![Message::User { content }];

    let mut form = None;
    let mut last = String::new();
    for _ in 0..TRIES {
        let reply = ask(INSTRUCTIONS, &[tool()], &messages).await?;
        anyhow::ensure!(reply.stop != Stop::Refused, "The AI declined to read this");
        anyhow::ensure!(reply.stop != Stop::Length, "This is too long for the AI");
        let call = reply.calls().find(|call| call.name == TOOL).cloned();
        let wrong = match &call {
            Some(call) => match serde_json::from_value::<Form>(call.input.clone()) {
                Ok(read) => {
                    let has_day_to_count_from = written(&read, known).is_some() || !counts_from_letter(&read);
                    // Whoever is asked for the second time has looked, and there is none.
                    let is_done = has_day_to_count_from || form.is_some();
                    form = Some(read);
                    if is_done {
                        break;
                    }
                    NO_DAY_TO_COUNT_FROM.into()
                }
                Err(error) => format!("The form is not right: {error}. Call sort_letter again with all of it."),
            },
            None => "Nothing was written down. Call sort_letter.".into(),
        };
        last.clone_from(&wrong);
        messages.push(Message::Assistant(reply));
        messages.push(match call {
            Some(call) => Message::Tool {
                call_id: call.id,
                name: call.name,
                output: wrong,
                is_error: true,
                pictures: vec![],
                opens: vec![],
            },
            None => Message::user(wrong),
        });
    }
    let form = form.ok_or_else(|| anyhow::anyhow!(last).context("The AI couldn't process this"))?;

    let written = written(&form, known);
    let mut summary = form.summary.trim().to_owned();
    if is_cut {
        summary += &format!(" (Only the first {MOST_PAGES} pages were read.)");
    }
    let mut found: Vec<_> = form.things.iter().filter_map(|thing| found(thing, written, known)).collect();
    // In the order in which they come up. A letter often says what to pay last, although that is due first.
    found.sort_by_key(|found| (found.starts().is_none(), found.starts()));
    Ok(Understood {
        title: line(&form.title, 120),
        sender: line(&form.sender, 120),
        summary,
        text: if is_text { text } else { [text, form.text].join("\n\n").trim().to_owned() },
        written,
        found,
    })
}

fn about_home(known: &Known) -> String {
    let people: Vec<_> = known.people.iter().map(|(_, name)| name.as_str()).collect();
    let mut text = format!("Today is {}.\nPeople at home: {}.\nCalendars:", known.today, people.join(", "));
    for calendar in known.offered() {
        let who = match calendar.audience {
            Audience::Home => "everyone at home sees it",
            Audience::Private => "only the person who handed in the letter sees it",
            Audience::Circle(_) => "only some of the people at home see it",
        };
        text += &format!("\n- {}: {who}. {}", calendar.details.name, calendar.details.description);
    }
    text += "\nWhat is about someone's health, money or work goes into a calendar that only they see, unless it is about \
        a child or everyone.";
    text
}

fn found(thing: &Thing, written: Option<Date>, known: &Known) -> Option<Found> {
    let anchor = written.unwrap_or(known.today);
    let title = line(&thing.title, 200);
    if title.is_empty() {
        return None;
    }
    let settled = thing.day.as_ref().and_then(|day| settle(day, anchor));
    let mut doubt = settled.as_ref().and_then(|settled| settled.doubt.clone());
    // Counted from today, although it was probably written earlier.
    if written.is_none() && thing.day.as_ref().is_some_and(|day| day.days_after_letter.is_some()) {
        doubt = Some("Check the date. The document doesn't seem to have a date to count from".into());
    }
    let people = people(&thing.people, known);
    let quote = line(&thing.quote, 400);
    let is_over = |last: Date| (last < known.today).then(|| "This date is in the past".to_owned());
    if thing.kind != Kind::Event {
        let (name, notes) = with_amount(thing, title);
        let due = settled.map(|settled| settled.date);
        doubt = doubt.or_else(|| pay::doubt(thing.amount.as_ref()?)).or_else(|| is_over(due?));
        // Whom a bill is about is not who has to pay it.
        let who = people.first().copied().filter(|_| thing.kind == Kind::Chore);
        let task = NewTask { name, due, notes, who, list: list(thing, known), source: None };
        return Some(Found { what: Suggested::Task(task), quote, doubt });
    }

    // What takes place some day is nothing to remember yet.
    let settled = settled?;
    let when = when(thing, &settled, anchor, known);
    let (last, has_times) = match &when {
        When::Days { last, .. } => (*last, false),
        When::Times { end, .. } => (end.date(), true),
    };
    let (title, notes) = with_amount(thing, title);
    let details = EventDetails {
        calendar: calendar(thing, known)?,
        title,
        when,
        repeat: repeat(thing, anchor),
        location: thing.place.trim().into(),
        notes,
        color: None,
        icon: thing.icon.as_deref().and_then(hub_emoji::find).map(|emoji| emoji.as_str().into()),
        busy: true,
        status: EventStatus::Confirmed,
        // An hour before, or at six the evening before.
        reminders: vec![if has_times { 60 } else { 360 }],
        people: people.into_iter().map(|person| Participant { person, reply: Answer::Waiting }).collect(),
        guests: None,
        about: vec![],
        meeting: None,
    };
    doubt = doubt.or_else(|| pay::doubt(thing.amount.as_ref()?));
    if known.is_shared_email() {
        doubt =
            doubt.or_else(|| Some("Everyone at home will see this, because you don't have a private calendar".into()));
    }
    if details.repeat.is_none() {
        doubt = doubt.or_else(|| is_over(last));
    }
    Some(Found { what: Suggested::Event(details), quote, doubt })
}

/// What to call it and what else to know, with what it costs.
fn with_amount(thing: &Thing, title: String) -> (String, String) {
    let mut notes = vec![thing.notes.trim().to_owned()];
    let Some(amount) = &thing.amount else { return (title, notes.concat()) };
    for (name, number) in [("Account", &amount.account), ("Reference", &amount.reference)] {
        if !number.trim().is_empty() {
            notes.push(format!("{name}: {}", number.trim()));
        }
    }
    notes.retain(|line| !line.is_empty());
    (pay::shown(amount).map_or(title.clone(), |shown| format!("{title}, {shown}")), notes.join("\n"))
}

fn when(thing: &Thing, settled: &Settled, anchor: Date, known: &Known) -> When {
    let first = settled.date;
    let last = thing.last_day.as_ref().and_then(|day| settle(day, anchor));
    // "Uke 8 til 10" ends when the last of those weeks does.
    let last = last.map(|last| last.week_until.unwrap_or(last.date)).or(settled.week_until);
    // Months later is a mistake and no journey.
    let last = last.filter(|last| *last >= first && *last <= first.saturating_add(100.days()));
    let starts = thing.starts.as_deref().and_then(settle::time).filter(|_| thing.kind == Kind::Event);
    let Some(starts) = starts else { return When::Days { first, last: last.unwrap_or(first) } };
    let start = first.to_datetime(starts);
    let end = match thing.ends.as_deref().and_then(settle::time) {
        Some(ends) => {
            let end = last.unwrap_or(first).to_datetime(ends);
            // A party can end after midnight.
            if end <= start { end.saturating_add(1.day()) } else { end }
        }
        None => match last {
            Some(last) if last > first => last.to_datetime(starts),
            _ => start.saturating_add(1.hour()),
        },
    };
    When::Times { start, end, time_zone: known.time_zone.clone(), end_time_zone: None }
}

fn repeat(thing: &Thing, anchor: Date) -> Option<Repeat> {
    let weeks = thing.every_weeks.filter(|weeks| (1..=52).contains(weeks))?;
    let mut rule = "FREQ=WEEKLY".to_owned();
    if weeks > 1 {
        rule += &format!(";INTERVAL={weeks}");
    }
    if let Some(until) = thing.until.as_ref().and_then(|day| settle(day, anchor)) {
        let last = until.week_until.unwrap_or(until.date);
        rule += &last.strftime(";UNTIL=%Y%m%dT235959").to_string();
    }
    Some(Repeat::Rule { rule })
}

fn people(names: &[String], known: &Known) -> Vec<Uuid> {
    let mut found = Vec::new();
    for name in names {
        let name = name.trim().to_lowercase();
        let first = |name: &str| name.split_whitespace().next().unwrap_or_default().to_lowercase();
        let exact = known.people.iter().find(|(_, known)| known.to_lowercase() == name);
        // Two people with one first name could both be meant.
        let mut alike = known.people.iter().filter(|(_, known)| first(known) == first(&name));
        let person = exact.or_else(|| alike.next().filter(|_| alike.next().is_none()));
        if let Some((id, _)) = person
            && !found.contains(id)
        {
            found.push(*id);
        }
    }
    found
}

/// The one the model chose.
fn chosen<'a>(thing: &Thing, known: &'a Known) -> Option<&'a Calendar> {
    let name = thing.calendar.as_deref()?.trim();
    known.offered().find(|calendar| calendar.details.name.eq_ignore_ascii_case(name))
}

/// Without a choice, one that nobody else sees.
fn calendar(thing: &Thing, known: &Known) -> Option<Uuid> {
    let private = || known.calendars.iter().find(|calendar| calendar.audience == Audience::Private);
    chosen(thing, known).or_else(private).or(known.calendars.first()).map(|calendar| calendar.id)
}

/// The list for a task. What came by email stays with whoever got it. Otherwise those who may see it in the calendar may
/// see it there too, and what is practical, such as putting names on clothes, is for everyone at home.
fn list(thing: &Thing, known: &Known) -> Option<Uuid> {
    let without = if thing.kind == Kind::Chore { Audience::Home } else { Audience::Private };
    let audience = match known.is_email {
        true => Audience::Private,
        false => chosen(thing, known).map_or(without, |calendar| calendar.audience),
    };
    let of = |audience| {
        known.lists.iter().find(|list| list.kind == ListKind::Tasks && list.seen_by == audience).map(|list| list.id)
    };
    of(audience).or_else(|| of(Audience::Private))
}

/// Whether somebody can add to a calendar.
pub fn takes_events(calendar: &Calendar) -> bool {
    matches!(calendar.details.content, CalendarContent::Events)
}

fn line(text: &str, longest: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    text.chars().take(longest).collect()
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use hub_ai::{Part, ToolCall};
    use hub_protocol::calendar::CalendarDetails;
    use jiff::civil::date;
    use serde_json::json;

    use super::*;

    fn known() -> Known {
        let calendar = |name: &str, audience| Calendar {
            id: Uuid::new_v4(),
            audience,
            version: 1,
            to_add: None,
            details: CalendarDetails {
                name: name.into(),
                description: String::new(),
                color: "#000000".into(),
                icon: None,
                people: vec![],
                content: CalendarContent::Events,
            },
        };
        let list = |name: &str, seen_by| TaskList {
            id: Uuid::new_v4(),
            name: name.into(),
            kind: ListKind::Tasks,
            seen_by,
        };
        Known {
            today: date(2027, 1, 6),
            time_zone: "Europe/Oslo".into(),
            people: vec![(Uuid::from_u128(1), "Emma Berg".into()), (Uuid::from_u128(2), "Leo Berg".into())],
            calendars: vec![calendar("Family", Audience::Home), calendar("Personal", Audience::Private)],
            lists: vec![list("Tasks", Audience::Private), list("Chores", Audience::Home)],
            is_email: false,
        }
    }

    fn found_in(thing: serde_json::Value, known: &Known) -> Option<Found> {
        found(&serde_json::from_value(thing).unwrap(), Some(date(2027, 1, 5)), known)
    }

    #[test]
    fn an_invoice_is_something_to_remember() {
        let known = known();
        let thing = json!({
            "kind": "reminder", "title": "Betale tannlegen", "day": { "day": 20, "month": 1 }, "quote": "Forfall 20.01",
            "amount": { "value": "1250.00", "currency": "NOK", "account": "8601 11 17947", "reference": "2345676" },
        });
        let found = found_in(thing, &known).unwrap();
        let Suggested::Task(task) = found.what else { panic!() };
        assert_eq!(task.name, "Betale tannlegen, 1\u{a0}250\u{a0}kr");
        assert_eq!(task.notes, "Account: 8601 11 17947\nReference: 2345676");
        assert_eq!(task.due, Some(date(2027, 1, 20)));
        assert_eq!(task.list, Some(known.lists[0].id), "money is nobody else's business");
        assert_eq!(found.doubt, None);
    }

    #[test]
    fn an_evening_at_school_has_times_and_people() {
        let known = known();
        let thing = json!({
            "kind": "event", "title": "Foreldremøte", "day": { "day": 14, "month": 1, "weekday": "thursday" },
            "starts": "18:00", "ends": "19.30", "place": "Aulaen", "people": ["emma"], "calendar": "family",
            "quote": "torsdag 14. januar kl. 18.00-19.30",
        });
        let found = found_in(thing, &known).unwrap();
        let Suggested::Event(details) = found.what else { panic!() };
        let day = date(2027, 1, 14);
        let (start, end) = (day.at(18, 0, 0, 0), day.at(19, 30, 0, 0));
        assert_eq!(details.when, When::Times { start, end, time_zone: "Europe/Oslo".into(), end_time_zone: None });
        assert_eq!(details.people[0].person, Uuid::from_u128(1));
        assert_eq!(details.calendar, known.calendars[0].id);
    }

    #[test]
    fn what_came_by_email_stays_with_whoever_got_it() {
        let mut known = Known { is_email: true, ..known() };
        let thing = |kind: &str| {
            json!({
                "kind": kind, "title": "Blood test", "day": { "day": 14, "month": 1 }, "calendar": "Family",
                "quote": "14 January",
            })
        };
        let about = about_home(&known);
        assert!(!about.contains("Family") && about.contains("Personal"), "{about}");
        let Suggested::Event(details) = found_in(thing("event"), &known).unwrap().what else { panic!() };
        assert_eq!(details.calendar, known.calendars[1].id, "whatever the model says");
        for kind in ["chore", "reminder"] {
            let Suggested::Task(task) = found_in(thing(kind), &known).unwrap().what else { panic!() };
            assert_eq!(task.list, Some(known.lists[0].id), "nobody else at home sees it");
        }

        known.calendars.pop();
        let found = found_in(thing("event"), &known).unwrap();
        assert!(found.doubt.unwrap().contains("Everyone at home"));
    }

    #[test]
    fn weeks_repeats_and_what_has_no_day() {
        let known = known();
        let week = json!({ "kind": "event", "title": "Vinterferie", "day": { "week": 8 }, "quote": "uke 8" });
        let Suggested::Event(details) = found_in(week, &known).unwrap().what else { panic!() };
        assert_eq!(details.when, When::Days { first: date(2027, 2, 22), last: date(2027, 2, 26) });

        let swimming = json!({
            "kind": "event", "title": "Svømming", "day": { "day": 12, "month": 1 }, "starts": "17", "every_weeks": 1,
            "until": { "day": 16, "month": 3 }, "quote": "hver tirsdag",
        });
        let Suggested::Event(details) = found_in(swimming, &known).unwrap().what else { panic!() };
        assert_eq!(details.repeat, Some(Repeat::Rule { rule: "FREQ=WEEKLY;UNTIL=20270316T235959".into() }));

        assert!(found_in(json!({ "kind": "event", "title": "Later", "quote": "" }), &known).is_none());
        let answer = found_in(json!({ "kind": "reminder", "title": "Answer", "quote": "" }), &known).unwrap();
        let Suggested::Task(task) = answer.what else { panic!() };
        assert_eq!((task.due, answer.doubt), (None, None));
        let soon = serde_json::from_value(json!({
            "kind": "reminder", "title": "Pay", "day": { "days_after_letter": 14 }, "quote": "within 14 days",
        }));
        let soon = soon.unwrap();
        assert!(found(&soon, Some(date(2027, 1, 5)), &known).unwrap().doubt.is_none());
        assert!(found(&soon, None, &known).unwrap().doubt.is_some());
        let names = json!({ "kind": "chore", "title": "Merke klær", "people": ["Leo"], "quote": "" });
        let Suggested::Task(task) = found_in(names, &known).unwrap().what else { panic!() };
        assert_eq!((task.who, task.due, task.list), (Some(Uuid::from_u128(2)), None, Some(known.lists[1].id)));
    }

    /// Reads an invoice with a model that fills in these forms, one after the other. Also says how often it was asked.
    async fn read(forms: Vec<serde_json::Value>) -> (Understood, usize) {
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        let ask: Box<Ask> = Box::new(move |_, _, _| {
            let input = forms[count.fetch_add(1, Ordering::Relaxed)].clone();
            let call = ToolCall { id: "1".into(), name: TOOL.into(), input };
            let reply =
                Reply { parts: vec![Part::Call(call)], stop: Stop::Calls, usage: Default::default(), original: None };
            Box::pin(async move { Ok(reply) })
        });
        let sheet = crate::letter::Sheet {
            name: "invoice.txt".into(),
            mime: "text/plain".into(),
            bytes: b"Please pay within 14 days".to_vec().into(),
        };
        let understood = understand(&*ask, Letter::open(vec![sheet]).unwrap(), &known()).await.unwrap();
        (understood, asked.load(Ordering::Relaxed))
    }

    #[tokio::test]
    async fn asks_again_for_the_day_that_others_are_counted_from() {
        let form = |written| {
            let pay = json!({ "kind": "reminder", "title": "Pay", "day": { "days_after_letter": 14 }, "quote": "" });
            json!({ "title": "Invoice", "summary": "", "written": written, "things": [pay] })
        };
        let day = json!({ "year": 2027, "month": 1, "day": 2 });

        let (understood, asked) = read(vec![form(json!(null)), form(day.clone())]).await;
        assert_eq!((understood.written, asked), (Some(date(2027, 1, 2)), 2));
        assert!(understood.found[0].doubt.is_none());

        assert_eq!(read(vec![form(day)]).await.1, 1);

        // There is none. Somebody should have a look at it.
        let (understood, asked) = read(vec![form(json!(null)), form(json!(null))]).await;
        assert_eq!(asked, 2);
        assert!(understood.found[0].doubt.is_some());
    }

    #[tokio::test]
    async fn what_comes_first_is_first() {
        let thing = |title: &str, day: serde_json::Value| json!({ "kind": "reminder", "title": title, "day": day, "quote": "" });
        let things = [
            thing("Cup", json!({ "month": 2, "day": 6 })),
            thing("Pay", json!({ "month": 2, "day": 1 })),
            thing("Training", json!({ "month": 1, "day": 12 })),
        ];
        let written = json!({ "year": 2027, "month": 1, "day": 2 });
        let form = json!({ "title": "Football", "summary": "", "written": written, "things": things });
        let (understood, _) = read(vec![form]).await;
        let titles: Vec<_> = understood.found.iter().map(|found| found.what.title()).collect();
        assert_eq!(titles, ["Training", "Pay", "Cup"]);
    }
}
