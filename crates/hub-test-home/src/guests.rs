//! Bob has invited friends by email to an evening with board games, and some of them have answered.

use std::time::Duration;

use anyhow::Context;
use hub_client::{
    Session,
    protocol::{Audience, calendar::*, mail::TellGuests},
};
use hub_pretend_mail::PretendMail;
use jiff::{Timestamp, ToSpan, ZonedDateTime, civil::Weekday};
use mail_builder::{MessageBuilder, mime::MimePart};

use crate::calendar::named;

/// Who is invited, with how their calendar program says what they answer, and a few words.
const GUESTS: [(&str, Option<(&str, &str)>); 3] = [
    ("Erik Lund", Some(("ACCEPTED", "I'll bring the new one about trains!"))),
    ("Maja Strand", Some(("TENTATIVE", "I have to find a babysitter first."))),
    ("Nora", None),
];

/// The invitations go out in a moment.
pub async fn invite(bob: &Session) -> anyhow::Result<Event> {
    let contacts = bob.contacts().await?.contacts;
    let guest = |(name, _): (&str, _)| {
        let contact = contacts.iter().find(|contact| contact.name == name).context("nobody is called that")?;
        anyhow::Ok(Guest::new(contact.id, name, Audience::Private))
    };
    let day = ZonedDateTime::now().date().nth_weekday(1, Weekday::Saturday)?;
    let start = day.at(19, 0, 0, 0);
    let time_zone = hub_client::time_zone();
    let details = EventDetails {
        calendar: named(bob, "Family").await?,
        title: "Board game night".into(),
        when: When::Times { start, end: start + 4.hours(), time_zone, end_time_zone: None },
        repeat: None,
        location: "At ours, Skogveien 7".into(),
        notes: "Bring a game that you like. We make pizza.".into(),
        color: None,
        icon: Some("🎲".into()),
        busy: true,
        status: EventStatus::Confirmed,
        reminders: vec![60],
        people: vec![],
        guests: Some(GUESTS.into_iter().map(guest).collect::<Result<_, _>>()?),
        about: vec![],
        meeting: None,
    };
    let event = bob.add_event(&details).await?;
    let words = "Hi! It has been too long. Do you have time for a few games?".into();
    bob.tell_guests(event.id, &TellGuests { words, ..TellGuests::default() }).await?;
    Ok(event)
}

/// What the calendar programs of the guests send back to `bob` once they have got the invitation.
pub async fn answer(event: &Event, bob: (&str, &str), post: &PretendMail) -> anyhow::Result<()> {
    let mut is_out = false;
    for _ in 0..150 {
        is_out = !post.sent().is_empty();
        if is_out {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    anyhow::ensure!(is_out, "the invitations did not go out");
    let When::Times { start, end, time_zone, .. } = &event.details.when else { anyhow::bail!("it has a time") };
    let title = &event.details.title;
    let at = |at: &jiff::civil::DateTime| {
        anyhow::Ok(at.in_tz(time_zone)?.timestamp().strftime("%Y%m%dT%H%M%SZ").to_string())
    };
    for (name, answer) in GUESTS {
        let Some((said, words)) = answer else { continue };
        let address = format!("{}@havna.example", name.to_lowercase().replace(' ', "."));
        let file = format!(
            "BEGIN:VCALENDAR\nVERSION:2.0\nPRODID:-//Havna//EN\nMETHOD:REPLY\nBEGIN:VEVENT\nUID:{}\nDTSTAMP:{}\n\
             DTSTART:{}\nDTEND:{}\nSEQUENCE:0\nSUMMARY:{title}\nORGANIZER:mailto:{}\n\
             ATTENDEE;CN={name};PARTSTAT={said}:mailto:{address}\nCOMMENT:{words}\nEND:VEVENT\nEND:VCALENDAR\n",
            event.id,
            Timestamp::now().strftime("%Y%m%dT%H%M%SZ"),
            at(start)?,
            at(end)?,
            bob.1,
        );
        let word = if said == "ACCEPTED" { "Accepted" } else { "Tentative" };
        let both = vec![
            MimePart::new("text/plain", words),
            MimePart::new("text/calendar; method=REPLY", file.replace('\n', "\r\n")),
        ];
        let mail = MessageBuilder::new()
            .from((name, address.as_str()))
            .to(bob)
            .subject(format!("{word}: {title}"))
            .body(MimePart::new("multipart/alternative", both));
        post.deliver(bob.1, &mail.write_to_string()?);
    }
    Ok(())
}
