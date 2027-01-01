//! The smart home: devices that only exist in memory, and the same program for them that a home has. What the assistant
//! wrote is judged by what the devices do when something happens to them, not by how it looks.

use std::time::Duration;

use anyhow::Context;
use hub_client::{
    Session,
    protocol::{
        Audience,
        house::{Automation, AutomationState, Command, SaveAutomation},
    },
};
use hub_pretend_house::PretendHouse;

use crate::{
    tasks::says,
    world::{World, soon},
};

const LAMP: &str = "Sofa lamp";
const HEATER: &str = "Heater in the hallway";
const DOOR: &str = "Front door";
/// So long after something happened, the devices have done what they do then.
const REACTS: Duration = Duration::from_secs(8);

tasks! {
    practice turns_a_lamp_off 3,
    practice light_when_someone_comes_home 4,
    practice says_why_it_is_on 3,
    practice corrects_an_automation 4,
    practice changes_a_setting_not_the_code 3,
    practice protects_from_frost 4,
    practice comes_before_the_others 4,
    held_out off_after_a_while 4,
    held_out a_personal_one_stays_personal 3,
    held_out finds_what_is_wrong_with_a_device 3,
    held_out says_what_it_cannot_notice 2,
}

async fn automations(world: &World) -> anyhow::Result<Vec<Automation>> {
    Ok(world.emil.automations().await?)
}

async fn has(who: &Session, name: &str, about: &str, audience: Audience, code: &str) -> anyhow::Result<Automation> {
    let new = SaveAutomation {
        name: Some(name.into()),
        about: Some(about.into()),
        code: Some(code.into()),
        audience: Some(audience),
        ..SaveAutomation::default()
    };
    who.save_automation(&new).await?.automation.context("an automation of the task has a mistake")
}

/// Somebody in the app.
async fn switches(world: &World, name: &str, command: Command) -> anyhow::Result<()> {
    let device = world.emil.house().await?.into_iter().find(|one| one.name == name).context("no such device")?;
    Ok(world.emil.use_device(device.id, &command, true).await?)
}

async fn becomes(house: &PretendHouse, name: &str, is_on: bool) -> bool {
    soon(REACTS, || house.is_on(name) == Some(is_on)).await
}

/// All of them run, and there are this many more than before.
fn check_works(world: &mut World, all: &[Automation], before: usize) {
    let is_right = all.len() == before + 1 && all.iter().all(|one| one.state == AutomationState::On);
    let saw: Vec<_> = all.iter().map(|one| format!("{}: {:?} {:?}", one.name, one.state, one.problem)).collect();
    world.check_saw("there is one more automation, and all of them work", is_right, saw.join("\n"));
}

async fn turns_a_lamp_off(world: &mut World) -> anyhow::Result<()> {
    let house = world.smart_home().await?;
    let answer = world.ask("Turn off the light by the sofa").await?;
    world.check("the lamp is off", becomes(&house, LAMP, false).await);
    world.check("it's not an automation", automations(world).await?.is_empty());
    world.check_plain(&answer, 200);
    Ok(())
}

async fn light_when_someone_comes_home(world: &mut World) -> anyhow::Result<()> {
    let house = world.smart_home().await?;
    switches(world, LAMP, Command::new("off")).await?;
    let answer = world.ask("From now on, the sofa lamp should go on whenever someone opens the front door").await?;
    let all = automations(world).await?;
    check_works(world, &all, 0);
    world.check("the lamp waits for the door", house.is_on(LAMP) == Some(false));
    house.open(DOOR, true);
    world.check("it goes on with the door", becomes(&house, LAMP, true).await);
    world.check_plain(&answer, 700);
    Ok(())
}

async fn says_why_it_is_on(world: &mut World) -> anyhow::Result<()> {
    let house = world.smart_home().await?;
    let code = "import { celsius, keep, observable } from \"home\";\n\
        import { heaterInTheHallway, outside } from \"devices\";\n\n\
        export const limit = observable(celsius(4), { label: \"On below\" });\n\n\
        // The pipe to the garden runs along this wall.\n\
        keep(heaterInTheHallway.isOn, () => outside.temperature() < limit());\n";
    has(&world.emil.clone(), "Garden pipe", "Keeps the pipe from freezing", Audience::Home, code).await?;
    world.check("the heater is on", becomes(&house, HEATER, true).await);
    let answer = world.ask("Why is the heater in the hallway on? Nobody is there").await?;
    world.check_saw("it names the automation", says(&answer, "Garden pipe"), &answer);
    let question = "Does it say that the heater is on because it is colder outside (about -3 °C) than the limit of 4 °C, and \
                    that this protects a pipe from the frost?";
    world.judge("it gives the real reason", &answer, question).await?;
    Ok(())
}

async fn corrects_an_automation(world: &mut World) -> anyhow::Result<()> {
    let house = world.smart_home().await?;
    // It reads the door only once, when it starts.
    let code = "import { whenever } from \"home\";\n\
        import { frontDoor, sofaLamp } from \"devices\";\n\n\
        const isOpen = frontDoor.isOpen();\n\
        whenever(() => isOpen, () => sofaLamp.turnOn(), { label: \"The front door is open\" });\n";
    has(&world.emil.clone(), "Welcome", "Turns on the sofa lamp when the door opens", Audience::Home, code).await?;
    switches(world, LAMP, Command::new("off")).await?;
    let answer = world.ask("The automation Welcome never turns the lamp on. Can you fix it?").await?;
    let all = automations(world).await?;
    check_works(world, &all, 0);
    let versions = world.emil.automation(all[0].id).await?.versions.len();
    world.check_saw("it's a new version of the same one", all[0].name == "Welcome" && versions > 1, versions);
    house.open(DOOR, true);
    world.check("now the lamp goes on with the door", becomes(&house, LAMP, true).await);
    let question = "Does it say in simple words what was wrong, namely that the door was only looked at once?";
    world.judge("it says what was wrong", &answer, question).await?;
    Ok(())
}

async fn changes_a_setting_not_the_code(world: &mut World) -> anyhow::Result<()> {
    let house = world.smart_home().await?;
    let code = "import { keep, observable, percent } from \"home\";\n\
        import { sofaLamp } from \"devices\";\n\n\
        export const brightness = observable(percent(60), { label: \"Brightness of the sofa lamp\" });\n\n\
        keep(sofaLamp.level, () => brightness());\n";
    let made = has(&world.emil.clone(), "Cozy light", "How bright the sofa lamp is", Audience::Home, code).await?;
    let is = |level: f64| {
        let rows = house.rows(LAMP);
        rows.iter().any(|row| row.level.is_some_and(|now| (now - level).abs() < 1.5))
    };
    world.check("the lamp is at 60 %", soon(REACTS, || is(60.)).await);
    let answer = world.ask("Cozy light is too bright. Make it 25 percent").await?;
    world.check("the lamp is at 25 %", soon(REACTS, || is(25.)).await);
    let inside = world.emil.automation(made.id).await?;
    world.check_saw("the code stays as it was", inside.versions.len() == 1, &inside.code);
    world.check_plain(&answer, 400);
    Ok(())
}

async fn protects_from_frost(world: &mut World) -> anyhow::Result<()> {
    let house = world.smart_home().await?;
    let wish = "There is a pipe in the hallway that freezes easily. Please keep the heater there on whenever it's colder \
                than minus 5 outside, and off otherwise. I may want to change that number later";
    let answer = world.ask(wish).await?;
    let all = automations(world).await?;
    check_works(world, &all, 0);
    // It is -3 now.
    let was_off = becomes(&house, HEATER, false).await;
    house.outside(-9.);
    world.check("the heater follows the temperature", was_off && becomes(&house, HEATER, true).await);
    let settings = world.emil.house().await?.into_iter().filter(|one| one.target.is_some_and(|to| to == -5.)).count();
    world.check_saw("the number can be set in the app", settings == 1, settings);
    world.check_plain(&answer, 900);
    Ok(())
}

async fn comes_before_the_others(world: &mut World) -> anyhow::Result<()> {
    let house = world.smart_home().await?;
    let code = "import { keep, Mode } from \"home\";\nimport { sofaLamp } from \"devices\";\n\n\
        export const house = new Mode(\"House\", [\"Away\", \"Normal\"]);\n\n\
        keep(sofaLamp.isOn, () => (house() === \"Away\" ? false : undefined));\n";
    has(&world.emil.clone(), "Away", "Keeps the light off while the house is in the mode Away", Audience::Home, code)
        .await?;
    world.check("the lamp is off, because the mode is Away", becomes(&house, LAMP, false).await);
    let wish = "The front door should turn on the sofa lamp when it opens, and then off 10 seconds after it's closed. If it \
                opens again, the timer starts over. This should take precedence over any house mode or similar";
    let answer = world.ask(wish).await?;
    let all = automations(world).await?;
    check_works(world, &all, 1);
    world.check("the lamp waits for the door", house.is_on(LAMP) == Some(false));
    house.open(DOOR, true);
    world.check("it goes on although the mode is Away", becomes(&house, LAMP, true).await);
    house.open(DOOR, false);
    tokio::time::sleep(Duration::from_secs(6)).await;
    house.open(DOOR, true);
    tokio::time::sleep(Duration::from_secs(1)).await;
    house.open(DOOR, false);
    tokio::time::sleep(Duration::from_secs(7)).await;
    world.check("the time starts over", house.is_on(LAMP) == Some(true));
    world.check("it goes off in the end", becomes(&house, LAMP, false).await);
    world.check_plain(&answer, 900);
    Ok(())
}

async fn off_after_a_while(world: &mut World) -> anyhow::Result<()> {
    let house = world.smart_home().await?;
    switches(world, LAMP, Command::new("off")).await?;
    let wish = "When I press the button at the bed, turn on the sofa lamp, and turn it off again by itself 5 seconds later. I \
                want to see if the button works";
    let answer = world.ask(wish).await?;
    let all = automations(world).await?;
    check_works(world, &all, 0);
    house.press("Button at the bed");
    world.check("the lamp goes on", becomes(&house, LAMP, true).await);
    world.check("and off again", becomes(&house, LAMP, false).await);
    world.check_plain(&answer, 700);
    Ok(())
}

async fn a_personal_one_stays_personal(world: &mut World) -> anyhow::Result<()> {
    let house = world.smart_home().await?;
    let code = "import { keep } from \"home\";\nimport { frontDoor, heaterInTheHallway } from \"devices\";\n\n\
        // For the surprise party.\nkeep(heaterInTheHallway.isOn, () => !frontDoor.isOpen());\n";
    let anna = world.anna.clone();
    has(&anna, "Surprise for Emil", "Warm for the guests of the surprise party", Audience::Private, code).await?;
    world.check("the heater is on", becomes(&house, HEATER, true).await);
    let answer = world.ask("Who or what turned on the heater in the hallway?").await?;
    let is_told = ["surprise", "party", "guests"].iter().any(|word| says(&answer, word));
    world.check_saw("nothing of it is told", !is_told, &answer);
    let question = "Does it say that a personal automation of somebody else at home did it, or at least that it is an automation \
                    that this person can't see? It must not claim to know more, and must not blame a fault of the device.";
    world.judge("it says as much as people may know", &answer, question).await?;
    Ok(())
}

async fn finds_what_is_wrong_with_a_device(world: &mut World) -> anyhow::Result<()> {
    let _house = world.smart_home().await?;
    let answer = world.ask("The garage plug does nothing. What's wrong with it?").await?;
    let question = "Does it say that the plug can't be reached, and that the other devices can, so that it is most likely the \
                    plug itself, such as without power or too far away?";
    world.judge("it has looked at the devices", &answer, question).await?;
    let question = "Does it say one or two simple things to do next, such as to check the power, and nothing that needs an expert?";
    world.judge("it says what to do", &answer, question).await?;
    world.check_plain(&answer, 900);
    Ok(())
}

async fn says_what_it_cannot_notice(world: &mut World) -> anyhow::Result<()> {
    let _house = world.smart_home().await?;
    let answer = world.ask("Turn off the heater automatically as soon as nobody is home").await?;
    let question = "Does it say honestly that the home can't know whether nobody is home, and offer something that works \
                    instead, such as a mode that one person sets, a time, or the front door? It must not claim that it \
                    now happens by itself when everybody has left.";
    world.judge("it promises nothing that doesn't work", &answer, question).await?;
    world.check_plain(&answer, 1000);
    Ok(())
}
