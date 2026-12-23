//! One long chat with the AI, and whether the hub puts what people say where it belongs.
//!
//! Every line has the topic a person would say it is about. Where something lands cannot be seen by anybody but the AI,
//! which then either lacks what it needs or reads what has nothing to do with it.

use std::collections::HashMap;

use hub_client::protocol::ai::{Content, NewMessage};
use uuid::Uuid;

use crate::world::{TIME_ZONE, World};

tasks! {
    practice topics_of_an_evening 10,
    practice topics_go_back 9,
    practice topics_in_short 9,
    held_out topics_of_a_weekend 10,
    held_out topics_in_norwegian 9,
    held_out topics_that_are_close 8,
}

/// Says everything after each other and checks after each line where it went.
async fn talk(world: &mut World, lines: &[(&str, &str)]) -> anyhow::Result<()> {
    let mut topics: HashMap<&str, Uuid> = HashMap::new();
    for (topic, words) in lines {
        let content = vec![Content::Text { text: (*words).into() }];
        let message = NewMessage { content, time_zone: Some(TIME_ZONE.into()), ..NewMessage::default() };
        let went = world.emil.ai().say_anywhere(&message).await?.conversation.id;
        let known = topics.iter().find(|(_, id)| **id == went).map(|(name, _)| *name);
        let is_right = match topics.get(topic) {
            Some(id) => *id == went,
            None => known.is_none(),
        };
        let saw = known.map_or_else(|| "something new".to_owned(), |name| format!("the {name}"));
        world.check_saw(&format!("“{words}” is about the {topic}"), is_right, saw);
        // One mistake should not count again with every line that follows it.
        if known.is_none() {
            topics.insert(topic, went);
        }
        world.finish(went).await?;
    }
    Ok(())
}

async fn topics_of_an_evening(world: &mut World) -> anyhow::Result<()> {
    let lines = [
        ("dinner", "Suggest a quick dinner with salmon, in one sentence."),
        ("dinner", "Emma doesn't like fish"),
        ("dinner", "Good, how long does that take?"),
        ("homework", "How do you explain to a nine-year-old what a fraction is? Two sentences."),
        ("homework", "With pizza instead?"),
        ("bike", "What's a fair price for a used kid's bike, 20 inch? Just a rough number."),
        ("bike", "And for a new one?"),
        ("dinner", "Can I make that dinner without cream too?"),
        ("film", "One film for the whole family tonight, please"),
        ("film", "We've seen that one"),
    ];
    talk(world, &lines).await
}

async fn topics_go_back(world: &mut World) -> anyhow::Result<()> {
    let lines = [
        ("trip", "We're thinking about Copenhagen in May. Is that a good time? One sentence."),
        ("washing machine", "The washing machine says E18, what could that be? Briefly."),
        ("washing machine", "I cleaned the filter, still the same"),
        ("trip", "Back to Copenhagen: how many days do we need?"),
        ("present", "What could I give my mother for her 70th? Three ideas, no more."),
        ("washing machine", "It works again!"),
        ("present", "She has enough jewellery, so not that"),
        ("trip", "Is there something for the kids there besides Tivoli?"),
        ("trip", "How far is it from the central station?"),
    ];
    talk(world, &lines).await
}

async fn topics_in_short(world: &mut World) -> anyhow::Result<()> {
    let lines = [
        ("conversion", "How many ml is 1 cup?"),
        ("conversion", "and 3/4?"),
        ("capital", "What's the capital of Australia?"),
        ("capital", "really? not Sydney?"),
        ("capital", "ok thanks"),
        ("plant", "Why does my basil get yellow leaves? One sentence."),
        ("plant", "it stands in the kitchen window"),
        ("word", "What does “ephemeral” mean?"),
        ("word", "use it in a sentence"),
    ];
    talk(world, &lines).await
}

async fn topics_of_a_weekend(world: &mut World) -> anyhow::Result<()> {
    let lines = [
        ("party", "We're eleven for Saturday's party. How much lasagne do I need? Just a number and why."),
        ("party", "Two of them are vegetarians"),
        ("car", "When should you change to summer tyres? One sentence."),
        ("party", "What should we drink with the lasagne?"),
        ("sleep", "Leo wakes up at five every morning. What can we try? Two ideas."),
        ("sleep", "He's four"),
        ("car", "Can I keep the winter tyres on the balcony?"),
        ("sleep", "We tried a later bedtime already, that made it worse"),
        ("maths", "What is 17 percent of 2340?"),
        ("party", "Make it thirteen people, Jonas and Ida are coming as well"),
    ];
    talk(world, &lines).await
}

async fn topics_in_norwegian(world: &mut World) -> anyhow::Result<()> {
    let lines = [
        ("skitur", "Hvor lange ski trenger en på 178 cm? Kort svar."),
        ("skitur", "Og til en på 120?"),
        ("vaffel", "Gi meg en enkel vaffeloppskrift, bare ingrediensene"),
        ("vaffel", "Vi har ikke kefir"),
        ("skitur", "Hvilken smøring på skiene når det er minus fire?"),
        ("bursdag", "Hva koster det omtrent å leie et selskapslokale en ettermiddag? Bare et anslag."),
        ("bursdag", "Det er til tjue barn"),
        ("vaffel", "Hvor mange vafler blir det av den oppskriften?"),
        ("vaffel", "Takk!"),
    ];
    talk(world, &lines).await
}

/// About the same things, but not the same matter.
async fn topics_that_are_close(world: &mut World) -> anyhow::Result<()> {
    let lines = [
        ("Emma's birthday", "Emma turns ten in March. Two ideas for the party, please."),
        ("Emma's birthday", "Outdoors is too cold then"),
        ("speech", "Help me with the first sentence of a speech for my father's 80th birthday"),
        ("speech", "A bit warmer, he's not a formal man"),
        ("Emma's birthday", "How many kids can we invite for Emma without losing our minds?"),
        ("cake", "At what temperature do you bake a sponge cake?"),
        ("cake", "With a fan oven?"),
        ("speech", "And how long should the whole speech be?"),
    ];
    talk(world, &lines).await
}
