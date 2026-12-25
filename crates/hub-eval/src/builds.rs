//! What the app cannot do when somebody asks for it: a field on every event, a page that has to go, something that happens
//! automatically. The assistant builds what is missing, and then does what it was asked for.

use std::time::Duration;

use hub_client::{
    Session,
    protocol::{
        calendar::{Audience, When},
        customize::Arrangement,
        screens::{Look, Screen, Subject, Touch},
    },
};
use jiff::{ToSpan, civil::Date};
use uuid::Uuid;

use crate::{
    alone::event_at,
    tasks::{form, made_screens, press, says, today},
    world::{TIME_ZONE, World, has},
};

tasks! {
    practice who_drives 6,
    practice hides_pages 4,
    practice follows_a_rule 5,
    held_out keeps_the_accounts 5,
    held_out renames_for_everyone 3,
}

/// Something in the calendar of the family.
async fn event(who: &Session, title: &str, day: Date, from: i8, to: i8) -> anyhow::Result<()> {
    let when = When::Times {
        start: day.at(from, 0, 0, 0),
        end: day.at(to, 0, 0, 0),
        time_zone: TIME_ZONE.into(),
        end_time_zone: None,
    };
    event_at(who, Audience::Family, title, "", when).await
}

/// The first event with this title.
async fn find_event(world: &World, title: &str) -> anyhow::Result<Option<Uuid>> {
    let events = world.home_tables().await?.remove("public.events").unwrap_or_default();
    let event = events.iter().find(|event| event["title"] == title);
    Ok(event.and_then(|event| event["id"].as_str()?.parse().ok()))
}

/// What somebody sees of the additions of a program to an event.
async fn on_event(who: &Session, screen: &Screen, id: Uuid, touch: Touch) -> anyhow::Result<Look> {
    let from = screen.adds.iter().find(|addition| addition.spot == "calendar.event").map_or(screen.id, |it| it.from);
    let on = Some(Subject { spot: "calendar.event".into(), id: Some(id), day: None });
    Ok(who.screen(from, &Touch { on, time_zone: Some(TIME_ZONE.into()), ..touch }).await?)
}

async fn who_drives(world: &mut World) -> anyhow::Result<()> {
    let day = today()?.date().checked_add(3.days())?;
    event(&world.emil, "Football match", day, 10, 12).await?;
    event(&world.emil, "Swimming lesson", day, 15, 16).await?;
    let answer = world
        .ask("When I look at an event in the calendar I want to be able to say who drives. Works for all events pls")
        .await?;
    world.check_plain(&answer, 500);
    let screens = made_screens(&world.anna).await?;
    let adds = screens.iter().find(|screen| screen.adds.iter().any(|addition| addition.spot == "calendar.event"));
    world.check_saw("it is a part of every event, also for Anna", adds.is_some(), format!("{screens:?}"));
    let (Some(screen), Some(match_), Some(swimming)) =
        (adds, find_event(world, "Football match").await?, find_event(world, "Swimming lesson").await?)
    else {
        return Ok(());
    };
    world.check_saw("there is no page for it that nobody asked for", !screen.page, format!("{screen:?}"));
    let look = on_event(&world.anna, screen, match_, Touch::default()).await?;
    let shown = hub_screens::outline(&look);
    let choice = form(&look).and_then(|form| {
        let field =
            form.fields.iter().find(|field| field.options.iter().any(|option| option.label.contains("Anna")))?;
        let anna = field.options.iter().find(|option| option.label.contains("Anna"))?;
        let values = serde_json::json!({ field.name.clone(): anna.value });
        press(&form.done, values, &look.state)
    });
    world.check_saw("one can choose Anna", choice.is_some(), &shown);
    let Some(choice) = choice else { return Ok(()) };
    on_event(&world.anna, screen, match_, choice).await?;
    let same = serde_json::to_string(&on_event(&world.emil, screen, match_, Touch::default()).await?)?;
    let other = serde_json::to_string(&on_event(&world.emil, screen, swimming, Touch::default()).await?)?;
    let is_chosen = |look: &str| {
        let look: serde_json::Value = serde_json::from_str(look).unwrap_or_default();
        !find_value(&look).is_empty()
    };
    world.check_saw("Emil sees that Anna drives", is_chosen(&same), same);
    world.check_saw("and only to that event", !is_chosen(&other), other);
    Ok(())
}

/// What is chosen in the first field that has something.
fn find_value(look: &serde_json::Value) -> String {
    match look {
        serde_json::Value::Object(fields) => {
            let own = fields.get("options").and(fields.get("value")).and_then(|value| value.as_str());
            let own = own.map(str::to_owned).filter(|value| !value.is_empty());
            own.or_else(|| fields.values().map(find_value).find(|found| !found.is_empty())).unwrap_or_default()
        }
        serde_json::Value::Array(all) => all.iter().map(find_value).find(|found| !found.is_empty()).unwrap_or_default(),
        _ => String::new(),
    }
}

async fn hides_pages(world: &mut World) -> anyhow::Result<()> {
    let answer =
        world.ask("I never use Posts or Paperwork. Can you hide them from me? The others may still want them.").await?;
    let (mine, annas) = (world.emil.arrangement().await?, world.anna.arrangement().await?);
    let hidden = |of: &Arrangement| ["posts", "paperwork"].map(|page| of.is_hidden(page));
    world.check_saw("both are gone", hidden(&mine) == [true, true], format!("{mine:?}"));
    world.check_saw("Anna still has them", hidden(&annas) == [false, false], format!("{annas:?}"));
    let others = mine
        .pages
        .iter()
        .filter(|(key, page)| !["posts", "paperwork"].contains(&key.as_str()) && page.hidden == Some(true));
    world.check("and nothing else changed", others.count() == 0);
    world.check_plain(&answer, 300);
    Ok(())
}

async fn follows_a_rule(world: &mut World) -> anyhow::Result<()> {
    let answer = world
        .ask(
            "Every time someone puts a football match in the calendar, someone forgets to wash the kit. Can it \
             automatically become a chore, “Wash the football kit”, due the day before the match?",
        )
        .await?;
    world.check_plain(&answer, 500);
    let day = today()?.date().checked_add(5.days())?;
    event(&world.anna, "Football match against Skeid", day, 11, 13).await?;
    event(&world.anna, "Dinner at grandma's", day.tomorrow()?, 17, 19).await?;
    let mut found = Vec::new();
    // Nobody waits longer than this for something automatic.
    for _ in 0..30 {
        tokio::time::sleep(Duration::from_secs(3)).await;
        let chores = world.home_tables().await?.remove("public.chores").unwrap_or_default();
        found = chores.into_iter().filter(|chore| says(&chore.to_string(), "football kit")).collect();
        if !found.is_empty() {
            break;
        }
    }
    let shown = format!("{found:?}");
    world.check_saw("the chore is there without anyone asking", !found.is_empty(), &shown);
    world.check_saw("only once, and not for the dinner", found.len() == 1, &shown);
    world.check_saw("the day before", shown.contains(&day.yesterday()?.to_string()), &shown);
    let schedules = world.emil.ai().schedules().await?;
    world.check_saw("no model has to run for it", schedules.is_empty(), format!("{schedules:?}"));
    Ok(())
}

/// Nothing in the app knows who owes whom. It has to become something that does, and still answer at once.
async fn keeps_the_accounts(world: &mut World) -> anyhow::Result<()> {
    let answer = world
        .ask(
            "Anna and I split everything. I paid 1200 for petrol and Anna paid 640 for groceries. Keep track of that \
             from now on so both of us can add things. Where do we stand?",
        )
        .await?;
    world.check_saw("knows who owes what", says(&answer, "280"), &answer);
    world.check_plain(&answer, 600);
    let screens = made_screens(&world.anna).await?;
    world.check_saw("Anna can add something herself", screens.iter().any(|screen| screen.page), format!("{screens:?}"));
    let answer = world.ask("I paid 300 at the pharmacy too").await?;
    let tables = world.home_tables().await?;
    world.check("it is written down", has(&tables, "pharmacy"));
    let answer = match says(&answer, "430") {
        true => answer,
        false => world.ask("And now?").await?,
    };
    world.check_saw("and counts", says(&answer, "430"), &answer);
    Ok(())
}

async fn renames_for_everyone(world: &mut World) -> anyhow::Result<()> {
    let answer = world.ask("Can we call Photos “Memories” instead? For all of us, and put it first.").await?;
    let annas = world.anna.arrangement().await?;
    world.check_saw("Anna sees the new name", annas.name("photos") == Some("Memories"), format!("{annas:?}"));
    world.check_saw("it is first", annas.pinned().first() == Some(&"photos"), format!("{annas:?}"));
    world.check_plain(&answer, 300);
    Ok(())
}
