//! What somebody uploads without saying where it belongs, and what the assistant does with it.

mod common;

use std::{path::Path, sync::OnceLock, time::Duration};

use common::{TestHub, family, model::model};
use hub_client::{
    Session,
    protocol::{
        Audience, ChangeFile, Destination, File, NewFolder,
        ai::{
            AiSees, Answer, ConversationState, LetAiSee,
            handling::{Handled, Handling},
        },
        wiki::Topic,
    },
};
use uuid::Uuid;

/// The id of a file that the assistant is told of.
fn id_of(name: &str, text: &str) -> String {
    let (_, rest) = text.split_once(&format!("“{name}” (")).unwrap_or_else(|| panic!("no {name} in {text}"));
    rest.split_once("id ").unwrap().1[..36].to_owned()
}

fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

/// Puts a bill and data away, and wants to share a manual.
fn puts_away(last: &str) -> &'static str {
    if last.contains("to put away.") && last.contains("“scan_0001.txt” (") {
        let (bill, survey, manual) =
            (id_of("scan_0001.txt", last), id_of("wave3.dta", last), id_of("Dishwasher.txt", last));
        return leak(format!(
            r#"call change_files {{"changes": [
                {{"change": "move", "ids": ["{bill}"], "path": "Bills", "place": "private", "name": "Power bill May.txt",
                  "about": "Bill from Nordic Power for May 2026, 812 kr"}},
                {{"change": "move", "ids": ["{survey}"], "path": "Work/Survey", "place": "private",
                  "about": "Household survey, one row for each household"}}]}} {manual}"#
        )
        .rsplit_once(' ')
        .map(|(call, _)| call.to_owned())
        .unwrap());
    }
    if last.contains("to put away.") {
        return "Everything stayed where it was.";
    }
    if last.contains("Done: ") && last.contains("Power bill May.txt") {
        return "call open {\"what\": [\"files\"]}";
    }
    if last.contains("In no folder") || last.contains("Dishwasher.txt") && !last.contains("Done: ") {
        let last = last.replace("(file in private", "(id");
        let shares = ["Dishwasher.txt", "copy.txt"].into_iter().filter(|name| last.contains(name)).map(|name| {
            let id = id_of(name, &last);
            format!(r#"{{"change": "move", "ids": ["{id}"], "path": "Manuals", "place": "home"}}"#)
        });
        return leak(format!(r#"call change_files {{"changes": [{}]}}"#, shares.collect::<Vec<_>>().join(", ")));
    }
    "The bill is in Bills, the survey is in Work, and the manual is in Manuals."
}

async fn upload(session: &Session, folder: &Path, name: &str, content: &[u8]) -> File {
    let path = folder.join(name);
    std::fs::write(&path, content).unwrap();
    session.upload_unsorted(&path, |_| ()).await.unwrap()
}

async fn until(session: &Session, what: &str, is_so: impl Fn(&Handling) -> bool) -> Handling {
    for _ in 0..300 {
        let handling = session.ai().handling(&Topic::files()).await.unwrap();
        if is_so(&handling) {
            return handling;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("not {what}: {:#?}", session.ai().handling(&Topic::files()).await.unwrap());
}

fn state(one: &Handled) -> Option<ConversationState> {
    one.run.as_ref().map(|run| run.state)
}

/// Where a file is, by the names of the folders.
async fn place(session: &Session, id: Uuid) -> (Audience, String) {
    let file = session.file(id).await.unwrap();
    let folders = session.folders().await.unwrap();
    let mut path = Vec::new();
    let mut at = file.parent;
    while let Some(folder) = at.and_then(|id| folders.iter().find(|folder| folder.id == id)) {
        path.insert(0, folder.name.clone());
        at = folder.parent;
    }
    path.push(file.name);
    (file.space, path.join("/"))
}

#[tokio::test(flavor = "multi_thread")]
async fn uploads_without_a_place_are_put_away() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let bill = upload(&emil, device.path(), "scan_0001.txt", b"Nordic Power\nMay 2026\nTo pay: 812 kr").await;
    let survey = include_bytes!("../../hub-reader/tests/samples/survey.dta");
    let survey = upload(&emil, device.path(), "wave3.dta", survey).await;
    let manual = upload(&emil, device.path(), "Dishwasher.txt", b"How to clean the filter").await;
    // Without an AI, they wait where nobody else sees them.
    assert_eq!((bill.space, bill.parent, bill.unsorted), (Audience::Private, None, true));
    assert!(emil.ai().handling(&Topic::files()).await.unwrap().handled.is_empty());

    let seen = model(&emil, puts_away).await;
    // The next one wakes the assistant, and is a part of the same work.
    let same = upload(&emil, device.path(), "copy.txt", b"How to clean the filter").await;
    let waits = until(&emil, "waiting for a yes", |handling| {
        handling.handled.len() == 4 && handling.handled.iter().all(|one| state(one) == Some(ConversationState::Waiting))
    })
    .await;
    let run = waits.handled[0].run.clone().unwrap();
    assert!(waits.handled.iter().all(|one| one.run.as_ref() == Some(&run)), "they are put away together");
    // A yes counts for all of them, so all of them are in the question.
    assert_eq!(run.question.as_deref(), Some("Share 2 files with everyone at home?"));
    let details = run.approval.as_ref().map(|approval| &*approval.details);
    assert_eq!(details, Some("In Manuals:\nDishwasher.txt\ncopy.txt"));
    let mut names: Vec<_> = waits.handled.iter().map(|one| &*one.title).collect();
    names.sort_unstable();
    assert_eq!(names, ["Dishwasher.txt", "copy.txt", "scan_0001.txt", "wave3.dta"], "as they were uploaded");

    // What it got to know is little, and enough.
    let first = seen.lock().iter().find(|text| text.contains("to put away.")).unwrap().clone();
    assert!(first.contains("4 files to put away."), "{first}");
    assert!(first.contains("Sex of respondent") && first.contains("40 rows, 5 columns"), "{first}");
    assert!(first.contains("Nordic Power"), "{first}");
    assert!(
        first.contains(&format!(
            "Exactly the same file is there already: “Dishwasher.txt” (id {}), no folder in private",
            manual.id
        )),
        "{first}"
    );

    assert_eq!(place(&emil, bill.id).await, (Audience::Private, "Bills/Power bill May.txt".into()));
    assert_eq!(place(&emil, survey.id).await, (Audience::Private, "Work/Survey/wave3.dta".into()));
    let filed = emil.file(bill.id).await.unwrap();
    assert_eq!(filed.about, "Bill from Nordic Power for May 2026, 812 kr");
    assert!(!filed.unsorted && !emil.file(manual.id).await.unwrap().unsorted && !same.id.is_nil());
    assert!(anna.file(manual.id).await.is_err(), "nobody else sees it before somebody says yes");
    assert!(anna.folders().await.unwrap().is_empty());

    let details = emil.ai().conversation(run.conversation).await.unwrap();
    emil.ai().answer(details.calls[0].id, &Answer::AllowOnce).await.unwrap();
    let done =
        until(&emil, "done", |handling| handling.handled.iter().all(|one| state(one) == Some(ConversationState::Idle)))
            .await;
    let run = done.handled[0].run.clone().unwrap();
    assert_eq!(run.summary, "The bill is in Bills, the survey is in Work, and the manual is in Manuals.");
    assert!(run.can_undo);
    assert_eq!(place(&anna, manual.id).await, (Audience::Home, "Manuals/Dishwasher.txt".into()));

    // What somebody attaches to a message to the assistant is with the letters until they send it, and then it is put away.
    let warranty = device.path().join("warranty.txt");
    std::fs::write(&warranty, "Warranty of the dishwasher").unwrap();
    let warranty = emil.file(emil.attach_file(&warranty).await.unwrap()).await.unwrap();
    assert_eq!((warranty.space, warranty.parent), (Audience::Private, emil.papers_place().await.unwrap().parent));
    assert!(!warranty.unsorted, "they may still take it out");
    assert!(emil.attached_file_was_sent(warranty.id).await.unwrap().unsorted);
    until(&emil, "done with what was attached", |handling| {
        let warranty = handling.handled.iter().find(|one| one.id == warranty.id);
        warranty.is_some_and(|one| state(one) == Some(ConversationState::Idle))
    })
    .await;
    assert!(!emil.file(warranty.id).await.unwrap().unsorted);

    // Where somebody puts something themselves is what the assistant learns from.
    let taxes = Destination { space: Audience::Private, parent: emil.file(survey.id).await.unwrap().parent };
    emil.change_file(bill.id, &ChangeFile { move_to: Some(taxes), ..ChangeFile::default() }).await.unwrap();
    let later = upload(&emil, device.path(), "later.txt", b"Hello").await;
    until(&emil, "done again", |handling| {
        let later = handling.handled.iter().find(|one| one.id == later.id);
        later.is_some_and(|one| state(one) == Some(ConversationState::Idle))
    })
    .await;
    let last = seen.lock().iter().rfind(|text| text.contains("to put away.")).unwrap().clone();
    let learned = "“scan_0001.txt”: you chose Bills in private, they moved it to Work/Survey in private";
    assert!(last.contains(learned), "{last}");
    assert!(last.contains("- private: Bills (id "), "{last}");
    assert!(!last.contains("Nordic Power"), "what is put away is not read again: {last}");

    // All of it can be undone at once, but for what somebody has moved since.
    let undone = emil.ai().undo_run(run.conversation).await.unwrap();
    assert!(undone.stayed > 0);
    assert_eq!(place(&emil, survey.id).await, (Audience::Private, "wave3.dta".into()));
    assert_eq!(place(&emil, manual.id).await, (Audience::Private, "Dishwasher.txt".into()));
    assert_eq!(place(&emil, bill.id).await.1, "Work/Survey/scan_0001.txt");
    assert!(anna.file(manual.id).await.is_err());
    hub.running.stop().await.unwrap();
}

/// The file with the tickets.
static TICKETS: OnceLock<Uuid> = OnceLock::new();

/// Says of everything new that it is a newer version of the tickets.
fn updates(last: &str) -> &'static str {
    if last.contains("to put away.") {
        let old = TICKETS.get().unwrap();
        let new: Vec<String> = ["changed.txt", "again.txt"]
            .into_iter()
            .filter(|name| last.contains(&format!("“{name}” (")))
            .map(|name| {
                let new = id_of(name, last);
                format!(r#"{{"change": "new_version", "ids": ["{new}"], "of": "{old}"}}"#)
            })
            .collect();
        return leak(format!(r#"call change_files {{"changes": [{}]}}"#, new.join(", ")));
    }
    "Your changed tickets to Lisbon."
}

#[tokio::test(flavor = "multi_thread")]
async fn a_newer_version_takes_the_place_of_the_older_one() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let write = |name: &str, content: &str| {
        let path = device.path().join(name);
        std::fs::write(&path, content).unwrap();
        path
    };
    let content = async |id| String::from_utf8(emil.content(id, 0..100).await.unwrap().to_vec()).unwrap();
    let versions = async |id| emil.details(id).await.unwrap().versions;
    let trips = emil
        .create_folder(&NewFolder {
            space: Audience::Private,
            parent: None,
            name: "Trips".into(),
            keep_out_of_photos: false,
        })
        .await
        .unwrap();
    let tickets = write("Tickets.txt", "Leaves at 7:35");
    let tickets = emil.upload(&tickets, Audience::Private, Some(trips.id), |_| ()).await.unwrap();

    let old = *TICKETS.get_or_init(|| tickets.id);
    model(&emil, updates).await;
    let is_done = |id: Uuid| {
        move |handling: &Handling| {
            let one = handling.handled.iter().find(|one| one.id == id);
            one.is_some_and(|one| state(one) == Some(ConversationState::Idle))
        }
    };
    let changed = upload(&emil, device.path(), "changed.txt", b"Leaves at 9:10").await;
    let done = until(&emil, "updated", is_done(changed.id)).await;

    // There is one file, where the older one was. Whoever looks for the new one finds it.
    assert_eq!(content(old).await, "Leaves at 9:10");
    assert_eq!(place(&emil, changed.id).await, (Audience::Private, "Trips/Tickets.txt".into()));
    assert_eq!(emil.file(changed.id).await.unwrap().id, old);
    let before = versions(old).await;
    assert_eq!((before.len(), content(before[0].id).await), (1, "Leaves at 7:35".into()));
    let now = |id| done.files.iter().find(|file| file.id == id).unwrap();
    assert!(
        now(changed.id).became.is_some_and(|became| became.file == old && !became.was_same)
            && now(old).became.is_none()
    );
    assert!(emil.files(Audience::Private, Some(trips.id), 0).await.unwrap().iter().all(|file| file.id == old));

    // The same once more leaves nothing behind.
    let again = upload(&emil, device.path(), "again.txt", b"Leaves at 9:10").await;
    let last = until(&emil, "there already", is_done(again.id)).await;
    let there = last.files.iter().find(|file| file.id == again.id).unwrap();
    assert!(there.became.is_some_and(|became| became.file == old && became.was_same), "{there:?}");
    assert_eq!(versions(old).await.len(), 1);

    // Going back leaves both files as they were.
    let run = done.handled.iter().find(|one| one.id == changed.id).unwrap().run.clone().unwrap();
    assert_eq!(emil.ai().undo_run(run.conversation).await.unwrap().stayed, 0);
    assert_eq!((content(old).await, versions(old).await.len()), ("Leaves at 7:35".into(), 0));
    assert_eq!(place(&emil, changed.id).await, (Audience::Private, "changed.txt".into()));
    assert_eq!(content(changed.id).await, "Leaves at 9:10");

    // People go back themselves too, and what the file held in between is a version then.
    let mark = |content: &str| blake3::hash(content.as_bytes()).as_bytes().to_vec().into();
    let file = emil.replace_content(&tickets, mark("Leaves at 7:35"), b"Cancelled".to_vec()).await.unwrap();
    assert_eq!(file.id, old);
    let before = versions(old).await;
    emil.restore_version(old, before[0].id).await.unwrap();
    let after = versions(old).await;
    assert_eq!((content(old).await, content(after[0].id).await), ("Leaves at 7:35".into(), "Cancelled".into()));
    assert_eq!(after.len(), 1);
    assert!(anna.restore_version(old, after[0].id).await.is_err());

    // Others only see what it holds now.
    let copy = emil.copy_file(old, Destination { space: Audience::Private, parent: None }).await.unwrap();
    assert!(versions(copy.id).await.is_empty());
    let shared = Destination { space: Audience::Home, parent: None };
    emil.change_file(old, &ChangeFile { move_to: Some(shared), ..ChangeFile::default() }).await.unwrap();
    assert!(anna.details(old).await.unwrap().versions.is_empty() && anna.trash().await.unwrap().is_empty());
    assert!(anna.content(after[0].id, 0..100).await.is_err());
    assert_eq!(content(after[0].id).await, "Cancelled");
    assert!(emil.trash().await.unwrap().iter().any(|file| file.id == after[0].id));
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn uploads_only_leave_the_home_once_somebody_allows_it() {
    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    let device = tempfile::tempdir().unwrap();
    let seen = model(&emil, |_| "Everything stayed where it was.").await;
    // This address leads here as well, but no home would have it. So it counts as one outside.
    let mut settings = emil.ai().settings().await.unwrap();
    for provider in &mut settings.providers {
        provider.address = provider.address.take().map(|address| address.replace("127.0.0.1", "0.0.0.0"));
    }
    emil.ai().change_settings(&settings).await.unwrap();
    let may = async || {
        let all = emil.ai().may_see().await.unwrap();
        let uploads: Vec<_> = all.into_iter().filter(|one| one.what == AiSees::Uploads).collect();
        assert_eq!(uploads.len(), 1, "what somebody uploads for others has a place: {uploads:?}");
        assert_eq!(uploads[0].space, Audience::Private);
        (uploads[0].allowed, uploads[0].asks)
    };
    let let_see = async |allowed| {
        let choice = LetAiSee { what: AiSees::Uploads, space: Audience::Private, allowed };
        emil.ai().let_see(choice).await.unwrap();
    };
    assert_eq!(may().await, (false, true));

    let letter = upload(&emil, device.path(), "letter.txt", b"Between us").await;
    // Longer than the hub waits for more of them.
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert!(!seen.lock().iter().any(|text| text.contains("Between us")));
    assert!(emil.file(letter.id).await.unwrap().unsorted, "it still waits");

    let_see(true).await;
    assert_eq!(may().await, (true, false));
    until(&emil, "done", |handling| {
        handling.handled.iter().any(|one| one.id == letter.id && state(one) == Some(ConversationState::Idle))
    })
    .await;
    assert!(seen.lock().iter().any(|text| text.contains("Between us")));

    let_see(false).await;
    assert_eq!(may().await, (false, false), "nobody is asked again");
    hub.running.stop().await.unwrap();
}
