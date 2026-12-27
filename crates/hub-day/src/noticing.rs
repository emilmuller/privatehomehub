//! What does not fit together in the days ahead, and what somebody may want to know of early enough.
//!
//! Each rule here is a function of what is [`Known`], so it can be tried out without a hub. A rule had better say too
//! little than too much: whoever is told of something that is no problem stops reading.

use std::collections::HashSet;

use hub_protocol::{
    calendar::{EventStatus, Reply, When},
    notices::{Does, Notice, Press, Thing, ThingKind, Weight},
    weather::{Sky, Strength, WeatherHour},
};
use jiff::{
    SignedDuration, Timestamp,
    civil::{Date, DateTime},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    absences,
    known::{Known, Plan, Somebody, Span},
};

/// So far ahead there is something to notice, in days.
pub const AHEAD: i32 = 8;
/// Whoever is in something longer than this can slip out of it, such as for lunch on a working day.
const LONG: i64 = 4 * 60;
/// Shorter than this, things that overlap only touch.
const TOUCHING: i64 = 5;

/// What the buttons do. It comes back from an app, so it only has what a person could do in the calendar as well.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Deed {
    /// Whoever pressed comes along.
    Join { event: Uuid, original: Option<DateTime>, when: When },
    /// They answer an invitation.
    Answer { event: Uuid, original: Option<DateTime>, when: When, reply: Reply },
    /// These are the ones who go.
    Going { event: Uuid, people: Vec<Uuid> },
}

/// Everything there is to notice.
pub fn all(known: &Known) -> Vec<Notice> {
    let mut found = Vec::new();
    who_takes_the_child(known, &mut found);
    two_at_once(known, &mut found);
    nobody_home(known, &mut found);
    who_is_away(known, &mut found);
    bad_weather_for_plans(known, &mut found);
    invitations(known, &mut found);
    birthdays(known, &mut found);
    weather_to_mind(known, &mut found);
    clocks_change(known, &mut found);
    found
}

/// A notice with nothing but words.
fn notice(kind: &str, about: impl std::fmt::Display, icon: &str, title: String, text: String) -> Notice {
    Notice {
        id: format!("{kind}:{about}"),
        kind: kind.into(),
        icon: icon.into(),
        title,
        text,
        weight: Weight::Note,
        at: None,
        people: vec![],
        private: false,
        about: None,
        opens: None,
        presses: vec![],
    }
}

/// What has to be settled matters, and soon it is urgent.
fn weight(known: &Known, at: Timestamp) -> Weight {
    if at <= known.asked.hours_ahead(24) { Weight::Urgent } else { Weight::Matters }
}

/// The rest of the plans, without those that have begun.
fn ahead(known: &Known) -> impl Iterator<Item = &Plan> {
    known.plans.iter().filter(|plan| plan.it.starts_at > known.asked.now && plan.it.status != EventStatus::Cancelled)
}

/// A child has to be somewhere, and everybody who could take it there is somewhere else. Or nobody has said that they
/// will.
fn who_takes_the_child(known: &Known, found: &mut Vec<Notice>) {
    for child in known.my_little_ones() {
        let takers = known.takers(child);
        for plan in ahead(known) {
            let is_taken = plan.who.iter().filter_map(|id| known.person(*id)).any(|person| known.is_grown_up(person));
            if !plan.who.contains(&child.id)
                || !plan.is_timed()
                || !plan.takes_time()
                || plan.nature.no_ride
                || is_taken
            {
                continue;
            }
            let (there, back) = trips(plan);
            let are_busy = |then: Span| takers.iter().all(|taker| known.keeps(*taker, then, plan).is_some());
            let join = Press {
                label: "I'll go".into(),
                does: touch(&Deed::Join {
                    event: plan.it.event.unwrap_or_default(),
                    original: plan.it.original,
                    when: plan.it.when.clone(),
                }),
            };
            let what = without_name(&plan.it.title, child.first_name());
            let icon = plan.it.icon.as_deref().unwrap_or("🧒");
            let when = known.asked.on(plan.day());
            let made = if are_busy(there) || are_busy(back) {
                let (way, moment) =
                    if are_busy(there) { ("take", plan.span().start) } else { ("pick up", plan.span().end) };
                let then = if way == "take" { there } else { back };
                let to = if way == "take" { "to" } else { "from" };
                let title = format!("Nobody can {way} {} {to} {}", child.first_name(), as_a_goal(&what));
                let because = reasons(known, &takers, |who| known.keeps(who, then, plan));
                let text = format!("{}. {because}.", known.asked.at(moment));
                let mut made = notice("nobody-free", plan.name(), icon, title, text);
                made.weight = weight(known, plan.it.starts_at);
                made.presses = helpers(known, child, &takers, plan, &what);
                made.presses.push(join);
                made
            } else if !plan.repeats() && plan.it.starts_at < known.asked.hours_ahead(48) {
                // What is on every week has found its way, so only something new needs somebody to say it.
                let title = format!("Who takes {}?", child.first_name());
                let mut text = format!("{what} {when} at {}.", known.asked.clock(plan.it.starts_at));
                let because = reasons(known, &takers, |who| keeps_from_a_trip(known, who, plan));
                if !because.is_empty() {
                    text += &format!(" {because}.");
                }
                let mut made = notice("who-goes", plan.name(), icon, title, text);
                let can = |who: Uuid| keeps_from_a_trip(known, who, plan).is_none();
                let other = takers.iter().find(|taker| can(**taker)).and_then(|taker| known.person(*taker));
                made.presses = match other.filter(|other| known.is_grown_up(other)) {
                    // Whoever cannot go asks the one who can. Until then nobody else knows.
                    Some(other) if !can(known.me()) => {
                        made.weight = Weight::Matters;
                        vec![ask(known, other, child, plan, &what, "I can't then."), join]
                    }
                    _ => vec![Press { label: "I will".into(), ..join }],
                };
                made
            } else {
                continue;
            };
            found.push(Notice {
                at: Some(plan.it.starts_at),
                people: vec![child.id],
                private: plan.is_private(),
                about: plan.thing(),
                ..made
            });
        }
    }
}

/// When somebody is on the way with a child: there, and back again.
fn trips(plan: &Plan) -> (Span, Span) {
    (Span::around(plan.span().start, 20, 10), Span::around(plan.span().end, 10, 20))
}

/// What keeps somebody from one of the trips or both.
fn keeps_from_a_trip<'a>(known: &'a Known, who: Uuid, plan: &Plan) -> Option<&'a Plan> {
    let (there, back) = trips(plan);
    known.keeps(who, there, plan).or_else(|| known.keeps(who, back, plan))
}

/// Who else could take a child, with a message to them that is nearly written.
fn helpers(known: &Known, child: &Somebody, takers: &[Uuid], plan: &Plan, what: &str) -> Vec<Press> {
    let others = known.people.iter().filter(|person| known.is_grown_up(person) && !takers.contains(&person.id));
    let is_free = |person: &&Somebody| keeps_from_a_trip(known, person.id, plan).is_none();
    // Somebody nearby is enough. A row of names would be a chore of its own.
    let ask = |person| ask(known, person, child, plan, what, "None of us is free then.");
    others.filter(is_free).take(1).map(ask).collect()
}

/// Asks somebody to take a child where it has to go.
fn ask(known: &Known, person: &Somebody, child: &Somebody, plan: &Plan, what: &str, because: &str) -> Press {
    let text = format!(
        "Could you take {} to {} {}, from {} to {}? {because}",
        child.first_name(),
        as_a_goal(what),
        known.asked.on(plan.day()),
        known.asked.clock(plan.span().start),
        known.asked.clock(plan.span().end),
    );
    Press { label: format!("Ask {}", person.first_name()), does: Does::Write { to: person.id, text } }
}

/// Such as `You have Football, and Alice has Quarterly review`. The notice is about something that everybody at home knows
/// of, so it is also there where others can read along, and does not say what a private one is.
fn reasons<'a>(known: &Known, takers: &[Uuid], keeps: impl Fn(Uuid) -> Option<&'a Plan>) -> String {
    let me = known.me();
    let mut takers = takers.to_vec();
    takers.sort_by_key(|taker| *taker != me);
    let reason = |taker: &Uuid| {
        let plan = keeps(*taker)?;
        let who = if *taker == me { "You have".into() } else { format!("{} has", known.first_name(*taker)) };
        Some(format!("{who} {}", if plan.is_private() { "a private event" } else { &plan.it.title }))
    };
    and(takers.iter().filter_map(reason).collect())
}

/// Somebody is in two places at once.
fn two_at_once(known: &Known, found: &mut Vec<Notice>) {
    let mut said = HashSet::new();
    let me = known.me();
    let whose = std::iter::once(me).chain(known.my_little_ones().map(|child| child.id));
    for person in whose {
        let plans: Vec<&Plan> =
            ahead(known).filter(|plan| plan.is_timed() && plan.takes_time() && plan.who.contains(&person)).collect();
        for (index, first) in plans.iter().enumerate() {
            for second in &plans[index + 1..] {
                let (one, other) = (first.span(), second.span());
                let is_within =
                    (one.contains(other) && one.minutes() >= LONG) || (other.contains(one) && other.minutes() >= LONG);
                let is_twice = first.it.title.to_lowercase() == second.it.title.to_lowercase();
                if one.shares(other) < TOUCHING || is_within || is_twice {
                    continue;
                }
                let pair = format!("{}:{}", first.name(), second.name());
                // A parent who goes along has the same two things at once. That is one problem.
                if !said.insert(pair.clone()) {
                    continue;
                }
                let day = known.asked.on(second.day());
                let (title, own) = if person == me {
                    (format!("You have a schedule conflict {day}"), "I")
                } else {
                    (format!("{} has a schedule conflict {day}", known.first_name(person)), known.first_name(person))
                };
                let text = if one.start == other.start {
                    format!(
                        "{} and {} both start at {}.",
                        first.it.title,
                        second.it.title,
                        known.asked.clock(one.start)
                    )
                } else {
                    format!(
                        "{} ends at {}, and {} starts at {}.",
                        first.it.title,
                        known.asked.clock(one.end),
                        second.it.title,
                        known.asked.clock(other.start)
                    )
                };
                let mut made = notice("two-at-once", pair, "⏰", title, text);
                let is_soon = other.start < known.asked.hours_ahead(72);
                made.weight = if is_soon { weight(known, other.start) } else { Weight::Matters };
                made.at = Some(other.start);
                made.people = vec![person];
                made.private = first.is_private() || second.is_private();
                made.about = second.thing();
                if known.has_ai {
                    let have = if person == me { "have" } else { "has" };
                    let ask = format!(
                        "{own} {have} two things at once {day}: “{}” and “{}”. Find another time for one of them and \
                         suggest it to me before you change anything.",
                        first.it.title, second.it.title
                    );
                    made.presses.push(Press { label: "Find another time".into(), does: Does::Ask(ask) });
                }
                found.push(made);
            }
        }
    }
}

/// Somebody comes to the house, and nobody is there to open.
fn nobody_home(known: &Known, found: &mut Vec<Notice>) {
    let here = known.at_home();
    if !here.contains(&known.me()) {
        return;
    }
    for plan in ahead(known).filter(|plan| plan.nature.visit && plan.is_timed()) {
        let then = Span::around(plan.span().start, 5, 5);
        if plan.who.iter().any(|who| here.contains(who) && known.keeps(*who, then, plan).is_none())
            || !here.iter().all(|person| known.keeps(*person, then, plan).is_some())
        {
            continue;
        }
        let when = known.asked.on(plan.day());
        let title = format!("Nobody is home {when} at {}", known.asked.clock(plan.it.starts_at));
        let because = reasons(known, &here, |who| known.keeps(who, then, plan));
        let text = format!("{}. {because}.", plan.it.title);
        let mut made = notice("nobody-home", plan.name(), plan.it.icon.as_deref().unwrap_or("🚪"), title, text);
        made.weight = weight(known, plan.it.starts_at);
        made.at = Some(plan.it.starts_at);
        made.private = plan.is_private();
        made.about = plan.thing();
        if known.has_ai {
            let ask = format!(
                "Nobody is home for “{}” {}. Suggest what we can do about it.",
                plan.it.title,
                known.asked.on(plan.day())
            );
            made.presses.push(Press { label: "Get suggestions".into(), does: Does::Ask(ask) });
        }
        found.push(made);
    }
}

/// Somebody is away for some days, and the event does not say who. Whatever repeats at home depends on it, so this is for
/// whoever lives here.
fn who_is_away(known: &Known, found: &mut Vec<Notice>) {
    let here = known.at_home();
    if !here.contains(&known.me()) {
        return;
    }
    let mut said = HashSet::new();
    for plan in ahead(known).filter(|plan| absences::is_open(known, plan)) {
        let Some(event) = plan.it.event.filter(|event| said.insert(*event)) else { continue };
        let press =
            |label: &str, people: Vec<Uuid>| Press { label: label.into(), does: touch(&Deed::Going { event, people }) };
        let is_ill = plan.nature.unwell;
        let title = if is_ill {
            format!("Who is “{}” about?", plan.it.title)
        } else {
            format!("Who's going to {}?", plan.it.title)
        };
        let text =
            format!("Starts {}. Their tasks at home can then wait or go to someone else.", known.asked.on(plan.day()));
        let mut made = notice("who-is-away", event, plan.it.icon.as_deref().unwrap_or("🧳"), title, text);
        made.weight = Weight::Matters;
        made.at = Some(plan.it.starts_at);
        made.about = plan.thing();
        if !is_ill {
            let children = known.people.iter().filter(|person| known.is_little(person)).map(|person| person.id);
            made.presses.push(press("Everyone", here.iter().copied().chain(children).collect()));
        }
        // More faces than this are better chosen in the event itself, which opens with a press on the notice.
        let one = |id: &Uuid| press(if *id == known.me() { "Just me" } else { known.first_name(*id) }, vec![*id]);
        made.presses.extend(here.iter().take(2).map(one));
        found.push(made);
    }
}

/// Whether something falls that makes people wet.
fn is_wet(hour: &WeatherHour) -> bool {
    hour.sky.is_wet() && hour.precipitation >= 0.2 * f64::from(hour.hours) && hour.chance.is_none_or(|c| c >= 40.)
}

/// Rain on a picnic.
fn bad_weather_for_plans(known: &Known, found: &mut Vec<Notice>) {
    let Some(weather) = &known.weather else { return };
    let mine: Vec<Uuid> = std::iter::once(known.me()).chain(known.my_little_ones().map(|child| child.id)).collect();
    // A forecast for later than this is a guess.
    let sure = known.asked.hours_ahead(72);
    for plan in ahead(known) {
        let is_mine = plan.who.is_empty() || plan.who.iter().any(|who| mine.contains(who));
        if !plan.nature.outside || !plan.is_timed() || !is_mine || plan.it.starts_at > sure {
            continue;
        }
        let during = weather
            .hours
            .iter()
            .filter(|hour| Span { start: hour.from, end: hour.until() }.shares(plan.span()) > 0 && is_wet(hour));
        // Snow is what some of these are for.
        let is_bad = |hour: &&WeatherHour| {
            hour.sky.thunder || hour.sky.kind != Sky::Snow || hour.sky.strength == Strength::Heavy
        };
        let Some(worst) = during.filter(is_bad).max_by_key(|hour| (hour.sky.thunder, hour.sky.strength)) else {
            continue;
        };
        let (icon, words) = (worst.sky.emoji(worst.night), worst.sky.words());
        let title = format!("{words} during {}", plan.it.title);
        let mut made =
            notice("weather-for-plan", plan.name(), icon, title, format!("{}.", known.asked.at(plan.it.starts_at)));
        made.weight = if worst.sky.thunder { Weight::Matters } else { Weight::Note };
        made.at = Some(plan.it.starts_at);
        made.private = plan.is_private();
        made.about = plan.thing();
        if known.has_ai && !plan.repeats() {
            let ask = format!(
                "The forecast says {} during “{}” {}. Find a better time for it and suggest it to me before you change \
                 anything.",
                words.to_lowercase(),
                plan.it.title,
                known.asked.on(plan.day())
            );
            made.presses.push(Press { label: "Find a better time".into(), does: Does::Ask(ask) });
        }
        found.push(made);
    }
}

/// Somebody asks whether you come.
fn invitations(known: &Known, found: &mut Vec<Notice>) {
    let me = known.me();
    let mut said = HashSet::new();
    for plan in ahead(known) {
        let is_open = plan.it.people.iter().any(|who| who.person == me && who.reply == Reply::Waiting);
        let Some(event) = plan.it.event.filter(|_| is_open) else { continue };
        // An event that repeats is one invitation.
        let Some(by) = known.invited_by.get(&event).filter(|by| **by != me && said.insert(event)) else { continue };
        let title = format!("{}?", plan.it.title);
        let when =
            if plan.is_timed() { known.asked.at(plan.it.starts_at) } else { sentence(&known.asked.on(plan.day())) };
        let text = format!("{when}. {} asks if you are coming.", known.first_name(*by));
        let answer = |label: &str, reply: Reply| Press {
            label: label.into(),
            does: touch(&Deed::Answer { event, original: plan.it.original, when: plan.it.when.clone(), reply }),
        };
        let mut made = notice("invitation", event, plan.it.icon.as_deref().unwrap_or("✉️"), title, text);
        made.weight = if plan.it.starts_at < known.asked.hours_ahead(72) { Weight::Matters } else { Weight::Note };
        made.at = Some(plan.it.starts_at);
        made.people = vec![*by];
        made.private = plan.is_private();
        made.about = plan.thing();
        made.presses = vec![answer("Yes", Reply::Yes), answer("No", Reply::No)];
        found.push(made);
    }
}

fn birthdays(known: &Known, found: &mut Vec<Notice>) {
    let today = known.asked.today();
    for mark in &known.marks {
        let Some(person) = mark.person.filter(|person| *person != known.me()).and_then(|id| known.person(id)) else {
            continue;
        };
        let days = (mark.day - today).get_days();
        if !(0..=7).contains(&days) {
            continue;
        }
        let mut made =
            notice("birthday", format!("{}@{}", person.id, mark.day), "🎂", mark.title.clone(), String::new());
        made.at = Some(hub_dates::day_start(mark.day, &known.asked.zone));
        made.people = vec![person.id];
        made.about = Some(Thing::new(ThingKind::Person, person.id));
        if days == 0 {
            made.weight = Weight::Matters;
            made.text = "Today.".into();
            if person.has_account {
                let text = format!("Happy birthday, {}! 🎉", person.first_name());
                made.presses.push(Press { label: "Send a message".into(), does: Does::Write { to: person.id, text } });
            }
        } else {
            made.text = format!("{}.", sentence(&known.asked.on(mark.day)));
            if known.has_ai {
                let ask = format!("{} {}. Suggest a few gifts.", mark.title, known.asked.on(mark.day));
                made.presses.push(Press { label: "Gift ideas".into(), does: Does::Ask(ask) });
            }
        }
        found.push(made);
    }
}

/// Whether a notice says that it will rain or snow a lot on this day. Then nobody has to say that it rains, too.
pub fn is_heavy(known: &Known, date: Date) -> bool {
    let mut found = Vec::new();
    weather_to_mind(known, &mut found);
    let is_wet = |notice: &Notice| ["heavy-rain", "heavy-snow"].contains(&notice.kind.as_str());
    found.iter().any(|notice| is_wet(notice) && notice.at.is_some_and(|at| known.asked.day_of(at) == date))
}

/// A storm, or the first ice. What the weather does every day is not worth a word here.
fn weather_to_mind(known: &Known, found: &mut Vec<Notice>) {
    let Some(weather) = &known.weather else { return };
    let (now, until) = (known.asked.now, known.asked.hours_ahead(24));
    let hours: Vec<&WeatherHour> =
        weather.hours.iter().filter(|hour| hour.until() > now && hour.from < until && hour.hours == 1).collect();
    let Some(first) = hours.first() else { return };
    let is_ice = |hour: &WeatherHour| hour.temperature <= 0. && first.temperature > 3.;
    type IsIt<'a> = &'a dyn Fn(&WeatherHour) -> bool;
    let rules: [(&str, &str, &str, Weight, IsIt); 5] = [
        ("storm", "💨", "Storm", Weight::Matters, &|hour| {
            hour.wind >= 17. || hour.gusts.is_some_and(|gusts| gusts >= 24.)
        }),
        ("thunder", "⛈", "Thunderstorm", Weight::Note, &|hour| hour.sky.thunder),
        ("heavy-rain", "🌧", "Heavy rain", Weight::Note, &|hour| {
            hour.sky.kind == Sky::Rain && hour.precipitation >= 5.
        }),
        ("heavy-snow", "🌨", "Heavy snow", Weight::Matters, &|hour| {
            hour.sky.kind == Sky::Snow && hour.precipitation >= 1.5
        }),
        ("ice", "🧊", "Freezing temperatures", Weight::Note, &is_ice),
    ];
    for (kind, icon, words, weight, is_it) in rules {
        let Some(begins) = hours.iter().position(|hour| is_it(hour)) else { continue };
        let ends = hours[begins..].iter().find(|hour| !is_it(hour)).map(|hour| hour.from);
        let from = hours[begins].from;
        // Everybody knows which night a time tonight belongs to. That of tomorrow afternoon could be over already.
        let is_tomorrow = from > known.asked.hours_ahead(12) && known.asked.day_of(from) != known.asked.day_of(now);
        let title = match known.asked.clock(from) {
            _ if from <= now => words.to_owned(),
            clock if is_tomorrow => format!("{words} tomorrow from {clock}"),
            clock => format!("{words} from {clock}"),
        };
        let text = match ends {
            Some(ends) if kind == "ice" => format!("Until {}. Roads may be slippery.", known.asked.clock(ends)),
            Some(ends) => format!("Until {}.", known.asked.clock(ends)),
            None if kind == "ice" => "Roads may be slippery.".into(),
            None => "Continues the next day.".into(),
        };
        let mut made = notice(kind, known.asked.day_of(from), icon, title, text);
        made.weight = weight;
        made.at = Some(from);
        made.about = Some(Thing::new(ThingKind::Weather, kind));
        found.push(made);
    }
}

fn clocks_change(known: &Known, found: &mut Vec<Notice>) {
    let Some(change) = known.asked.zone.following(known.asked.now).next() else { return };
    if change.timestamp() > known.asked.hours_ahead(36) {
        return;
    }
    let before = known.asked.zone.to_offset(change.timestamp() - SignedDuration::from_secs(1));
    let hours = (change.offset().seconds() - before.seconds()) / 60;
    let (way, sleep) = if hours > 0 { ("forward", "less") } else { ("back", "more") };
    let long = if hours.abs() == 60 { "an hour".to_owned() } else { format!("{} minutes", hours.abs()) };
    let night = known.asked.on(known.asked.day_of(change.timestamp()));
    let title = format!("Clocks go {way} {long}");
    let text = format!("{}. You get {long} {sleep} sleep.", sentence(&night));
    let mut made = notice("clocks", known.asked.day_of(change.timestamp()), "🕰", title, text);
    made.at = Some(change.timestamp());
    found.push(made);
}

fn touch(deed: &Deed) -> Does {
    Does::Touch(serde_json::to_value(deed).unwrap_or_default())
}

/// Such as `Dentist` for `Dentist with Leo`, where everybody knows by now that it is about Leo.
fn without_name(title: &str, name: &str) -> String {
    let rest = title.strip_prefix(&format!("{name}'s ")).or_else(|| title.strip_prefix(&format!("{name}: ")));
    let rest = rest.or_else(|| title.strip_suffix(&format!(" with {name}"))).unwrap_or(title);
    sentence(rest)
}

/// With a capital letter.
pub fn sentence(words: &str) -> String {
    let mut letters = words.strip_prefix("on ").unwrap_or(words).chars();
    letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect()
}

/// Without the capital letter that a title begins with. Names and abbreviations keep theirs, as far as one can tell.
fn in_a_sentence(title: &str) -> String {
    let first = title.split_whitespace().next().unwrap_or_default();
    const PLAIN: &str = "Dentist Doctor Football Swimming Piano Dinner Lunch Breakfast Movie Pizza Playdate Party Birthday \
        Concert Practice Training Lesson Meeting Picnic Hike Ice Class School Sleepover Family Appointment The A \
        Judo Karate Ballet Dance Dancing Gymnastics Handball Tennis Basketball Volleyball Hockey Riding Skating Skiing \
        Climbing Choir Guitar Violin Drums Chess Scouts Kindergarten Daycare";
    if !PLAIN.split(' ').any(|known| known == first) {
        return title.into();
    }
    let mut letters = title.chars();
    letters.next().into_iter().flat_map(char::to_lowercase).chain(letters).collect()
}

/// Where somebody goes, such as `the dentist`, `a party` or `football`.
fn as_a_goal(title: &str) -> String {
    let words = in_a_sentence(title);
    match words.as_str() {
        "dentist" | "doctor" => format!("the {words}"),
        "party" | "birthday party" | "playdate" | "concert" | "picnic" | "sleepover" | "class" | "lesson"
        | "meeting" | "hike" => format!("a {words}"),
        "appointment" => format!("an {words}"),
        _ => words,
    }
}

/// Such as `a, b and c`.
pub fn and(mut words: Vec<String>) -> String {
    match (words.pop(), words.len()) {
        (None, _) => String::new(),
        (Some(last), 0) => last,
        // Whole sentences need the comma.
        (Some(last), 1) => format!("{}, and {last}", words[0]),
        (Some(last), _) => format!("{}, and {last}", words.join(", ")),
    }
}
