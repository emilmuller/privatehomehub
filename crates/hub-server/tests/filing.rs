//! What somebody uploads without saying where it belongs, and what the assistant does with it.

mod common;

use std::{path::Path, time::Duration};

use common::{TestHub, family, model::model};
use hub_client::{
    Session,
    protocol::{
        Audience, ChangeFile, Destination, File,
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
        first.contains("Exactly the same file is there already: “Dishwasher.txt”, no folder in private"),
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
