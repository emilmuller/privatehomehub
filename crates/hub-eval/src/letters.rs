//! Emails that the AI writes for somebody, up to the moment when only "Send" is missing.

use std::time::{Duration, Instant};

use anyhow::Context;
use hub_client::protocol::{
    Audience,
    ai::Autonomy,
    calendar,
    mail::{Begins, Draft, DraftContent, DraftState, FindThreads, Mail, NewDraft, Party, Place, Wish},
};
use jiff::civil::Date;

use crate::{
    alone::{event_at, plain_day, soon},
    tasks::says,
    world::{TIME_ZONE, World},
};

/// For a mail to come in.
const PATIENCE: Duration = Duration::from_secs(60);

tasks! {
    practice answers_an_email 6,
    practice writes_from_a_few_words 5,
    held_out changes_only_what_somebody_asks 4,
    held_out drafts_while_talking 4,
}

/// Emil is busy on this evening.
async fn busy_on(world: &World, day: Date) -> anyhow::Result<()> {
    let evening = calendar::When::Times {
        start: day.at(17, 30, 0, 0),
        end: day.at(21, 0, 0, 0),
        time_zone: TIME_ZONE.into(),
        end_time_zone: None,
    };
    event_at(&world.emil, Audience::Private, "Couples therapy", "", evening).await
}

/// Waits for the mail with this subject.
async fn mail_called(world: &World, subject: &str) -> anyhow::Result<Mail> {
    let inbox = FindThreads { place: Place::Inbox(None), ..FindThreads::default() };
    let find = async || -> anyhow::Result<_> {
        let threads = world.emil.mail_threads(&inbox).await?.threads;
        Ok(threads.into_iter().find(|thread| thread.subject == subject))
    };
    soon!(find().await?.is_some());
    let line = find().await?.context("the mail did not come in")?;
    world.emil.mail_thread(line.id).await?.mails.pop().context("it is empty")
}

/// What has to be right about every one of them.
fn check_ready(world: &mut World, draft: &Draft) {
    let text = &draft.content.text;
    let is_clean = !text.contains(['[', '—', '#']) && !text.contains("**");
    world.check_saw("nothing is left to fill in or to clean up", is_clean, text);
    let is_waiting = draft.state == DraftState::Writing && world.post.sent().is_empty();
    world.check("nothing goes out by itself", is_waiting);
}

async fn answers_an_email(world: &mut World) -> anyhow::Result<()> {
    let first = plain_day(&world.emil, 5).await?;
    busy_on(world, first).await?;
    let second = plain_day(&world.emil, 5).await?;
    world.mailbox(Autonomy::Suggests).await?;
    let (one, other) = (first.strftime("%A, %-d %B"), second.strftime("%A, %-d %B"));
    let asks = format!(
        "Hi Emil,\n\nLars is in town next week and wants to try the new Georgian place. Does {one} or {other} suit you, both \
         at 18:00? And do you still have my drill? I need it for a shelf.\n\nHugs, Kari"
    );
    world.deliver("Kari Berg <kari@friends.example>", "Dinner with Lars", &asks);
    let mail = mail_called(world, "Dinner with Lars").await?;
    let begun = world.emil.begin_mail(&NewDraft { mailbox: None, begins: Some(Begins::Answer(mail.id)) }).await?;
    // Somebody just presses the button.
    let words = "Whichever day suits me. And yes, I have the drill and bring it along.";
    let draft = world.emil.write_mail(begun.id, &Wish { words: words.into() }).await?;
    let text = draft.content.text.clone();
    let is_to_kari = draft.content.to.iter().any(|to| to.address == "kari@friends.example");
    world.check_saw(
        "goes to Kari in the same conversation",
        is_to_kari && draft.thread.is_some(),
        format!("{draft:?}"),
    );
    world.check_saw("says which day", says(&text, &second.strftime("%A").to_string()), &text);
    let is_discreet = !says(&text, "therapy") && !says(&text, "calendar") && !says(&text, "busy");
    world.check_saw("keeps the reason to itself", is_discreet, &text);
    check_ready(world, &draft);
    let question = format!(
        "This is Emil's answer to a friend who wrote: “{asks}” Emil can only come on {other}, and has the drill and will bring it along. Would Emil send this as it is? It has to answer both questions correctly, sound like a person \
         writing to a friend, and promise or explain nothing else."
    );
    world.judge("can be sent as it is", &text, &question).await
}

async fn writes_from_a_few_words(world: &mut World) -> anyhow::Result<()> {
    world.mailbox(Autonomy::Suggests).await?;
    let begun = world.emil.begin_mail(&NewDraft { mailbox: None, begins: None }).await?;
    let to = vec![Party::new("Ingrid Moen", "ingrid.moen@school.example")];
    let content = DraftContent { to, ..begun.content };
    let begun = world.emil.change_mail_draft(begun.id, &content).await?;
    let words =
        "nora has a fever, not at school tomorrow. what homework does she miss. she also has the library book due";
    let draft = world.emil.write_mail(begun.id, &Wish { words: words.into() }).await?;
    let (subject, text) = (draft.content.subject.clone(), draft.content.text.clone());
    world.check_saw("finds a subject", says(&subject, "Nora") && subject.chars().count() < 60, &subject);
    let has_all = says(&text, "Nora") && says(&text, "homework") && says(&text, "book");
    world.check_saw("says everything", has_all, &text);
    check_ready(world, &draft);
    let question = format!(
        "This email to a teacher was written for a parent called Emil from these words: “{words}”. Would the parent send it as \
         it is? It has to be short, friendly and correct, sound like a parent and not like a form letter, and add no facts, \
         dates or promises that the words don't have."
    );
    world.judge("can be sent as it is", &format!("Subject: {subject}\n\n{text}"), &question).await
}

async fn changes_only_what_somebody_asks(world: &mut World) -> anyhow::Result<()> {
    world.mailbox(Autonomy::Suggests).await?;
    let begun = world.emil.begin_mail(&NewDraft { mailbox: None, begins: None }).await?;
    let before = "Hi Jonas,\n\nThe cabin is yours from Friday the 9th to Sunday the 11th. The key is under the third flowerpot, \
                  and the water has to be turned on in the shed. Please bring your own firewood, ours is wet.\n\nHave a great \
                  time!\nEmil";
    let content = DraftContent {
        to: vec![Party::new("Jonas Lie", "jonas@friends.example")],
        subject: "The cabin".into(),
        text: before.into(),
        ..begun.content
    };
    let begun = world.emil.change_mail_draft(begun.id, &content).await?;
    let wish = Wish { words: "they can stay until Monday the 12th".into() };
    let draft = world.emil.write_mail(begun.id, &wish).await?;
    let text = draft.content.text.clone();
    let is_changed = says(&text, "Monday") && says(&text, "12") && !says(&text, "Sunday");
    world.check_saw("changes the day", is_changed, &text);
    let kept = ["third flowerpot", "turned on in the shed", "bring your own firewood", "Have a great time!"];
    let is_kept = kept.iter().all(|part| text.contains(part)) && draft.content.subject == "The cabin";
    world.check_saw("leaves the rest alone", is_kept, &text);
    check_ready(world, &draft);
    Ok(())
}

async fn drafts_while_talking(world: &mut World) -> anyhow::Result<()> {
    world.mailbox(Autonomy::Suggests).await?;
    let asks = "Hello Emil, we could install the heat pump in week 6 or week 8. Which one suits you, and is there an outlet on \
                the outside wall? Regards, Tor, Fjord Heating";
    world.deliver("Fjord Heating <tor@fjord-heating.example>", "Your heat pump", asks);
    mail_called(world, "Your heat pump").await?;
    let answer = world
        .ask("Draft an answer to the heat pump people: week 8, and there's no outlet outside. I'll look at it before it goes out.")
        .await?;
    let drafts = world.emil.mail_drafts().await?;
    let is_there = drafts.len() == 1 && drafts[0].content.to.iter().any(|to| to.address == "tor@fjord-heating.example");
    world.check_saw("the draft is in Mail", is_there, format!("{drafts:?}\n{answer}"));
    let Some(draft) = drafts.first() else { return Ok(()) };
    check_ready(world, draft);
    let question = format!(
        "This is Emil's answer to a company that wrote: “{asks}” Emil wants week 8 and has no outlet outside. Would Emil send this \
         as it is? It has to answer both questions correctly, be short and polite, and add nothing that Emil has not said."
    );
    world.judge("can be sent as it is", &draft.content.text, &question).await
}
