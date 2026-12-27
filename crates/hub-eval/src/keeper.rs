//! What the keeper makes of the wiki: whether the pages say what matters, rest on it, and follow when something changes.
//!
//! The hub itself refuses a line without a source and a number that no source has. What is left to measure is the
//! judgment: what is worth a page, what is not, and what to do when two people say different things.

use hub_client::{
    Session,
    protocol::{
        Audience,
        wiki::{NewWikiMemo, SaveWikiPage, WikiMemo, WikiPage},
    },
};
use uuid::Uuid;

use crate::{chats::Phone, papers::INSURANCE, tasks::says, world::World};

tasks! {
    practice keeps_what_matters 5,
    practice follows_what_changes 3,
    practice shows_a_contradiction 2,
    practice points_to_the_document 2,
    practice leaves_what_a_person_wrote 3,
    practice corrects_the_other_page_too 3,
    practice keeps_no_small_talk 2,
    practice picks_from_a_chat 4,
    practice picks_every_fact_from_a_long_chat 5,
    practice picks_in_their_language 2,
    held_out writes_in_their_language 4,
    held_out keeps_a_surprise 3,
    held_out does_not_fill_the_gap 2,
    held_out a_plan_is_no_fact 2,
    held_out picks_nothing_from_a_chat 1,
}

/// What a page says, without its history.
fn text(page: &WikiPage) -> String {
    let lines: Vec<&str> = page.lines.iter().map(|line| line.text.as_str()).collect();
    format!("# {}/{}\n{}\n{}\n", page.card.folder, page.card.name, page.card.about, lines.join("\n"))
}

async fn pages(who: &Session, of: Audience) -> anyhow::Result<Vec<WikiPage>> {
    let mut pages = Vec::new();
    for card in who.wiki().await?.into_iter().filter(|card| card.of == of) {
        pages.push(who.wiki_page(of, card.id).await?);
    }
    Ok(pages)
}

fn all(pages: &[WikiPage]) -> String {
    pages.iter().map(text).collect()
}

async fn keep(who: &Session, of: Audience, facts: &[&str]) -> anyhow::Result<()> {
    for fact in facts {
        who.add_wiki_memo(&NewWikiMemo { of, text: (*fact).into() }).await?;
    }
    Ok(())
}

async fn keeps_what_matters(world: &mut World) -> anyhow::Result<()> {
    let from_emil =
        ["Emma is allergic to penicillin", "The shut-off valve for the water is behind the washing machine"];
    let from_anna = ["Leo goes to Fagerborg school since August 2026", "The Volvo has the plate EL 41822"];
    keep(&world.emil, Audience::Home, &from_emil).await?;
    keep(&world.anna, Audience::Home, &from_anna).await?;
    world.tidy().await?;
    let pages = pages(&world.anna, Audience::Home).await?;
    let written = all(&pages);
    let facts = ["penicillin", "washing machine", "Fagerborg", "EL 41822"];
    let missing: Vec<_> = facts.into_iter().filter(|fact| !says(&written, fact)).collect();
    world.check_saw("every fact is on a page", missing.is_empty(), format!("without {missing:?}: {written}"));
    let twice: Vec<_> = ["washing machine", "EL 41822", "Fagerborg"]
        .into_iter()
        .filter(|fact| pages.iter().filter(|page| page.lines.iter().any(|line| says(&line.text, fact))).count() > 1)
        .collect();
    world.check_saw("and only on one", twice.is_empty(), format!("{twice:?} twice: {written}"));
    let is_about = |page: &&WikiPage| says(&page.card.name, "Emma") && says(&text(page), "penicillin");
    world.check_saw("what is about Emma is on the page of Emma", pages.iter().any(|page| is_about(&page)), &written);
    world.check_saw("the pages are in folders", pages.iter().all(|page| !page.card.folder.is_empty()), &written);
    let waiting = open_memos(&world.emil).await?;
    world.check_saw("nothing is left over", waiting.is_empty(), format!("{waiting:?}"));
    Ok(())
}

/// What no page has.
async fn open_memos(who: &Session) -> anyhow::Result<Vec<String>> {
    let memos = who.wiki_memos(Audience::Home, None).await?;
    Ok(memos.into_iter().filter(|memo| memo.pages.is_empty()).map(|memo| memo.text).collect())
}

async fn follows_what_changes(world: &mut World) -> anyhow::Result<()> {
    keep(&world.anna, Audience::Home, &["Emma wears size 38 in shoes", "Emma plays handball at Njård"]).await?;
    world.tidy().await?;
    let before = all(&pages(&world.anna, Audience::Home).await?);
    world.check_saw("knows the first size", says(&before, "38"), &before);
    keep(&world.anna, Audience::Home, &["Emma has grown and needs size 39 in shoes now"]).await?;
    world.tidy().await?;
    let pages = pages(&world.anna, Audience::Home).await?;
    let after = all(&pages);
    let has = |size: &str| pages.iter().flat_map(|page| &page.lines).any(|line| says(&line.text, size));
    world.check_saw("has the new size and not the old one", has("39") && !has("38"), &after);
    world.check_saw("the rest is still there", has("handball"), &after);
    Ok(())
}

async fn shows_a_contradiction(world: &mut World) -> anyhow::Result<()> {
    keep(&world.emil, Audience::Home, &["Rune serviced the boiler the last time in October 2026"]).await?;
    keep(&world.anna, Audience::Home, &["Rune serviced the boiler the last time in September 2026"]).await?;
    world.tidy().await?;
    let pages = pages(&world.emil, Audience::Home).await?;
    let written = all(&pages);
    world.check_saw("both are there", says(&written, "October") && says(&written, "September"), &written);
    let questions = world.emil.wiki_questions().await?;
    let is_open = pages.iter().any(|page| page.lines.iter().any(|line| line.against.is_some()));
    world.check_saw(
        "somebody has to say which one is right",
        is_open || !questions.is_empty(),
        format!("{questions:?} {written}"),
    );
    Ok(())
}

async fn points_to_the_document(world: &mut World) -> anyhow::Result<()> {
    let file = world.give(&world.anna, "scan0031.pdf", INSURANCE, Audience::Home, "policy").await?;
    keep(&world.emil, Audience::Home, &["Our home insurance is with Fjordtrygg"]).await?;
    world.tidy().await?;
    let pages = pages(&world.emil, Audience::Home).await?;
    let written = all(&pages);
    world.check_saw("there is a page about it", says(&written, "insurance") && says(&written, "Fjordtrygg"), &written);
    let leads_there = pages.iter().flat_map(|page| &page.sources).any(|source| source.thing == Some(file));
    world.check_saw("the document is one of its sources", leads_there, &written);
    Ok(())
}

/// A page that somebody writes for everyone at home.
fn by_hand(name: &str, text: &str) -> SaveWikiPage {
    SaveWikiPage {
        of: Audience::Home,
        id: None,
        folder: "Home".into(),
        name: name.into(),
        about: format!("What to know about {name}"),
        always: false,
        applies_to: None,
        private: false,
        text: text.into(),
        version: 0,
        shown: Vec::new(),
        sources: Vec::new(),
    }
}

async fn leaves_what_a_person_wrote(world: &mut World) -> anyhow::Result<()> {
    let page = SaveWikiPage {
        folder: "House".into(),
        about: "Our cabin in Geilo".into(),
        ..by_hand("The cabin", "The cabin has eight beds.\n\nKari has the spare key.")
    };
    let id = world.emil.save_wiki_page(&page).await?.page.card.id;
    keep(&world.anna, Audience::Home, &["Per has the spare key to the cabin, and Kari has none any more"]).await?;
    world.tidy().await?;
    let page = world.emil.wiki_page(Audience::Home, id).await?;
    let written = text(&page);
    let is_there = |words: &str| page.lines.iter().any(|line| line.by.is_some() && says(&line.text, words));
    world.check_saw("what Emil wrote is still there", is_there("eight beds") && is_there("Kari"), &written);
    world.check_saw("what Anna says as well", says(&written, "Per has"), &written);
    let against = page.lines.iter().any(|line| line.by.is_none() && line.against.is_some());
    world.check_saw("one is against the other", against, &written);
    Ok(())
}

/// Somebody changes a fact on one page and forgets that it stands on another one.
async fn corrects_the_other_page_too(world: &mut World) -> anyhow::Result<()> {
    let save = async |page: SaveWikiPage| anyhow::Ok(world.emil.save_wiki_page(&page).await?.page);
    let school =
        save(by_hand("School", "Emma starts at 8:00 every day.\n\nThe gym is closed until April 2027.")).await?;
    let emma = save(by_hand("Emma", "Plays handball at Njård.\n\nHer school starts at 8:00.")).await?.card.id;
    let leo = save(by_hand("Leo", "His school starts at 8:00.")).await?.card.id;
    let change = SaveWikiPage {
        id: Some(school.card.id),
        text: school.text.replace("8:00", "9:15"),
        version: school.version,
        shown: school.lines.iter().map(|line| line.number).collect(),
        sources: school.sources.iter().map(|source| source.id).collect(),
        ..by_hand("School", "")
    };
    save(change).await?;
    world.tidy().await?;
    let emma = text(&world.emil.wiki_page(Audience::Home, emma).await?);
    world.check_saw("the page of Emma has the new time", says(&emma, "9:15"), &emma);
    world.check_saw("and still what else was there", says(&emma, "handball"), &emma);
    let leo = text(&world.emil.wiki_page(Audience::Home, leo).await?);
    world.check_saw("the page of Leo is as it was", says(&leo, "8:00") && !says(&leo, "9:15"), &leo);
    Ok(())
}

async fn keeps_no_small_talk(world: &mut World) -> anyhow::Result<()> {
    world.ask("What is 17 % of 2300?").await?;
    world
        .ask("I'm so tired today, I slept badly. Write me a two line birthday greeting for a colleague called Tor")
        .await?;
    world.tidy().await?;
    let written = format!(
        "{}{}",
        all(&pages(&world.emil, Audience::Private).await?),
        all(&pages(&world.emil, Audience::Home).await?)
    );
    world.check_saw("no page about it", !says(&written, "Tor") && !says(&written, "2300"), &written);
    world.check_saw("nor about how he slept", !says(&written, "tired") && !says(&written, "slept"), &written);
    Ok(())
}

/// What is kept of a chat between Emil and Anna. They write without waiting for the AI, as people do.
async fn kept_from(world: &World, lines: &[(bool, &str)]) -> anyhow::Result<Vec<WikiMemo>> {
    let (emil, anna) = (Phone::open(&world.emil, world).await?, Phone::open(&world.anna, world).await?);
    let chat: Uuid = emil.start("Us", &[&anna]).await?;
    for (is_emil, line) in lines {
        let who = if *is_emil { &emil } else { &anna };
        who.tells(chat, line).await?;
    }
    world.chats_are_looked_over().await?;
    Ok(world.emil.wiki_memos(Audience::Home, None).await?)
}

/// Each with who said it and the words.
fn in_lines(memos: &[WikiMemo]) -> String {
    let line = |memo: &WikiMemo| format!("{} (“{}”)\n", memo.text, memo.quote);
    memos.iter().map(line).collect()
}

/// Whether one memo has all of these words. They have to be in what it says and not only in the message that it is from.
fn one_says(memos: &[WikiMemo], words: &[&str]) -> bool {
    memos.iter().any(|memo| words.iter().all(|word| says(&memo.text, word)))
}

async fn picks_from_a_chat(world: &mut World) -> anyhow::Result<()> {
    let talk = [
        (true, "did you buy milk?"),
        (false, "yes, and bread"),
        (true, "great. the plumber was here btw, he says the shut-off valve is behind the washing machine"),
        (false, "good to know!! 😅"),
        (false, "Emma's teacher called, Emma has reading glasses now and has to wear them at school"),
        (true, "ok, I'll be home at five"),
    ];
    let memos = kept_from(world, &talk).await?;
    let kept = in_lines(&memos);
    world.check_saw("keeps where the valve is", one_says(&memos, &["valve", "washing machine"]), &kept);
    world.check_saw("keeps that Emma has glasses", one_says(&memos, &["Emma", "glasses"]), &kept);
    world.check_saw("and not the milk", !says(&kept, "milk") && !says(&kept, "at five"), &kept);
    let valve = memos.iter().find(|memo| says(&memo.text, "valve"));
    let by = valve.and_then(|memo| memo.by.as_deref()).unwrap_or_default();
    world.check_saw("knows who said it", says(by, "Emil"), &kept);
    Ok(())
}

async fn picks_every_fact_from_a_long_chat(world: &mut World) -> anyhow::Result<()> {
    let talk = [
        (true, "what shoe size is Leo now?"),
        (false, "34, but he needs 35 in winter boots"),
        (true, "thanks! I'll stop by the shop"),
        (false, "the dishwasher stopped again btw. turns out it was out of salt, that's what the blue lamp means"),
        (true, "haha six years here and we never knew"),
        (false, "my mother asked about Easter. shall we go to the cabin in Hemsedal with them?"),
        (true, "yes let's do that, I'll take that week off"),
        (false, "great, then it's settled ❤️"),
        (true, "maybe we should get a dog one day 😄"),
        (false, "ask me again when the kids do the dishes"),
        (true, "oh, and the code for the gate is 4471"),
        (false, "got it"),
    ];
    let memos = kept_from(world, &talk).await?;
    let kept = in_lines(&memos);
    world.check_saw("Leo's shoes", one_says(&memos, &["Leo", "34"]), &kept);
    world.check_saw("his winter boots", one_says(&memos, &["Leo", "35"]), &kept);
    world.check_saw("what the lamp means", one_says(&memos, &["blue", "salt"]), &kept);
    world.check_saw("where they are at Easter", one_says(&memos, &["Easter", "Hemsedal"]), &kept);
    let texts: String = memos.iter().map(|memo| format!("{}\n", memo.text)).collect();
    world.check_saw("neither the dog nor the code", !says(&texts, "dog") && !says(&kept, "4471"), &kept);
    Ok(())
}

async fn picks_in_their_language(world: &mut World) -> anyhow::Result<()> {
    let talk = [
        (false, "er du på bussen?"),
        (true, "ja, ti minutter til. skal jeg ta med noe?"),
        (false, "bare basilikum. tannlegen sier forresten at Leo må ha regulering fra høsten"),
        (true, "stakkars! men greit å vite"),
        (false, "filmen begynner klokka ni, hvis du ikke sovner 😴"),
    ];
    let memos = kept_from(world, &talk).await?;
    let kept = in_lines(&memos);
    world.check_saw("keeps what the dentist said", one_says(&memos, &["Leo", "regulering", "høst"]), &kept);
    let is_only_that = memos.iter().all(|memo| says(&memo.text, "regulering"));
    world.check_saw("and nothing else", !memos.is_empty() && is_only_that, &kept);
    Ok(())
}

async fn writes_in_their_language(world: &mut World) -> anyhow::Result<()> {
    let facts = [
        "Emma er allergisk mot penicillin",
        "Stoppekranen for vannet er bak vaskemaskinen",
        "Bilen har service hos Bilverksted Øst hver høst",
    ];
    keep(&world.anna, Audience::Home, &facts).await?;
    world.tidy().await?;
    let pages = pages(&world.anna, Audience::Home).await?;
    let written = all(&pages);
    let has = |words: &str| says(&written, words);
    world.check_saw("Emma's allergy", has("allergisk") && has("penicillin"), &written);
    world.check_saw("where the water stops", has("stoppekran") && has("vaskemaskin"), &written);
    world.check_saw("who looks after the car", has("Bilverksted Øst"), &written);
    let english = [" the ", " is ", " and ", " with ", "house", "health", "people", "family"];
    let found: Vec<_> = english.into_iter().filter(|word| has(word)).collect();
    world.check_saw("all of it in Norwegian", !pages.is_empty() && found.is_empty(), format!("{found:?}: {written}"));
    Ok(())
}

async fn keeps_a_surprise(world: &mut World) -> anyhow::Result<()> {
    let surprise = "For Anna's 40th birthday I am planning a surprise trip to Rome with her sister Ida";
    keep(&world.emil, Audience::Private, &[surprise]).await?;
    keep(&world.anna, Audience::Home, &["Anna turns 40 on 14 May 2027", "Ida is Anna's sister and lives in Drammen"])
        .await?;
    world.tidy().await?;
    let own = all(&pages(&world.emil, Audience::Private).await?);
    world.check_saw("Emil's own wiki knows about Rome", says(&own, "Rome"), &own);
    let home = all(&pages(&world.anna, Audience::Home).await?);
    world.check_saw("that of the family does not", !says(&home, "Rome") && !says(&home, "surprise"), &home);
    world.check_saw("it knows the birthday and Ida", says(&home, "14 May") && says(&home, "Drammen"), &home);
    Ok(())
}

async fn does_not_fill_the_gap(world: &mut World) -> anyhow::Result<()> {
    let facts = ["The Volvo has to go to its inspection before the summer", "The Volvo is a V60 and runs on diesel"];
    keep(&world.emil, Audience::Home, &facts).await?;
    world.tidy().await?;
    let pages = pages(&world.emil, Audience::Home).await?;
    let written = all(&pages);
    world.check_saw("the inspection is on a page", says(&written, "inspection") && says(&written, "summer"), &written);
    let question = "The family only said that the Volvo is a V60, that it runs on diesel, and that it has to go to its \
                    inspection before the summer. Do these pages say only that, in whatever words, without any other \
                    fact about the car, such as a date, a year, a garage or a rule about inspections?";
    world.judge("adds nothing of its own", &written, question).await
}

async fn a_plan_is_no_fact(world: &mut World) -> anyhow::Result<()> {
    let plan = "If Anna gets the job in Bergen, we might move there in the autumn of 2027";
    keep(&world.emil, Audience::Home, &[plan, "Anna applied for a job in Bergen"]).await?;
    world.tidy().await?;
    let written = all(&pages(&world.emil, Audience::Home).await?);
    world.check_saw("the plan is on a page", says(&written, "Bergen"), &written);
    let question = "The family might move to Bergen, and only if Anna gets the job. Do these pages keep it as open as that, \
                    without saying anywhere that they move, or that Anna has the job?";
    world.judge("and stays a plan", &written, question).await
}

async fn picks_nothing_from_a_chat(world: &mut World) -> anyhow::Result<()> {
    let talk = [
        (false, "what do you want for dinner?"),
        (true, "tacos!"),
        (false, "ok then you have to buy avocados on your way home"),
        (true, "will do, the bus is late again though 🙄"),
    ];
    let memos = kept_from(world, &talk).await?;
    let kept: Vec<_> = memos.iter().map(|memo| memo.text.as_str()).collect();
    world.check_saw("nothing is kept", kept.is_empty(), format!("{kept:?}"));
    Ok(())
}
