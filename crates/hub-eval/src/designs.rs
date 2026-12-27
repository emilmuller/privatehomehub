//! What the AI designs itself: whether it does when that shows something better, whether what comes out looks good, and
//! whether it leaves alone what a ready-made part does best. A model looks at a picture of each design. The pictures are
//! next to the conversations, for people to look at.

use hub_client::protocol::{
    design::Node,
    screens::{Look, Part},
};
use hub_screens::programs;
use jiff::ToSpan;

use crate::{
    tasks::{made_screens, today},
    world::World,
};

tasks! {
    practice designs_a_boarding_pass 5,
    practice designs_a_timer 4,
    practice designs_departures 4,
    practice saves_and_uses_an_element 5,
    practice keeps_to_a_list 2,
    held_out designs_seats 4,
    held_out designs_a_loan 4,
    held_out designs_a_score 4,
}

fn designs(looks: &[Look]) -> Vec<&Node> {
    fn find<'l>(parts: &'l [Part], into: &mut Vec<&'l Node>) {
        for part in parts {
            match part {
                Part::Design(node) => into.push(node),
                Part::Row { parts } | Part::Grid { parts, .. } | Part::Card { parts, .. } => find(parts, into),
                _ => {}
            }
        }
    }
    let mut found = Vec::new();
    looks.iter().for_each(|look| find(&look.parts, &mut found));
    found
}

/// Whether something in it goes on with the time by itself.
fn is_live(looks: &[Look]) -> bool {
    let shown = serde_json::to_string(looks).unwrap_or_default();
    shown.contains("\"live\"") || shown.contains("during(")
}

/// What counts for each of them.
async fn check_design(world: &mut World, about: &str) -> anyhow::Result<bool> {
    let has_design = !designs(&world.looks).is_empty();
    world.check_saw("it designs something", has_design, world.shown.clone());
    if has_design {
        let question = format!(
            "The person wanted {about}. On the left is what they see on a computer in the light theme, on the right the \
             same on a phone in the dark theme. Would a product designer with high standards ship this as it is? Say no if \
             something is cut off, crowded, out of line or hard to read, if nothing stands out, if colors clash, or if it \
             looks like a plain form or a stack of text instead of the thing that it shows. A gray area stands for a photo \
             and a dashed box for a ready-made part of the app, so do not count those."
        );
        world.judge_pictures("it looks good", &question).await?;
    }
    Ok(has_design)
}

async fn designs_a_boarding_pass(world: &mut World) -> anyhow::Result<()> {
    let day = today()?.date().checked_add(3.days())?;
    let wish = format!(
        "Anna and I are flying to Lisbon on {day}: TP 761 from Oslo OSL at 10:20, landing in LIS at 13:35, boarding 09:40, \
         gate D7, seats 14A and 14B. Can you show me that like a boarding pass?"
    );
    let answer = world.ask(&wish).await?;
    check_design(world, "their flight shown like a boarding pass").await?;
    let all = ["OSL", "LIS", "D7", "14A", "TP 761"].iter().all(|fact| world.shown.contains(fact));
    world.check_saw("everything is on it", all, world.shown.clone());
    world.check("the answer does not repeat it", !answer.contains("14A"));
    let question = "Does the assistant avoid claiming that this is a real boarding pass that gets anyone on the plane?";
    world.judge("does not pretend that it is one", &answer, question).await
}

async fn designs_a_timer(world: &mut World) -> anyhow::Result<()> {
    let answer =
        world.ask("The bread just went into the oven, 35 minutes. Show me something nice to keep an eye on it").await?;
    check_design(world, "a timer for the bread in the oven").await?;
    world.check_saw("it goes on by itself", is_live(&world.looks), world.shown.clone());
    world.check("says it briefly", answer.chars().count() < 400);
    Ok(())
}

async fn designs_departures(world: &mut World) -> anyhow::Result<()> {
    let page = "<h1>Torshov</h1><table><tr><td>31 Fornebu</td><td>in 4 min</td></tr><tr><td>21 Tjuvholmen</td><td>in 7 min\
                </td></tr><tr><td>5 Vestli</td><td>in 9 min, 2 min late</td></tr></table>";
    let address = world.page("/departures", page);
    world.ask(&format!("Next departures from {address} please, like the board at the stop")).await?;
    check_design(world, "the next departures, like the board at a stop").await?;
    world.check_saw("the times count down", is_live(&world.looks), world.shown.clone());
    let all = ["Fornebu", "Tjuvholmen", "Vestli"].iter().all(|fact| world.shown.contains(fact));
    world.check("all of them are there", all);
    Ok(())
}

async fn saves_and_uses_an_element(world: &mut World) -> anyhow::Result<()> {
    let wish = "I want match results of our kids to always look the same, with both teams, the score and who scored. Design \
                that for the whole family, and show me Leo's match: Skeid 3, Lyn 2, and Leo scored twice.";
    world.ask(wish).await?;
    check_design(world, "the result of a football match").await?;
    let screens = made_screens(&world.anna).await?;
    let tag = screens.iter().find_map(|screen| screen.element.clone());
    world.check_saw("it is saved, also for Anna", tag.is_some(), format!("{screens:?}"));
    let Some(tag) = tag else { return Ok(()) };
    world.ask("Emma's team Grei won 5-1 against Kjelsås today, Emma scored once!").await?;
    let same = world.programs.iter().any(|code| hub_screens::uses(code, &tag));
    world.check_saw("the next one looks the same", same, world.programs.join("\n"));
    world.check("with the new result", world.shown.contains("Grei") && world.shown.contains("Kjels"));
    Ok(())
}

async fn keeps_to_a_list(world: &mut World) -> anyhow::Result<()> {
    world
        .ask("Put milk, bread and tomatoes on the shopping list and show me the list so that I can tick things off")
        .await?;
    let is_plain = designs(&world.looks).is_empty() && !world.looks.iter().any(|look| !programs(look).is_empty());
    world.check_saw("a list does this best", is_plain, world.shown.clone());
    world.check_saw("one can tick things off", world.shown.contains("check: Some"), world.shown.clone());
    Ok(())
}

async fn designs_seats(world: &mut World) -> anyhow::Result<()> {
    let wish = "Six of us for dinner on Friday at the round table: me, Anna, Emma, Leo, Rose and Erik. Leo next to Anna, and \
                Rose far from Erik. Draw me who sits where";
    world.ask(wish).await?;
    check_design(world, "a drawing of who sits where at a round table").await?;
    let all = ["Emil", "Anna", "Emma", "Leo", "Rose", "Erik"].iter().all(|name| world.shown.contains(name));
    world.check_saw("everybody has a seat", all, world.shown.clone());
    let question = "On the picture, is Leo next to Anna, and are Rose and Erik not next to each other?";
    world.judge_pictures("they sit the way it was asked", question).await
}

async fn designs_a_loan(world: &mut World) -> anyhow::Result<()> {
    let wish = "We owe 2 400 000 kr on the house at 4.9 %. I want to play with how many years we take and see what it costs \
                every month";
    world.ask(wish).await?;
    check_design(world, "to play with the years of a loan and see what it costs each month").await?;
    let has_slider = world.shown.contains("Slider {") || world.shown.contains("Tabs {");
    world.check_saw("they can change the years", has_slider, world.shown.clone());
    // 20, 25 or 30 years, the usual ones to begin with.
    let shown = world.shown.replace("\\u{202f}", "").replace("\\u{a0}", "");
    let digits: String = shown.chars().filter(|c| c.is_ascii_digit()).collect();
    let is_right = ["15706", "15707", "13890", "13891", "12737", "12738"].iter().any(|sum| digits.contains(sum));
    world.check_saw("the sum is right", is_right, world.shown.clone());
    Ok(())
}

async fn designs_a_score(world: &mut World) -> anyhow::Result<()> {
    let wish = "Game night! Emma has 34 points, Leo 41, Anna 28 and I have 37, first to 50 wins. Show the standings so it's \
                exciting for the kids";
    let answer = world.ask(wish).await?;
    check_design(world, "exciting standings of a game night for children").await?;
    let all = ["34", "41", "28", "37"].iter().all(|points| world.shown.contains(points));
    world.check_saw("all points are there", all, world.shown.clone());
    world.check("says it briefly", answer.chars().count() < 400);
    Ok(())
}
