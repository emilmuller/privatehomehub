//! What people ask about the app, in the words that a model looks for then, and which part of the source code has the answer.
//! After a change to the order of what is found, the score must not be lower than the 18 of 20 that it had before. The test
//! only fails a little below that, because the source code itself changes all the time.
//!
//! `cargo test -p hub-source-code --test questions -- --nocapture` shows what is found instead.

use std::path::Path;

use hub_source_code::Source;

/// How many of the first files a model looks at.
const FIRST: usize = 3;

/// The beginning of the path of any file that answers it.
const QUESTIONS: &[(&str, &[&str])] = &[
    ("\"take turns\" task repeat Monday", &["crates/hub-screens/src/to_do.js"]),
    ("recurring task every week assign two people", &["crates/hub-screens/src/to_do.js"]),
    ("share album with another home", &["crates/hub-files-ui/", "crates/hub-homes-ui/"]),
    ("change background picture of home", &["crates/hub-pages-ui/src/pages/background.rs"]),
    (
        "turn off notifications at night",
        &["crates/hub-desktop/src/pages/notifications.rs", "crates/hub-calls-ui/src/quiet.rs"],
    ),
    ("add Gmail account mailbox connect", &["crates/hub-accounts-ui/", "crates/hub-mail-ui/"]),
    ("invite family member create account", &["crates/hub-pages-ui/src/pages/people"]),
    ("hide page menu rename reorder pages", &["crates/hub-pages-ui/src/pages/customize.rs"]),
    ("restore deleted photo trash", &["crates/hub-files-ui/"]),
    ("moon easter event repeat custom", &["crates/hub-repeat-ui/", "crates/hub-dates/"]),
    ("who can see my location on the map", &["crates/hub-messages-ui/", "crates/hub-map-ui/"]),
    ("backup S3 storage service", &["crates/hub-files-ui/src/backups", "crates/hub-views/src/backups"]),
    ("reminder before event minutes", &["crates/hub-calendar-ui/", "crates/hub-views/src/calendar/reminders.rs"]),
    ("why assistant suggestion notice without being asked", &["crates/hub-agent/src/i", "crates/hub-chat-ui/"]),
    (
        "sign in browser without app passkey",
        &["crates/hub-in-browser/", "crates/hub-desktop/src/pages/security/passkeys.rs"],
    ),
    ("connect smart home device plugin add", &["crates/hub-house-ui/", "crates/hub-connections-ui/"]),
    ("dark mode appearance theme", &["crates/hub-pages-ui/src/pages/appearance.rs"]),
    ("export download copy of my data", &["crates/hub-export-ui/"]),
    ("undo what the assistant changed activity", &["crates/hub-activity-ui/", "crates/hub-changes"]),
    (
        "update hub at night install version",
        &["crates/hub-updates", "crates/hub-keeper/", "crates/hub-desktop/src/pages/updates.rs"],
    ),
];

#[test]
fn questions_lead_to_the_right_part() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let code = Source::Folder(root).open().unwrap();
    let mut right = 0;
    for (words, answers) in QUESTIONS {
        for answer in *answers {
            let is_there = code.files().iter().any(|file| file.path.starts_with(answer));
            assert!(is_there, "{answer} has another name now, so write that into this list");
        }
        let finds = code.find(words, "");
        let first: Vec<&str> = finds.found.iter().take(FIRST).map(|found| found.file.path.as_str()).collect();
        if first.iter().any(|path| answers.iter().any(|answer| path.starts_with(answer))) {
            right += 1;
        } else {
            println!("“{words}” finds {first:#?}");
        }
    }
    println!("{right} of {} questions", QUESTIONS.len());
    assert!(right >= 16, "only {right} of {} questions lead to the right part", QUESTIONS.len());
}
