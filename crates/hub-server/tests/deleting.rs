//! An account that is deleted for good, and everything that must not be there after that.

mod common;

use std::path::{Path, PathBuf};

use common::{
    TestHub, connect, family_with_leo, form,
    friends::{until, upload},
    people::Person,
    refusal, role,
};
use hub_client::{
    Hub as FoundHub, Session,
    messenger::{ChatKind, Wish},
    protocol::{
        Audience, HubLink, ProblemCode,
        accounts::NewAccount,
        attachments::{Attachable, ChangeAttachments},
        search::Named,
    },
};
use hub_pretend_mail::{PretendMail, Skills};
use sqlx::PgConnection;
use uuid::Uuid;

/// Those that everybody at home has in common.
const DATABASES: [&str; 12] = [
    "vault",
    "hub",
    "files",
    "messages",
    "sources",
    "homes",
    "posts",
    "plugins",
    "wiki",
    "contacts",
    "circles",
    "attachments",
];

const MAILBOX: &str = "anna@post.example";

#[tokio::test(flavor = "multi_thread")]
async fn nothing_private_is_left_of_a_deleted_account() {
    let mail = PretendMail::start(Skills::ALL).await.unwrap();
    mail.add_mailbox(MAILBOX, "abcd efgh");
    let service = mail.address().to_owned();
    let hub = TestHub::start_with(|config| config.mail_service = Some(service)).await;
    let (emil, anna, leo) = family_with_leo(&hub).await;
    let annas = anna.me().await.unwrap().person.id;
    let account = account_of(&hub, annas).await;

    // She keeps something for herself, connects her mailbox, shares something, and is in a chat with everybody.
    anna.add_mailbox(&NewAccount::mailbox(MAILBOX, "abcd efgh")).await.unwrap();
    let diary = upload(&anna, Audience::Private, "diary.txt", b"nobody knows").await;
    let shared = upload(&anna, Audience::Home, "recipe.txt", b"flour and sugar").await;
    let page = Attachable::Web { address: "https://bakery.example/".into(), title: String::new() };
    let both = ChangeAttachments::add([Attachable::file(diary.id), page]);
    anna.change_attachments(&Named::file(shared.id), &both).await.unwrap();
    hub.assists(Some(account), "create table wishes (words text); insert into wishes values ('A kayak')").await;
    let left = left_of(&hub, account).await;
    for part in ["hub.entities.", "hub.made_rows.", "sees_", "room_"] {
        assert!(left.iter().any(|name| name.starts_with(part)), "{part} is not in {left:?}");
    }
    let folder = tempfile::tempdir().unwrap();
    let emils = Person::open(&emil, folder.path()).await;
    let leos = Person::open(&leo, folder.path()).await;
    let hers = Person::open(&anna, folder.path()).await;
    emils.knows(3).await;
    let chat = emils.chats.start(ChatKind::Group, "Weekend", "", &[hers.address, leos.address], false).unwrap();
    emils.chats.say(chat, "Hello").unwrap();
    hers.reads(chat, "Hello").await;
    hers.chats.say(chat, "I bring the cake").unwrap();
    for person in [&emils, &leos] {
        person.reads(chat, "I bring the cake").await;
    }
    let with_leo = hers.chats.start(ChatKind::Direct, "", "", &[leos.address], false).unwrap();
    hers.chats.say(with_leo, "Only for you").unwrap();
    leos.reads(with_leo, "Only for you").await;
    hers.close().await;

    // It takes a removed account, 30 days, and an administrator.
    assert_eq!(refusal(emil.delete_account(annas).await.unwrap_err()), ProblemCode::NotFound);
    emil.remove_account(annas).await.unwrap();
    assert_eq!(refusal(emil.delete_account(annas).await.unwrap_err()), ProblemCode::Refused);
    wait_thirty_days(&hub, account).await;
    assert_eq!(refusal(leo.delete_account(annas).await.unwrap_err()), ProblemCode::NotAllowed);
    assert!(emil.people().await.unwrap().iter().any(|person| person.person.id == annas && person.removed.is_some()));
    emil.delete_account(annas).await.unwrap();

    // Nothing says anything about her account, but who shared a file and that there once was one.
    let left = left_of(&hub, account).await;
    assert_eq!(left, ["files.items.uploaded_by", "vault.events.user_id"]);
    let mut files = shared_database(&hub, "files").await;
    let (audiences, blobs): (i64, i64) =
        sqlx::query_as("select (select count(*) from audiences where owner is not null), (select count(*) from blobs)")
            .fetch_one(&mut files)
            .await
            .unwrap();
    assert_eq!((audiences, blobs), (0, 1), "only the recipe is left");
    assert_eq!(files_of(hub.folder.path(), account), Vec::<PathBuf>::new());

    // The database of the attachments still knows what she attached for others, and nothing of the diary.
    let known = "select (select count(*) from attachments), (select count(*) from changes)";
    let known: (i64, i64) =
        sqlx::query_as(known).fetch_one(&mut shared_database(&hub, "attachments").await).await.unwrap();
    assert_eq!(known, (1, 1));
    assert_eq!(emil.attachments(&Named::file(shared.id)).await.unwrap().attachments.len(), 1);

    // What she shared is still there, and the others go on without her.
    let kept = emil.files(Audience::Home, None, 0).await.unwrap();
    assert!(kept.iter().any(|file| file.id == shared.id));
    emils.reads(chat, "I bring the cake").await;
    leos.reads(with_leo, "Only for you").await;
    emils.chats.say(chat, "Who brings the cake now?").unwrap();
    leos.reads(chat, "Who brings the cake now?").await;
    emils.chats.change(chat, Wish::Rename("Without cake".into())).unwrap();
    leos.sees("the new name", |view| (view.chat(chat)?.title == "Without cake").then_some(())).await;
    emils.chats.change(chat, Wish::Remove(hers_address(&emils, account))).unwrap();
    leos.sees("that she is gone", |view| (view.chat(chat)?.members.len() == 2).then_some(())).await;

    // She can come back as somebody new.
    let person = emil.people().await.unwrap().into_iter().find(|person| person.person.id == annas).unwrap();
    assert!(person.account.is_none() && person.removed.is_none());
    let anna = sign_up_again(&emil, annas).await;
    assert_eq!(anna.me().await.unwrap().person.id, annas);
    assert!(anna.files(Audience::Private, None, 0).await.unwrap().is_empty());
    let new = Person::open(&anna, folder.path()).await;
    emils.knows(3).await;
    assert!(new.chats.view().borrow().chats.is_empty());
    drop((emils, leos, new));
    hub.running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hub_that_was_switched_off_goes_on_deleting() {
    let hub = TestHub::start().await;
    let (emil, anna, _) = family_with_leo(&hub).await;
    let annas = anna.me().await.unwrap().person.id;
    let account = account_of(&hub, annas).await;
    upload(&anna, Audience::Private, "diary.txt", b"nobody knows").await;
    emil.remove_account(annas).await.unwrap();
    wait_thirty_days(&hub, account).await;
    let begun = "update users set deleting_at = now() where id = $1";
    sqlx::query(begun).bind(account).execute(&mut shared_database(&hub, "vault").await).await.unwrap();

    // Nobody can stop it any more.
    assert_eq!(refusal(emil.restore_account(annas).await.unwrap_err()), ProblemCode::NotFound);
    let hub = hub.restart().await;
    until("the end of the account", async || (left_of(&hub, account).await == ["vault.events.user_id"]).then_some(()))
        .await;
    hub.running.stop().await.unwrap();
}

/// Somebody who lost everything that opened their account has another one, and nothing of that may go along.
#[tokio::test(flavor = "multi_thread")]
async fn the_account_from_before_goes_without_the_new_one() {
    let hub = TestHub::start().await;
    let (emil, anna, leo) = family_with_leo(&hub).await;
    let (annas, leos) = (anna.me().await.unwrap().person.id, leo.me().await.unwrap().person.id);
    let account = account_of(&hub, annas).await;
    let club = anna.choose_people(Some("Book club".into()), vec![leos]).await.unwrap().id;
    upload(&anna, Audience::Private, "diary.txt", b"nobody knows").await;
    emil.remove_account(annas).await.unwrap();
    let new = sign_up_again(&emil, annas).await;
    let letter = upload(&new, Audience::Private, "letter.txt", b"a new start").await;
    wait_thirty_days(&hub, account).await;

    emil.delete_account(annas).await.unwrap();
    assert_eq!(left_of(&hub, account).await, ["vault.events.user_id"]);
    let private = new.files(Audience::Private, None, 0).await.unwrap();
    assert_eq!(private.iter().map(|file| file.id).collect::<Vec<_>>(), [letter.id]);
    let summary = emil.people().await.unwrap().into_iter().find(|one| one.person.id == annas).unwrap();
    assert!(summary.account.is_some() && summary.removed.is_none());
    // Leo can still say that it is her.
    assert!(new.circles().await.unwrap().is_empty());
    leo.vouch_for(annas).await.unwrap();
    assert_eq!(new.circles().await.unwrap().iter().map(|circle| circle.id).collect::<Vec<_>>(), [club]);
    hub.running.stop().await.unwrap();
}

fn hers_address(emils: &Person, account: Uuid) -> hub_client::messenger::Address {
    hub_client::messenger::Address { account, ..emils.address }
}

async fn sign_up_again(emil: &Session, person: Uuid) -> Session {
    let link: HubLink = emil.invite(person, false).await.unwrap().link.parse().unwrap();
    let found = FoundHub::from_link(&link).await.unwrap();
    found.sign_up(&link, form("anna", "Anna", "another staple")).await.unwrap()
}

async fn shared_database(hub: &TestHub, name: &str) -> PgConnection {
    match name {
        // Nobody else sees all of it.
        "hub" => connect(&role(hub.folder.path(), "admin", "hub_admin").database(name)).await,
        _ => connect(&role(hub.folder.path(), name, &format!("hub_{name}"))).await,
    }
}

async fn account_of(hub: &TestHub, person: Uuid) -> Uuid {
    let account = sqlx::query_scalar("select id from users where person_id = $1").bind(person);
    account.fetch_one(&mut shared_database(hub, "vault").await).await.unwrap()
}

async fn wait_thirty_days(hub: &TestHub, account: Uuid) {
    let earlier = "update users set removed_at = removed_at - interval '30 days' where id = $1";
    sqlx::query(earlier).bind(account).execute(&mut shared_database(hub, "vault").await).await.unwrap();
}

/// Where an account is still mentioned: every column of every table that has its id in it, its room and its login.
async fn left_of(hub: &TestHub, account: Uuid) -> Vec<String> {
    let mut found = Vec::new();
    for name in DATABASES {
        let mut database = shared_database(hub, name).await;
        let columns: Vec<(String, String, String)> = sqlx::query_as(
            "select c.table_schema::text, c.table_name::text, c.column_name::text
             from information_schema.columns c join information_schema.tables t using (table_schema, table_name)
             where c.udt_name = 'uuid' and t.table_type = 'BASE TABLE'
                 and c.table_schema not in ('pg_catalog', 'information_schema')",
        )
        .fetch_all(&mut database)
        .await
        .unwrap();
        for (schema, table, column) in columns {
            let query = format!(r#"select exists (select from "{schema}"."{table}" where "{column}" = $1)"#);
            let is_there = sqlx::query_scalar(sqlx::AssertSqlSafe(query)).bind(account).fetch_one(&mut database);
            if is_there.await.unwrap() {
                found.push(format!("{name}.{table}.{column}"));
            }
        }
    }
    let own = "select n from (select datname::text from pg_database union all select rolname::text from pg_roles) t (n)
        where n like '%' || $1 || '%'";
    let own: Vec<String> = sqlx::query_scalar(own)
        .bind(&account.simple().to_string()[18..])
        .fetch_all(&mut shared_database(hub, "vault").await)
        .await
        .unwrap();
    found.extend(own);
    found.sort();
    found
}

/// The files and folders of the hub that are named after an account. PostgreSQL looks after its own, and the password of
/// a role that is gone opens nothing.
fn files_of(folder: &Path, account: Uuid) -> Vec<PathBuf> {
    let (long, end) = (account.to_string(), account.simple().to_string()[18..].to_owned());
    let entries = std::fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path());
    entries
        .filter(|path| path.file_name().is_some_and(|name| name != "postgres"))
        .flat_map(|path| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let is_hers = !name.starts_with("database-") && (name.contains(&long) || name.contains(&end));
            let inside = if path.is_dir() && !is_hers { files_of(&path, account) } else { Vec::new() };
            is_hers.then_some(path).into_iter().chain(inside)
        })
        .collect()
}
