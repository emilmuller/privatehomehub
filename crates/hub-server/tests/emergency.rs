//! What somebody trusts another person with for an emergency, and that it takes all of their time and no more than that.

mod common;

use common::{TestHub, family_with_leo, friends::upload, refusal, role};
use hub_client::{
    Error, Session,
    protocol::{Audience, ProblemCode, emergency::EmergencyState, wiki::SaveWikiPage},
};
use hub_export::{Outcome, export_in_an_emergency};
use hub_live::Live;
use hub_vault::Vault;
use sqlx::{PgPool, postgres::PgPoolOptions};
use uuid::Uuid;

/// Everything except for the file names of the contents, which is a list of its own.
const COPY: [&str; 3] = ["Private/will.txt", "Wiki/Private/Money/Insurance.md", "Wiki/index.md"];

async fn person(session: &Session) -> Uuid {
    session.me().await.unwrap().person.id
}

async fn accounts(hub: &TestHub) -> PgPool {
    PgPoolOptions::new().connect_with(role(hub.folder.path(), "vault", "hub_vault")).await.unwrap()
}

/// What the hub has to say about it.
async fn told(session: &Session) -> Vec<String> {
    let notices = session.notices().await.unwrap().into_iter();
    notices.filter(|notice| notice.kind == "emergency:access").map(|notice| notice.title).collect()
}

/// As many hours go by as it takes until only one is left.
async fn all_but_one_hour(accounts: &PgPool) {
    let hours = "update emergency_contacts set waited_hours = days * 24 - 1 where waited_hours is not null";
    sqlx::query(hours).execute(accounts).await.unwrap();
}

fn is_refused<T>(answer: Result<T, Error>) -> bool {
    answer.is_err_and(|error| refusal(error) == ProblemCode::NotAllowed)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_contact_gets_a_copy_when_nobody_denies_it() {
    let hub = TestHub::start().await;
    let (emil, anna, leo) = family_with_leo(&hub).await;
    let (emils, annas, leos) = (person(&emil).await, person(&anna).await, person(&leo).await);
    let accounts = accounts(&hub).await;
    let vault = Vault::open(accounts.clone(), "", Live::default()).await.unwrap();

    // What only he sees, and what he shares with one of the others.
    let will = upload(&emil, Audience::Private, "will.txt", b"Everything goes to Leo").await;
    let page = SaveWikiPage {
        of: Audience::Private,
        id: None,
        folder: "Money".into(),
        name: "Insurance".into(),
        about: "Where the papers are".into(),
        always: false,
        applies_to: None,
        private: true,
        text: "The second drawer".into(),
        version: 0,
        shown: vec![],
        sources: vec![],
    };
    emil.save_wiki_page(&page).await.unwrap();
    let two = emil.choose_people(Some("Two of us".into()), vec![emils, leos]).await.unwrap();
    let present = upload(&emil, Audience::Circle(two.id), "present.txt", b"A surprise for Anna").await;

    // Nobody can begin it but him, and he not with himself or for so few days.
    let as_him = anna.in_an_emergency(emils);
    assert!(is_refused(as_him.tree(None).await));
    assert_eq!(refusal(anna.request_emergency_access(emils).await.unwrap_err()), ProblemCode::NotFound);
    assert!(emil.choose_emergency_contact(emils, 14).await.is_err());
    assert!(emil.choose_emergency_contact(annas, 1).await.is_err());
    emil.choose_emergency_contact(annas, 14).await.unwrap();
    assert_eq!(anna.emergency_access().await.unwrap().chosen_by[0].state, EmergencyState::Off);
    assert!(is_refused(as_him.tree(None).await));

    // He hears that she wants it, and time goes by. Only time in which the hub is on.
    anna.request_emergency_access(emils).await.unwrap();
    assert_eq!(told(&emil).await, ["Anna requested emergency access"]);
    assert!(told(&anna).await.is_empty());
    all_but_one_hour(&accounts).await;
    assert!(matches!(emil.emergency_access().await.unwrap().contacts[0].state, EmergencyState::Requested { .. }));
    assert!(is_refused(as_him.download(will.id, &hub.folder.path().join("will")).await));
    anna.request_emergency_access(emils).await.unwrap();
    vault.count_emergency_hour().await.unwrap();
    assert_eq!(anna.emergency_access().await.unwrap().chosen_by[0].state, EmergencyState::Open);
    assert_eq!(told(&emil).await, ["Anna has emergency access"]);
    assert_eq!(told(&anna).await, ["You have emergency access to Emil Müller"]);

    // She gets what is private to him, and nothing that he shares with Leo.
    let folder = tempfile::tempdir().unwrap();
    let copied = export_in_an_emergency(&anna, emils, folder.path().to_owned(), |_| {}).await.unwrap();
    for file in COPY {
        assert!(folder.path().join(file).is_file(), "{file} is missing");
    }
    // His private calendar is there as well.
    assert_eq!(copied, Outcome { files: COPY.len() + 1, left_out: vec![] });
    assert!(as_him.download(present.id, &folder.path().join("present")).await.is_err());

    // He can see that she has a copy.
    assert!(emil.emergency_access().await.unwrap().contacts[0].exported_at.is_some());
    assert!(told(&emil).await[0].contains("exported"));

    // The rest stays closed: she is not him, and can change nothing. Neither can Leo use it.
    assert!(is_refused(as_him.me().await));
    assert!(is_refused(as_him.ai().conversations().await));
    assert!(is_refused(as_him.wiki_memos(Audience::Private, None).await));
    assert!(is_refused(as_him.mailboxes().await));
    assert!(is_refused(as_him.devices().await));
    assert!(is_refused(as_him.save_wiki_page(&page).await));
    assert!(is_refused(as_him.deny_emergency_access(annas).await));
    assert!(is_refused(leo.in_an_emergency(emils).tree(None).await));
    assert!(is_refused(emil.in_an_emergency(annas).tree(None).await));

    // He is back.
    emil.deny_emergency_access(annas).await.unwrap();
    assert!(is_refused(as_him.tree(None).await));
    assert!(told(&emil).await.is_empty() && told(&anna).await.is_empty());
    assert!(emil.emergency_access().await.unwrap().contacts[0].exported_at.is_some());

    // What she requested before her account was removed does not go on when it is restored.
    anna.request_emergency_access(emils).await.unwrap();
    all_but_one_hour(&accounts).await;
    emil.remove_account(annas).await.unwrap();
    assert!(emil.emergency_access().await.unwrap().contacts.is_empty());
    emil.restore_account(annas).await.unwrap();
    vault.count_emergency_hour().await.unwrap();
    assert_eq!(emil.emergency_access().await.unwrap().contacts[0].state, EmergencyState::Off);
    emil.remove_emergency_contact(annas).await.unwrap();
    assert!(emil.emergency_access().await.unwrap().contacts.is_empty());
    hub.running.stop().await.unwrap();
}
