//! What there is for Home: the day in a sentence, the next events, and everyone's day as a line. Anybody in the room can
//! read it there, so it says when something private is on, but not what it is.

use hub_front::{Offer, Offers, Worth};
use hub_notice::{Answer, Asked};
use hub_protocol::{
    calendar::EventStatus,
    front::{HomeKind, HomeSize},
};
use jiff::civil::Date;
use uuid::Uuid;

use crate::{
    Days,
    brief::{self, Facts, PRIVATE},
    known::{Known, Plan},
};

use HomeSize::{Large, Medium, Small};

/// So soon before something begins, it is what counts.
const SOON: i64 = 60;
/// So many of the next events are told.
const TOLD: usize = 4;

impl Offers for Days {
    fn name(&self) -> &'static str {
        "day"
    }

    fn offers<'a>(&'a self, asked: &'a Asked) -> Answer<'a, Vec<Offer>> {
        Box::pin(async {
            let known = self.known(asked).await.map_err(|error| format!("{error:#}"))?;
            Ok(all(&known))
        })
    }
}

pub fn all(known: &Known) -> Vec<Offer> {
    let date = brief::day_to_show(known);
    let facts = Facts::new(known, date);
    let day = Offer::new(HomeKind::Day, "Summary of the day", &[Large, Medium])
        .facts(facts.brief().text())
        .worth(Worth::Usual, "A summary of your day")
        .tells(facts.named());
    [day, upcoming(known)].into_iter().chain(schedule(known, date)).collect()
}

fn title(plan: &Plan) -> &str {
    if plan.is_private() { PRIVATE } else { &plan.it.title }
}

fn upcoming(known: &Known) -> Offer {
    let asked = &known.asked;
    let mut ahead: Vec<&Plan> = known
        .plans
        .iter()
        .filter(|plan| plan.it.status != EventStatus::Cancelled && plan.it.ends_at > asked.now)
        .collect();
    // What takes whole days only counts if there is nothing else, like in the app.
    ahead.sort_by_key(|plan| (!plan.is_timed(), plan.it.starts_at));
    let says = |plan: &&Plan| match plan.is_timed() {
        true if plan.it.starts_at <= asked.now => {
            format!("{} until {}", title(plan), asked.end(plan.it.ends_at, asked.today()))
        }
        true => format!("{}: {}", asked.at(plan.it.starts_at), title(plan)),
        false => format!("{} {}", title(plan), asked.on(plan.day().max(asked.today()))),
    };
    let facts: Vec<String> = ahead.iter().take(TOLD).map(says).collect();
    let (worth, why) = match ahead.first() {
        None => (Worth::Little, "You have no events this week".to_owned()),
        Some(next) if !next.is_timed() => (Worth::Usual, says(next)),
        Some(next) => {
            let starts_in = next.it.starts_at.duration_since(asked.now).as_mins();
            let starts = format!("{} starts at {}", title(next), asked.clock(next.it.starts_at));
            match starts_in {
                ..=0 => (
                    Worth::Useful,
                    format!("{} is on until {}", title(next), asked.end(next.it.ends_at, asked.today())),
                ),
                1..=SOON => (Worth::Matters, starts),
                _ if next.day() == asked.today() => (Worth::Useful, starts),
                _ => (Worth::Usual, format!("Your next event is {}", asked.on(next.day()))),
            }
        }
    };
    let facts = if facts.is_empty() { "No events this week".into() } else { facts.join("; ") };
    let offer = Offer::new(HomeKind::Upcoming, "Upcoming events", &[Medium, Small, Large]).facts(facts);
    // The next one is what it is about, and all that it shows when it is small.
    offer.worth(worth, why).tells(ahead.first().and_then(|next| next.thing()))
}

/// None for somebody who lives alone.
fn schedule(known: &Known, date: Date) -> Option<Offer> {
    if known.people.len() < 2 {
        return None;
    }
    let that_day = |person: Uuid| -> Vec<&Plan> {
        let mine = known.plans.iter().filter(|plan| plan.is_timed() && plan.who.contains(&person));
        mine.filter(|plan| plan.day() == date && plan.it.status != EventStatus::Cancelled).collect()
    };
    let busy: Vec<_> = known.people.iter().map(|person| (person, that_day(person.id))).collect();
    let busy: Vec<_> = busy.into_iter().filter(|(_, plans)| !plans.is_empty()).collect();
    let clock = |moment| known.asked.clock(moment);
    let says = busy.iter().map(|(person, plans)| {
        let from = plans.iter().map(|plan| plan.it.starts_at).min().unwrap_or_default();
        let until = plans.iter().map(|plan| plan.it.ends_at).max().unwrap_or_default();
        let what = if let [one] = plans.as_slice() { title(one).to_owned() } else { format!("{} events", plans.len()) };
        format!("{}: {what}, {} to {}", person.first_name(), clock(from), clock(until))
    });
    let day = known.asked.on(date);
    let (worth, why) = match busy.as_slice() {
        [] => (Worth::Little, format!("Nobody has events {day}")),
        [(one, _)] => (Worth::Usual, format!("{} has events {day}", one.first_name())),
        many => (Worth::Useful, format!("{} people have events {day}", many.len())),
    };
    let facts = if busy.is_empty() { why.clone() } else { format!("{day}. {}", says.collect::<Vec<_>>().join("; ")) };
    Some(Offer::new(HomeKind::Schedule, "Family schedule", &[Medium, Large]).facts(facts).worth(worth, why))
}
