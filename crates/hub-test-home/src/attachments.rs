//! What belongs to events, tasks and contacts: the manual to the boiler service, the tickets to the holiday.

use anyhow::Context;
use hub_client::{
    Session,
    protocol::{
        Audience, File, FileKind,
        attachments::{Attachable, ChangeAttachments},
        calendar::AgendaRequest,
        search::Named,
        to_dos::NewTask,
    },
};
use jiff::{ToSpan, ZonedDateTime};
use uuid::Uuid;

use crate::family::Family;

/// What is attached to the events with these titles, by the names of the files.
const EVENTS: &[(&str, &[&str])] = &[
    ("Boiler service", &["Boiler manual.pdf", "Insurance 2026.pdf"]),
    ("Winter break in the mountains", &["Ferry tickets.pdf", "Packing list.md"]),
    // Everybody sees the trip, and only Bob that his passport is attached.
    ("Lisbon", &["Ferry tickets.pdf", "Passport.pdf"]),
];

pub async fn add(family: &Family) -> anyhow::Result<()> {
    let bob = &family.bob;
    let mut files = all_in(bob, Audience::Home).await?;
    files.extend(bob.files(Audience::Private, None, 0).await?);
    let find = |name: &str| {
        let file = files.iter().find(|file| file.name == name).with_context(|| format!("there is no {name}"))?;
        anyhow::Ok(Attachable::file(file.id))
    };
    let today = ZonedDateTime::now().date();
    let request = AgendaRequest {
        from: today - 7.days(),
        to: today + 120.days(),
        time_zone: hub_client::time_zone(),
        calendars: Vec::new(),
    };
    let agenda = bob.agenda(&request).await?;
    for (title, names) in EVENTS {
        let Some(event) = agenda.occurrences.iter().find(|one| one.title == *title).and_then(|one| one.event) else {
            continue;
        };
        attach(bob, event, names.iter().map(|name| find(name)).collect::<anyhow::Result<_>>()?).await?;
    }
    let lists = bob.task_lists().await?;
    let chores = lists.iter().find(|list| list.audience == Audience::Home).context("there is no list for everybody")?;
    let bleed = NewTask {
        name: "Bleed the radiators".into(),
        due: Some(today + 4.days()),
        list: Some(chores.id),
        ..NewTask::default()
    };
    let manual = [find("Boiler manual.pdf")?, web("https://en.wikipedia.org/wiki/Radiator_(heating)", "Radiator")];
    attach(bob, bob.add_task(&bleed).await?, manual.into()).await?;
    let plumber = bob.contacts().await?.contacts.into_iter().find(|contact| contact.name == "Vestby Plumbing");
    let Some(plumber) = plumber else { return Ok(()) };
    attach(bob, plumber.id, vec![find("Boiler manual.pdf")?]).await
}

/// Also what is in a folder.
async fn all_in(session: &Session, space: Audience) -> anyhow::Result<Vec<File>> {
    let mut files = session.files(space, None, 0).await?;
    for folder in files.clone().into_iter().filter(|file| file.kind == FileKind::Folder) {
        files.extend(session.files(space, Some(folder.id), 0).await?);
    }
    Ok(files)
}

fn web(address: &str, title: &str) -> Attachable {
    Attachable::Web { address: address.into(), title: title.into() }
}

async fn attach(session: &Session, to: Uuid, what: Vec<Attachable>) -> anyhow::Result<()> {
    session.change_attachments(&Named::thing(to), &ChangeAttachments::add(what)).await?;
    Ok(())
}
