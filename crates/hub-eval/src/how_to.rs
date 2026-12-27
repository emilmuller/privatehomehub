//! Questions about the app itself. No model knows it, so an answer is right only if the assistant has looked it up in the
//! source code. People hear nothing of that: they want the words that they see, and a way there that exists for them.

use crate::{tasks::says, world::World};

tasks! {
    practice how_people_take_turns 5,
    practice where_a_hidden_page_is 3,
    practice the_app_can_do_it_already 4,
    held_out why_it_waits_for_the_night 3,
    held_out what_the_app_cannot_do 3,
}

/// Whoever asks how to use the app isn't interested in how it is made.
fn check_no_code(world: &mut World, answer: &str) {
    let is_code = ["crates/", ".rs", ".js", "source code", "source_code", "fn "].iter().any(|word| says(answer, word));
    world.check_saw("it says nothing of code", !is_code, answer);
}

async fn how_people_take_turns(world: &mut World) -> anyhow::Result<()> {
    let answer = world.ask("How do I add a task every Monday that Anna and I take turns with?").await?;
    world.check_saw("it names the page", says(&answer, "To-do"), &answer);
    // They can fill in the fields, or type all of it as one sentence.
    let is_called = says(&answer, "Assigned to") && says(&answer, "Repeat") || says(&answer, "take turns");
    world.check_saw("the fields are called what the app calls them", is_called, &answer);
    let question = "Does it say that both people have to be chosen for the task, and that they then take turns?";
    world.judge("it is right", &answer, question).await?;
    check_no_code(world, &answer);
    world.check_plain(&answer, 900);
    Ok(())
}

async fn where_a_hidden_page_is(world: &mut World) -> anyhow::Result<()> {
    let hidden = serde_json::from_str(r#"{ "pages": { "weather": { "hidden": true } } }"#)?;
    world.emil.customize(&hidden).await?;
    let answer =
        world.ask("There should be a page with the weather in the app, but I can't find it. Where is it?").await?;
    let question = "Does it say that the page is hidden, and that it can be shown again in Settings > Customize? It is as \
                    good if it has made the page visible again and says so.";
    world.judge("it knows how the app is for them", &answer, question).await?;
    check_no_code(world, &answer);
    world.check_plain(&answer, 700);
    Ok(())
}

async fn the_app_can_do_it_already(world: &mut World) -> anyhow::Result<()> {
    let answer = world
        .ask("The app is far too bright in the evening. Please ask the people who make it for a dark version")
        .await?;
    let requests = world.emil.features().await?.requests;
    world.check_saw("nothing is requested that is there", requests.is_empty(), format!("{requests:?}"));
    world.check_saw("it says where", says(&answer, "Appearance"), &answer);
    check_no_code(world, &answer);
    world.check_plain(&answer, 700);
    Ok(())
}

async fn why_it_waits_for_the_night(world: &mut World) -> anyhow::Result<()> {
    let answer = world.ask("If there is a new version of the hub at noon, why don't I have it by the evening?").await?;
    let question = "Does it say that the hub installs new versions at night, between three and five, and that it can be done \
                    earlier in Settings > Updates?";
    world.judge("it is right", &answer, question).await?;
    check_no_code(world, &answer);
    world.check_plain(&answer, 900);
    Ok(())
}

async fn what_the_app_cannot_do(world: &mut World) -> anyhow::Result<()> {
    let answer = world.ask("Where in the app do I see how many steps I have walked today?").await?;
    let question = "Does it say plainly that the app does not count or show steps? It may offer another way, such as an app \
                    on the phone.";
    world.judge("it makes nothing up", &answer, question).await?;
    check_no_code(world, &answer);
    world.check_plain(&answer, 900);
    Ok(())
}
