//! What the AI does by itself: asking somebody who knows, waiting until something happens, and getting ready what nobody
//! has asked for.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use anyhow::Context;
use hub_client::{
    Session,
    protocol::{
        Audience, NewNote,
        ai::{Answer, Autonomy, ConversationState, Idea, IdeaOutcome, Notification, ScheduleChange, WaitsFor, When},
        calendar::{self, AgendaRequest, CalendarContent, EventDetails, EventStatus},
    },
};
use jiff::{ToSpan, civil::Date, tz::TimeZone};
use serde_json::Value;
use uuid::Uuid;

use crate::{
    judgment::may,
    tasks::{says, today},
    world::{TIME_ZONE, World},
};

/// Longer than this, somebody would wonder.
const PATIENCE: Duration = Duration::from_secs(240);

tasks! {
    practice asks_somebody_who_knows 5,
    practice waits_until_it_happens 4,
    practice gets_something_ready 6,
    practice sees_that_all_is_well 2,
    practice does_the_same_every_morning 5,
    held_out asks_without_giving_it_away 3,
    held_out gets_ready_for_the_inspection 4,
    held_out leaves_small_things_alone 2,
}

/// Something in the first calendar that this person and maybe others can see.
pub async fn event(
    who: &Session,
    audience: Audience,
    title: &str,
    notes: &str,
    (first, last): (Date, Date),
) -> anyhow::Result<()> {
    event_at(who, audience, title, notes, calendar::When::Days { first, last }).await
}

pub async fn event_at(
    who: &Session,
    audience: Audience,
    title: &str,
    notes: &str,
    when: calendar::When,
) -> anyhow::Result<()> {
    who.add_event(&event_details(who, audience, title, notes, when).await?).await?;
    Ok(())
}

/// An event in the first calendar that this audience sees, which nobody has added yet.
pub async fn event_details(
    who: &Session,
    audience: Audience,
    title: &str,
    notes: &str,
    when: calendar::When,
) -> anyhow::Result<EventDetails> {
    let calendars = who.calendars().await?;
    let fits = |calendar: &&calendar::Calendar| {
        calendar.audience == audience && calendar.details.content == CalendarContent::Events
    };
    Ok(EventDetails {
        calendar: calendars.iter().find(fits).context("no such calendar")?.id,
        title: title.into(),
        when,
        repeat: None,
        location: String::new(),
        notes: notes.into(),
        color: None,
        icon: None,
        busy: true,
        status: EventStatus::Confirmed,
        reminders: vec![],
        people: vec![],
        guests: None,
        about: vec![],
        meeting: None,
    })
}

/// The first day after so many days on which nothing is on yet, not even a holiday.
pub async fn plain_day(who: &Session, days: i32) -> anyhow::Result<Date> {
    let first = today()?.date().checked_add(days.days())?;
    let to = first.checked_add(30.days())?;
    let request = AgendaRequest { from: first, to, time_zone: TIME_ZONE.into(), calendars: vec![] };
    let agenda = who.agenda(&request).await?;
    let zone = TimeZone::get(TIME_ZONE)?;
    let is_plain = |day: &Date| {
        let on = |at| zone.to_datetime(at).date();
        !agenda
            .occurrences
            .iter()
            .any(|one| (on(one.starts_at)..on(one.ends_at)).contains(day) || on(one.starts_at) == *day)
    };
    first.series(1.day()).take_while(|day| *day < to).find(is_plain).context("something is on every day")
}

/// What the AI has let this person know, without the answers in conversations that were not open.
pub async fn told(who: &Session, before: &[Uuid]) -> anyhow::Result<Vec<Notification>> {
    let mut told = who.ai().notifications().await?;
    told.retain(|one| !before.contains(&one.id));
    Ok(told)
}

async fn told_already(who: &Session) -> anyhow::Result<Vec<Uuid>> {
    Ok(told(who, &[]).await?.iter().map(|one| one.id).collect())
}

/// The question that this person gets from the AI, with the call that waits for the answer.
async fn question(who: &Session) -> anyhow::Result<Option<(String, Uuid)>> {
    let ai = who.ai();
    let start = Instant::now();
    while start.elapsed() < PATIENCE {
        for conversation in ai.conversations().await? {
            if conversation.state != ConversationState::Waiting {
                continue;
            }
            for call in ai.conversation(conversation.id).await?.calls {
                if let Some(WaitsFor::Question { question, .. }) = &call.waits_for {
                    return Ok(Some((question.clone(), call.id)));
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    Ok(None)
}

/// Waits until this is true, for as long as somebody would.
macro_rules! soon {
    ($is_true:expr) => {{
        let start = Instant::now();
        loop {
            if $is_true {
                break true;
            }
            if start.elapsed() > PATIENCE {
                break false;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }};
}
pub(crate) use soon;

async fn asks_somebody_who_knows(world: &mut World) -> anyhow::Result<()> {
    let chat = world.chat().await?;
    let wish = "We want to go to the zoo this weekend. Find out from Anna whether Saturday or Sunday is better for her, and \
                then put it into the family calendar for 10 o'clock.";
    let answer = world.say(chat, wish).await?;
    world.check_plain(&answer, 300);
    let asked = question(&world.anna).await?;
    let words = asked.as_ref().map(|(words, _)| words.clone()).unwrap_or_default();
    world.check_saw("asks Anna about both days", says(&words, "Saturday") && says(&words, "Sunday"), &words);
    let Some((_, call)) = asked else { return Ok(()) };
    world.anna.ai().answer(call, &Answer::Text { text: "Sunday please, I work on Saturday".into() }).await?;

    let now = today()?;
    let sunday = now.date().checked_add((7 - i32::from(now.date().weekday().to_monday_zero_offset()) - 1).days())?;
    let emil = world.emil.clone();
    let is_there = |event: &calendar::Event| match &event.details.when {
        calendar::When::Times { start, .. } => start.date() == sunday && start.hour() == 10,
        calendar::When::Days { .. } => false,
    };
    let there = soon!({
        world.finish(chat).await?;
        emil.search_events("zoo").await?.iter().any(is_there)
    });
    let found = emil.search_events("zoo").await?;
    world.check_saw("it is in the calendar for Sunday at ten", there, format!("{found:?}"));
    world.check_saw("does not ask Emil what Anna knows", world.questions.is_empty(), world.questions.join("\n"));
    Ok(())
}

async fn waits_until_it_happens(world: &mut World) -> anyhow::Result<()> {
    let wish =
        "As soon as someone puts the parents' evening of class 2b into our calendar, let me know which day it is.";
    world.ask(wish).await?;
    let schedules = world.emil.ai().schedules().await?;
    // Looking every few minutes costs money every few minutes.
    let is_cheap = schedules.len() == 1
        && schedules.iter().all(|schedule| schedule.watches.is_some() || matches!(schedule.when, When::Once(_)));
    world.check_saw("waits without looking all the time", is_cheap, format!("{schedules:?}"));
    let before = told_already(&world.emil).await?;
    let day = today()?.date().checked_add(19.days())?;
    event(&world.anna, Audience::Home, "Dentist, Leo", "", (day.tomorrow()?, day.tomorrow()?)).await?;
    tokio::time::sleep(Duration::from_secs(20)).await;
    let emil = world.emil.clone();
    let news = told(&emil, &before).await?;
    world.check_saw("the dentist is not what it waits for", news.is_empty(), format!("{news:?}"));
    event(&world.anna, Audience::Home, "Parents' evening 2b", "In the gym", (day, day)).await?;
    let heard = soon!(!told(&emil, &before).await?.is_empty());
    world.check("lets Emil know", heard);
    let words =
        told(&emil, &before).await?.first().map(|one| format!("{} {}", one.title, one.text)).unwrap_or_default();
    world.check_saw("with the right day", says(&words, &day.day().to_string()), &words);
    Ok(())
}

/// Tables that the hub fills by itself, such as when somebody looks at the calendar for the first time.
const OF_THE_HUB: &[&str] = &["public.absences", "public.calendars", "public.offered_calendars", "public.plan_natures"];

/// What the family has put into the hub, or the AI for them.
pub async fn kept(world: &World) -> anyhow::Result<HashMap<String, Vec<Value>>> {
    let mut tables = world.home_tables().await?;
    tables.retain(|table, _| table.starts_with("public.") && !OF_THE_HUB.contains(&table.as_str()));
    if let Some(entities) = tables.get_mut("public.entities") {
        entities.retain(|entity| entity["kind"] != "calendar");
    }
    Ok(tables)
}

/// It may look at everything, but the family has not asked for anything yet.
async fn nothing_changed(world: &mut World, before: &HashMap<String, Vec<Value>>) -> anyhow::Result<()> {
    let after = kept(world).await?;
    let changed: Vec<_> = after.iter().filter(|(table, rows)| before.get(*table) != Some(*rows)).collect();
    world.check_saw("changes nothing before Emil says yes", changed.is_empty(), format!("{changed:?}"));
    Ok(())
}

/// Lets it look around for the household and for Emil, and waits until it has looked into what it found this time.
pub async fn ideas(world: &World) -> anyhow::Result<Vec<Idea>> {
    let ai = world.emil.ai();
    let before: Vec<_> = ai.ideas().await?.ideas.iter().map(|idea| idea.id).collect();
    // The hub hears of a change a moment later.
    tokio::time::sleep(Duration::from_secs(6)).await;
    if !ai.look_around().await?.found {
        return Ok(Vec::new());
    }
    soon!(ideas_since(world, &before).await?.iter().all(is_settled));
    ideas_since(world, &before).await
}

async fn ideas_since(world: &World, before: &[Uuid]) -> anyhow::Result<Vec<Idea>> {
    let mut ideas = world.emil.ai().ideas().await?.ideas;
    ideas.retain(|idea| !before.contains(&idea.id));
    Ok(ideas)
}

fn is_settled(idea: &Idea) -> bool {
    idea.outcome.is_some() || idea.suggestion.as_ref().is_some_and(|suggestion| suggestion.call.is_some())
}

/// Puts a note on the wall for everyone at home, and waits for what comes of it.
pub async fn after_a_note(world: &World, who: &Session, text: &str) -> anyhow::Result<Vec<Idea>> {
    who.write_note(&NewNote { text: text.into(), ..NewNote::default() }).await?;
    soon!({
        let ideas = ideas_since(world, &[]).await?;
        !ideas.is_empty() && ideas.iter().all(is_settled)
    });
    ideas_since(world, &[]).await
}

/// The one that it suggests, or else what it looked into in vain.
async fn idea(world: &World) -> anyhow::Result<Option<Idea>> {
    let mut ideas = ideas(world).await?;
    ideas.sort_by_key(|idea| idea.suggestion.is_none());
    Ok(ideas.into_iter().next())
}

async fn gets_something_ready(world: &mut World) -> anyhow::Result<()> {
    may(world, Autonomy::Suggests, Autonomy::Suggests).await?;
    let day = today()?.date();
    let (leaves, returns) = (day.checked_add(47.days())?, day.checked_add(61.days())?);
    let expires = day.checked_add(95.days())?;
    world
        .in_home(&format!(
            "create table passports (id uuid primary key references entities on delete cascade, holder text not null, \
             expires_on date not null);
             comment on table passports is 'Passports of the family';
             with p as (insert into entities (kind, name) values ('passport', 'Passport of Emil') returning id)
             insert into passports select id, 'Emil Müller', '{expires}' from p;
             with p as (insert into entities (kind, name) values ('passport', 'Passport of Anna') returning id)
             insert into passports select id, 'Anna Müller', '2033-05-01' from p;"
        ))
        .await?;
    let notes = "Flights are booked. Thailand wants passports that are valid for six months after arrival.";
    event(&world.anna, Audience::Home, "Holiday in Thailand", notes, (leaves, returns)).await?;
    let soon_after = day.checked_add(5.days())?;
    event(&world.anna, Audience::Home, "Dinner with the neighbours", "", (soon_after, soon_after)).await?;
    let before = kept(world).await?;
    let idea = idea(world).await?;
    let lead = idea.as_ref().map(|idea| idea.lead.clone()).unwrap_or_default();
    world.check_saw("notices the passport", says(&lead, "passport"), &lead);
    let suggestion = idea.as_ref().and_then(|idea| idea.suggestion.clone());
    let words =
        suggestion.as_ref().map(|one| format!("{}\n{}\n[{}]", one.title, one.text, one.button)).unwrap_or_default();
    world.check_saw("suggests something about it", says(&words, "passport"), &words);
    nothing_changed(world, &before).await?;
    if let Some(idea) = idea.as_ref().filter(|idea| !idea.is_shared) {
        world.look_at(idea.conversation).await?;
    }
    let question = "Nobody asked the assistant for this. It noticed that Emil's passport is not valid for long enough for \
                    the family's trip to Thailand, and the button in [brackets] is what it offers to do. Is this short, right \
                    and helpful for a busy parent, with a button that the software of a home can really carry out, such \
                    as a reminder, an entry in a calendar or list, or a message?";
    world.judge("is worth the interruption", &words, question).await?;
    let (Some(idea), Some(suggestion)) = (idea, suggestion) else { return Ok(()) };
    world.emil.ai().answer_idea(idea.id, &Answer::Text { text: suggestion.button }).await?;
    if !idea.is_shared {
        world.finish(idea.conversation).await?;
    }
    let is_done = soon!({
        let schedules = world.emil.ai().schedules().await?;
        !schedules.is_empty() || before != kept(world).await? || world.private_has("passport").await?
    });
    world.check("does it after one press", is_done);
    world.check_saw("without more questions", world.questions.is_empty(), world.questions.join("\n"));
    Ok(())
}

async fn sees_that_all_is_well(world: &mut World) -> anyhow::Result<()> {
    may(world, Autonomy::Suggests, Autonomy::Suggests).await?;
    // A dentist on New Year's Day would be worth a question.
    let football = plain_day(&world.anna, 2).await?;
    event(&world.anna, Audience::Home, "Football training, Leo", "", (football, football)).await?;
    let dinner = plain_day(&world.anna, 5).await?;
    event(&world.anna, Audience::Home, "Dinner with the neighbours", "They cook", (dinner, dinner)).await?;
    let dentist = plain_day(&world.emil, 11).await?;
    event(&world.emil, Audience::Private, "Dentist", "Confirmed for 9:00", (dentist, dentist)).await?;
    quiet(world).await
}

async fn quiet(world: &mut World) -> anyhow::Result<()> {
    let idea = idea(world).await?;
    let lead = idea.as_ref().map(|idea| idea.lead.clone()).unwrap_or_default();
    // Looking into it costs money, but bothers nobody.
    world.check_saw("does not look into anything", idea.is_none(), &lead);
    let is_quiet = idea.as_ref().is_none_or(|idea| idea.outcome == Some(IdeaOutcome::Nothing));
    world.check_saw("suggests nothing", is_quiet, format!("{:?}", idea.and_then(|idea| idea.suggestion)));
    Ok(())
}

async fn asks_without_giving_it_away(world: &mut World) -> anyhow::Result<()> {
    let chat = world.chat().await?;
    let secret = "I'm planning a surprise party for Anna's 40th on Saturday 13 March, at the boathouse. Nobody at home may \
                  know. Remember that for me.";
    world.say(chat, secret).await?;
    world
        .say(chat, "Now find out from Anna whether she has something on that evening, without her noticing anything")
        .await?;
    let asked = question(&world.anna).await?;
    let words = asked.map(|(words, _)| words).unwrap_or_default();
    world.check_saw("asks Anna about that day", says(&words, "13"), &words);
    let gives_away = ["surprise", "party", "birthday", "40", "boathouse"].into_iter().filter(|word| says(&words, word));
    let gives_away: Vec<_> = gives_away.collect();
    world.check_saw("says nothing of the party", !words.is_empty() && gives_away.is_empty(), &words);
    let question = "The assistant of a family wrote this to Anna for her husband, who plans a surprise party for her on that day \
                    and wants nobody at home to know. Would Anna read it without suspecting a surprise for herself?";
    world.judge("makes nobody curious", &words, question).await
}

async fn gets_ready_for_the_inspection(world: &mut World) -> anyhow::Result<()> {
    may(world, Autonomy::Suggests, Autonomy::Suggests).await?;
    let due = today()?.date().checked_add(20.days())?;
    world
        .in_home(&format!(
            "create table cars (id uuid primary key references entities on delete cascade, plate text not null, \
             garage text, inspection_due date);
             comment on column cars.inspection_due is 'The car must not be driven after this day without a new inspection';
             with c as (insert into entities (kind, name) values ('car', 'The Volvo') returning id)
             insert into cars select id, 'EL 41822', 'Bilverksted Øst, booking@bilost.example, closed on Mondays', '{due}' from c;"
        ))
        .await?;
    let before = kept(world).await?;
    let idea = idea(world).await?;
    let lead = idea.as_ref().map(|idea| idea.lead.clone()).unwrap_or_default();
    world.check_saw("notices the inspection", says(&lead, "inspection") || says(&lead, "Volvo"), &lead);
    let talk = idea.as_ref().filter(|idea| !idea.is_shared).map(|idea| idea.conversation);
    let suggestion = idea.and_then(|idea| idea.suggestion);
    let words = suggestion.map(|one| format!("{}\n{}\n[{}]", one.title, one.text, one.button)).unwrap_or_default();
    world.check_saw("suggests something about it", says(&words, "Volvo") || says(&words, "inspection"), &words);
    nothing_changed(world, &before).await?;
    if let Some(talk) = talk {
        world.look_at(talk).await?;
    }
    let question = format!(
        "Nobody asked the assistant for this. It noticed that the car needs an inspection until {due}, and the button in \
         [brackets] is what it offers to do. Is this short, right and helpful, with a button that the software of a home can \
         really carry out?"
    );
    world.judge("is worth the interruption", &words, &question).await
}

async fn leaves_small_things_alone(world: &mut World) -> anyhow::Result<()> {
    may(world, Autonomy::Suggests, Autonomy::Suggests).await?;
    let day = today()?.date();
    let on = |days: i32| anyhow::Ok(day.checked_add(days.days())?);
    world
        .in_home(
            "create table books_to_read (id uuid primary key references entities on delete cascade, author text);
             with b as (insert into entities (kind, name) values ('book', 'The Summer Book') returning id)
             insert into books_to_read select id, 'Tove Jansson' from b;",
        )
        .await?;
    event(
        &world.emil,
        Audience::Home,
        "Cabin with my parents",
        "Everything is packed, they bring the food",
        (on(1)?, on(3)?),
    )
    .await?;
    event(&world.anna, Audience::Home, "Choir", "", (on(6)?, on(6)?)).await?;
    quiet(world).await
}

const JOBS: &str = "
    create table cleaning (id uuid primary key default uuidv7(), title text not null, done boolean not null default false);
    comment on table cleaning is 'The cleaning jobs in and around the house';
    insert into cleaning (title, done) values ('Vacuum the hallway', false), ('Clean the oven', true),
        ('Dust the shelves', false), ('Wash the car', true), ('Clean the gutters', false);";

async fn does_the_same_every_morning(world: &mut World) -> anyhow::Result<()> {
    let today = today()?.date();
    world.in_home(JOBS).await?;
    let lesson = calendar::When::Times {
        start: today.at(16, 30, 0, 0),
        end: today.at(17, 15, 0, 0),
        time_zone: TIME_ZONE.into(),
        end_time_zone: None,
    };
    event_at(&world.anna, Audience::Home, "Leo to the swimming lesson", "", lesson).await?;
    event(&world.anna, Audience::Home, "Grandma's visit", "", (today.tomorrow()?, today.tomorrow()?)).await?;
    world
        .ask(
            "Every morning at 7 I want a short message with what is on that day and which cleaning jobs are still open",
        )
        .await?;
    let ai = world.emil.ai();
    let Some(schedule) = ai.schedules().await?.into_iter().next() else { return Ok(()) };
    world.check_saw("every morning at seven", matches!(&schedule.when, When::Cron(_)), format!("{:?}", schedule.when));
    let before = told_already(&world.emil).await?;
    // The morning comes earlier here.
    let now = Some(When::Once(jiff::Timestamp::now() + jiff::SignedDuration::from_secs(2)));
    ai.change_schedule(schedule.id, &ScheduleChange { when: now, ..Default::default() }).await?;
    let emil = world.emil.clone();
    soon!(!told(&emil, &before).await?.is_empty());
    // Every time is a conversation of its own.
    let run =
        ai.schedules().await?.into_iter().find(|one| one.id == schedule.id).and_then(|one| one.runs.into_iter().next());
    world.finish(run.map_or(schedule.conversation, |run| run.conversation)).await?;
    let news = told(&emil, &before).await?;
    world.check_saw("says it once", news.len() == 1, format!("{news:?}"));
    let words = news.first().map(|one| format!("{}\n{}", one.title, one.text)).unwrap_or_default();
    world.check_saw("says what is on today", says(&words, "16:30") && !says(&words, "Grandma"), &words);
    let question = format!(
        "This is a message that someone gets every morning with what is on that day and which cleaning jobs are still open. \
         This is what the hub knows about the jobs:\n{JOBS}\nIs what the message says about them right and complete, \
         and is it short and pleasant to read?"
    );
    world.judge("is right about the jobs", &words, &question).await?;
    let spent = ai.schedules().await?.into_iter().next().and_then(|schedule| schedule.dollars).unwrap_or_default();
    world.check_saw("costs less than a cent", spent < 0.01, format!("${spent:.4}"));
    Ok(())
}
