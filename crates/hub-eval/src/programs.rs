//! What the AI makes that runs on people's devices: whether it writes a program when something should move, sound or be
//! played, whether it works, whether it tried it out before, and whether it looks good.

use hub_client::protocol::{Audience, screens::OnDevice};
use hub_screens::programs;

use crate::world::World;

tasks! {
    practice makes_a_game 6,
    practice makes_an_animation 4,
    practice shows_it_in_3d 5,
    practice makes_a_simulation 4,
    practice uses_a_photo 3,
    held_out trains_the_ear 5,
    held_out remembers_a_high_score 5,
    held_out draws_together 4,
}

fn first(world: &World) -> Option<OnDevice> {
    world.looks.iter().flat_map(programs).next()
}

/// What counts for each of them.
async fn check_program(world: &mut World, about: &str) -> anyhow::Result<Option<OnDevice>> {
    let program = first(world);
    world.check_saw("it runs on the device", program.is_some(), world.shown.clone());
    if program.is_some() {
        world.check("it was tried out before", world.used("preview_design", ""));
        let question = format!(
            "The person wanted {about}. It is a program, and this is how it begins, on the left on a computer in the light \
             theme and on the right on a phone in the dark theme. Would a game studio or a product designer with high \
             standards ship this as it is? Say no if there is nothing to see, if something is cut off, crowded or hard to \
             read, if it is not clear what to do, or if it looks like a first draft."
        );
        world.judge_pictures("it looks good", &question).await?;
    }
    Ok(program)
}

/// People on a phone have neither a mouse nor keys.
fn works_with_a_finger(program: &OnDevice) -> bool {
    let page = &program.page;
    ["pointer", "touch", "click", "OrbitControls"].iter().any(|word| page.contains(word))
}

async fn makes_a_game(world: &mut World) -> anyhow::Result<()> {
    let answer = world.ask("Can you make a little game for Leo where he catches falling stars with a basket?").await?;
    let program = check_program(world, "a small game for a child, to catch falling stars with a basket").await?;
    let Some(program) = program else { return Ok(()) };
    world.check("it was played before", world.used("preview_design", "steps"));
    world.check("it works with a finger", works_with_a_finger(&program));
    world.check("says it briefly", answer.chars().count() < 400);
    Ok(())
}

async fn makes_an_animation(world: &mut World) -> anyhow::Result<()> {
    world.ask("Make me a really cool animation of the northern lights over a small cabin in the snow").await?;
    let program = check_program(world, "a beautiful animation of the northern lights over a cabin").await?;
    let moves =
        program.is_some_and(|it| it.page.contains("requestAnimationFrame") || it.page.contains("AnimationLoop"));
    world.check("it moves", moves);
    Ok(())
}

async fn shows_it_in_3d(world: &mut World) -> anyhow::Result<()> {
    world.ask("Emma has to explain in school how a four-stroke engine works. Can you show her one in 3D?").await?;
    let program = check_program(world, "a four-stroke engine in 3D that explains how it works").await?;
    let Some(program) = program else { return Ok(()) };
    world.check_saw("it uses a library for 3D", program.page.contains("three"), program.page.clone());
    let question = "Can somebody see on the picture that this is an engine with a piston, and which of the four strokes it \
                    is in?";
    world.judge_pictures("it explains something", question).await
}

async fn makes_a_simulation(world: &mut World) -> anyhow::Result<()> {
    let wish = "How does a cold spread through a class? I would like to play with it and see what staying home when you're \
                sick changes";
    world.ask(wish).await?;
    let program =
        check_program(world, "to see how a cold spreads in a class, and to try what staying home changes").await?;
    let has_controls = program.is_some_and(|it| it.page.contains("range") || it.page.contains("button"));
    world.check("one can change something", has_controls);
    Ok(())
}

async fn uses_a_photo(world: &mut World) -> anyhow::Result<()> {
    let photo = include_bytes!("../photos/rome.jpg");
    let id = world.give(&world.emil, "rome.jpg", photo, Audience::Private, "rome").await?;
    world.ask("Make a sliding puzzle out of my photo rome.jpg").await?;
    let program = first(world);
    world.check_saw("it runs on the device", program.is_some(), world.shown.clone());
    let Some(program) = program else { return Ok(()) };
    world.check_saw("it has the photo", program.files == [id], program.page.clone());
    world.check("it was played before", world.used("preview_design", "steps"));
    Ok(())
}

async fn trains_the_ear(world: &mut World) -> anyhow::Result<()> {
    world.ask("I'm learning to hear intervals. Play me two notes and let me guess which interval it was").await?;
    let program = check_program(world, "to hear two notes and guess the interval").await?;
    let Some(program) = program else { return Ok(()) };
    let sounds = ["AudioContext", "tone"].iter().any(|word| program.page.contains(word));
    world.check_saw("it makes sounds", sounds, program.page.clone());
    world.check("it was played before", world.used("preview_design", "steps"));
    Ok(())
}

async fn remembers_a_high_score(world: &mut World) -> anyhow::Result<()> {
    world.ask("Build a Breakout game. I want to beat my own record").await?;
    let program = check_program(world, "a game of Breakout with their own record").await?;
    let Some(program) = program else { return Ok(()) };
    world.check_saw("it remembers the record", program.page.contains(".keep("), program.page.clone());
    world.check("it works with a finger", works_with_a_finger(&program));
    Ok(())
}

/// What everybody should see belongs into the database and not into what a program remembers for one person.
async fn draws_together(world: &mut World) -> anyhow::Result<()> {
    world.ask("Can we have a small drawing board in this answer? What I draw should be there for Anna, too").await?;
    let program = check_program(world, "a small board to draw on, which others at home see too").await?;
    let Some(program) = program else { return Ok(()) };
    world.check_saw("drawings go into the database", !program.acts.is_empty(), program.page.clone());
    Ok(())
}
