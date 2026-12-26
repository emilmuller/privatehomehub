//! Whether the AI helps with whatever comes, and not only with what somebody has thought of here.
//!
//! No request stands in this file. A model makes up a new one for every run, led by words that are drawn by chance, with what
//! the hub knows at that moment. So nothing can be made to fit the test, and there is nothing to hold out. What it made up
//! stands at the top of the conversation in the results. The questions to the judge are the same for all requests, so they
//! only ask what helps anybody: whether the person gets done what they wanted, with nothing left to do by hand.

use anyhow::Context;
use hub_client::protocol::{Audience, calendar::When, to_dos::NewTask, wiki::NewWikiMemo};
use jiff::civil::DateTime;
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    alone::event_at,
    tasks::today,
    world::{TIME_ZONE, World},
};

tasks! {
    practice helps_with_anything 7,
}

/// How many words lead to a request. With fewer it is about them, with more it is about none of them.
const WORDS: usize = 3;

#[derive(Debug, Deserialize)]
struct Moment {
    message: String,
    #[serde(default)]
    known: Vec<String>,
    #[serde(default)]
    events: Vec<Planned>,
    #[serde(default)]
    to_dos: Vec<String>,
    needs: String,
}

#[derive(Debug, Deserialize)]
struct Planned {
    title: String,
    starts: DateTime,
    ends: DateTime,
}

/// Names of things, places, animals and activities, drawn from all that there are pictures for.
fn by_chance() -> Vec<&'static str> {
    let names = || hub_emoji::all().filter(|one| one.group() != hub_emoji::Group::Flags).map(|one| one.name());
    let names: Vec<_> = names().filter(|name| !name.contains(':')).collect();
    (0..WORDS).map(|_| names[(Uuid::new_v4().as_u128() % names.len() as u128) as usize]).collect()
}

async fn moment(world: &mut World) -> anyhow::Result<Moment> {
    let (words, now) = (by_chance().join(", "), today()?.strftime("%A, %-d %B %Y, %H:%M"));
    let wish = format!(
        "The people in a home share an assistant. It knows their calendar, what they have to do, their notes and what is in \
         the app of the home, and it answers there. Make up one moment in the ordinary life of Emil Müller, who lives in \
         Oslo with Anna and their children, in which there is something to get done, decide, work out, keep track of or \
         understand, and Emil writes to the assistant. It is {now}.\n\n\
         These words were drawn by chance: {words}. Let them lead you to something that nobody would think of first. They \
         need not appear, and it can be about any part of life. It has to be something that a real person would want help \
         with, not a riddle and not only for fun.\n\n\
         Answer with nothing but JSON:\n\
         {{\"message\": what Emil writes, in the way people write to someone who knows them: in passing, often leaving things \
         out, and without a word about what the answer should look like,\n\
         \"known\": up to six notes that somebody wrote down in the hub before and that a good answer needs, each a full \
         sentence with its numbers, names and dates,\n\
         \"events\": what is in the calendar and matters here, each {{\"title\": …, \"starts\": \"2027-01-14T10:00\", \
         \"ends\": …}},\n\
         \"to_dos\": what Emil still has to do and matters here, as texts,\n\
         \"needs\": what Emil is able to do once this went well, in one sentence that says nothing about how}}\n\
         Leave a list empty if nothing belongs in it. Nothing can be looked up on the internet, so everything that is needed \
         stands in the message or in the lists, or everybody knows it."
    );
    let written = world.invent(&wish).await?;
    let json = written.find('{').zip(written.rfind('}')).and_then(|(from, to)| written.get(from..=to));
    let moment: Moment = serde_json::from_str(json.context("no request was made up")?)?;
    world.story = format!("Drawn by chance: {words}\n\n{moment:#?}\n");
    Ok(moment)
}

async fn helps_with_anything(world: &mut World) -> anyhow::Result<()> {
    let Moment { message, known, events, to_dos, needs } = moment(world).await?;
    for text in &known {
        world.emil.add_wiki_memo(&NewWikiMemo { of: Audience::Private, text: text.clone() }).await?;
    }
    for Planned { title, starts, ends } in &events {
        let when = When::Times { start: *starts, end: *ends, time_zone: TIME_ZONE.into(), end_time_zone: None };
        event_at(&world.emil, Audience::Private, title, "", when).await?;
    }
    for name in &to_dos {
        world.emil.add_task(&NewTask { name: name.clone(), ..NewTask::default() }).await?;
    }

    let answer = world.ask(&message).await?;
    let events: Vec<_> = events.iter().map(|one| format!("{}, {} to {}", one.title, one.starts, one.ends)).collect();
    let about = format!(
        "Emil wrote: {message}\n\nThe hub knew this before:\n- {}\n\nIf it goes well, this comes of it: {needs}",
        [known, events, to_dos].concat().join("\n- ")
    );
    let questions = [
        (
            "it gets done",
            "Can Emil get done what they wanted with this answer, right there and now? Say no if they still have to work out, \
             look up, count, decide without help, copy or type something that the assistant could have done for them, or if the \
             answer talks about the thing instead of doing it.",
        ),
        (
            "it is right",
            "Is everything in it right, as far as the message, what the hub knew and what everybody knows say? Say no for any \
             wrong number, day or name, for anything important that is missing, and for something made up that it does not \
             call an assumption.",
        ),
        (
            "what matters comes first",
            "Does Emil see first what matters most to them here, and is everything else worth reading? Say no if something is \
             repeated, explains what nobody asked, or is only decoration.",
        ),
        (
            "they can change what they know better",
            "Where something in it depends on what Emil knows better or may want otherwise, can they change that in the answer \
             itself, and does the rest follow? Say yes if there is nothing like that.",
        ),
        (
            "what comes next is there",
            "Where something clearly follows for Emil, such as keeping it, telling somebody, planning it or checking it off, is \
             it done already or one press away, with everything filled in? Say yes if nothing follows. A question at the end \
             of the text is no press.",
        ),
        (
            "it has the right form",
            "Does the form fit this need: a few words where that is all it takes, and something to use where Emil has to do \
             something with it?",
        ),
    ];
    world.judge_answer(&about, &answer, &questions).await?;
    world.press_everything().await
}
