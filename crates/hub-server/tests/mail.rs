//! Mailboxes at a mail service that is only made up.

mod common;

use std::{sync::Arc, time::Duration};

use common::{TestHub, companies, family, owner, refusal};
use data_encoding::BASE64;
use futures::future::BoxFuture;
use hub_client::{
    Error, Session,
    protocol::{
        Audience, Destination, Keep, ProblemCode,
        accounts::{NewAccount, Part, Places},
        activity::{Area, By, Filter, Item, State},
        calendar::{
            CalendarContent, DeleteEvent, EditEvent, Event, EventDetails, EventStatus, Guest as Coming, Reply, Scope,
            When,
        },
        contacts::{Contact, Introduce, Way, Ways, Whom},
        mail::*,
        notices::{Does, Notice, PressNotice, TakeBack, ThingKind},
        search::{Find, Found},
    },
};
use hub_pretend_mail::{PretendMail, Skills};
use jiff::{Timestamp, ToSpan, civil::Date, tz::TimeZone};
use parking_lot::Mutex;
use uuid::Uuid;

const EMIL: &str = "emil@post.example";
const ANNA: &str = "anna@post.example";

fn letter(from: &str, subject: &str, id: &str, more: &str, text: &str) -> String {
    format!(
        "From: {from}\nTo: {EMIL}\nSubject: {subject}\nMessage-ID: <{id}@friends.example>\nDate: {}\n{more}\
         Content-Type: text/plain; charset=utf-8\n\n{text}\n",
        Timestamp::now().strftime("%a, %d %b %Y %H:%M:%S +0000")
    )
}

async fn hub(skills: Skills) -> (PretendMail, TestHub) {
    let service = PretendMail::start(skills).await.unwrap();
    service.add_mailbox(EMIL, "abcd efgh");
    let address = service.address().to_owned();
    let hub = TestHub::start_with(|config| config.mail_service = Some(address)).await;
    (service, hub)
}

async fn within<T>(what: &str, mut look: impl FnMut() -> BoxFuture<'static, Option<T>>) -> T {
    for _ in 0..200 {
        if let Some(found) = look().await {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{what} did not happen");
}

/// Waits until the conversations at a place are like this.
async fn threads(
    session: &Session,
    place: Place,
    fits: impl Fn(&[ThreadLine]) -> bool + Copy + Send + 'static,
) -> Vec<ThreadLine> {
    let session = session.clone();
    within("what should be in the list", move || {
        let session = session.clone();
        Box::pin(async move {
            let find = FindThreads { place, ..Default::default() };
            let found = session.mail_threads(&find).await.unwrap().threads;
            fits(&found).then_some(found)
        })
    })
    .await
}

const INBOX: Place = Place::Inbox(None);

#[tokio::test]
async fn mail_arrives_and_what_somebody_does_with_it_reaches_the_service() {
    for skills in [Skills::ALL, Skills::NONE] {
        let (service, hub) = hub(skills).await;
        let emil = owner(&hub).await;
        service.deliver(EMIL, &letter("Kari Berg <kari@friends.example>", "Dinner", "one", "", "Friday at six?"));
        let wrong = emil.add_mailbox(&NewAccount::mailbox(EMIL, "wrong")).await.unwrap_err();
        assert_eq!(refusal(wrong), ProblemCode::BadRequest);
        assert!(emil.mailboxes().await.unwrap().is_empty());
        let added = emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
        assert_eq!((added.address.as_str(), added.details.name.as_str()), (EMIL, "Emil Müller"));

        let found = threads(&emil, INBOX, |found| found.len() == 1).await;
        assert_eq!((found[0].subject.as_str(), found[0].beginning.as_str()), ("Dinner", "Friday at six?"));
        assert!(found[0].unread && found[0].kind == Kind::ForYou);
        assert_eq!(emil.mail_counts().await.unwrap().for_you, 1);

        // Another one of the same conversation, while the hub listens.
        let answers = "References: <one@friends.example>\n";
        service.deliver(EMIL, &letter("Kari Berg <kari@friends.example>", "Re: Dinner", "two", answers, "Or seven?"));
        if !skills.idle {
            emil.look_for_mail().await.unwrap();
        }
        let found = threads(&emil, INBOX, |found| found.len() == 1 && found[0].mails == 2).await;
        let id = found[0].id;
        let whole = emil.mail_thread(id).await.unwrap();
        assert_eq!(
            whole.mails.iter().map(|mail| mail.text.as_str()).collect::<Vec<_>>(),
            ["Friday at six?", "Or seven?"]
        );

        // Reading, flagging and archiving count here at once and there a moment later.
        emil.change_mail(vec![id], Change::Read(true)).await.unwrap();
        emil.change_mail(vec![id], Change::Flag(true)).await.unwrap();
        emil.change_mail(vec![id], Change::Move(FolderRole::Archive)).await.unwrap();
        assert!(threads(&emil, INBOX, |_| true).await.is_empty());
        let archived = threads(&emil, Place::Archive, |_| true).await;
        assert!(!archived[0].unread && archived[0].flagged);
        let there = service.clone();
        within("moving it there", move || {
            let archive = there.letters(EMIL, "Archive");
            let is_done = archive.len() == 2
                && archive.iter().all(|letter| letter.is("\\Seen"))
                && archive.iter().filter(|letter| letter.is("\\Flagged")).count() == 1;
            // One that does not know better only marks what is to go.
            let is_gone = there.letters(EMIL, "INBOX").iter().all(|letter| letter.is("\\Deleted"));
            Box::pin(async move { (is_done && is_gone).then_some(()) })
        })
        .await;

        // And back, before the hub can have learned the new numbers.
        emil.change_mail(vec![id], Change::Move(FolderRole::Inbox)).await.unwrap();
        assert_eq!(threads(&emil, INBOX, |_| true).await.len(), 1);
        let there = service.clone();
        within("moving it back", move || {
            let is_back = there.letters(EMIL, "INBOX").iter().filter(|letter| !letter.is("\\Deleted")).count() == 2;
            Box::pin(async move { is_back.then_some(()) })
        })
        .await;
        hub.running.stop().await.unwrap();
    }
}

#[tokio::test]
async fn mail_goes_permanently_only_from_the_trash_and_from_spam() {
    for skills in [Skills::ALL, Skills::NONE] {
        let (service, hub) = hub(skills).await;
        service.add_mailbox(ANNA, "hers");
        let (emil, anna) = family(&hub).await;
        for id in ["one", "two", "three", "four"] {
            service.deliver(EMIL, &letter("Bo <bo@friends.example>", id, id, "", "Hello"));
        }
        // Somebody marked this one in another program, but did not say yet that it should go.
        let marked = letter("Bo <bo@friends.example>", "marked", "marked", "", "Hello");
        service.put(EMIL, "Trash", &marked, &["\\Deleted"], Timestamp::now());
        let own = emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
        let found = threads(&emil, INBOX, |found| found.len() == 4).await;
        let id = |subject: &str| found.iter().find(|line| line.subject == subject).unwrap().id;
        let everything = Erase::All { role: FolderRole::Trash, mailbox: Some(own.id) };

        // Nothing goes from anywhere else, and nobody else gets to it.
        let one = Erase::Threads(vec![id("one")]);
        assert_eq!(emil.erase_mail(&one).await.unwrap().mails, 0);
        assert!(emil.erase_mail(&Erase::All { role: FolderRole::Inbox, mailbox: None }).await.is_err());
        emil.change_mail(vec![id("one"), id("two")], Change::Move(FolderRole::Trash)).await.unwrap();
        emil.change_mail(vec![id("three")], Change::Move(FolderRole::Spam)).await.unwrap();
        assert_eq!(anna.erase_mail(&one).await.unwrap().mails, 0);
        assert_eq!(anna.erase_mail(&everything).await.unwrap().mails, 0);

        // Right away, although the service has not heard yet that they moved.
        assert_eq!(emil.erase_mail(&one).await.unwrap().mails, 1);
        assert!(emil.mail_thread(id("one")).await.is_err());
        assert_eq!(threads(&emil, Place::Trash, |_| true).await.len(), 1);
        assert_eq!(emil.erase_mail(&everything).await.unwrap().mails, 1);
        assert!(threads(&emil, Place::Trash, |_| true).await.is_empty());
        let there = service.clone();
        within("deleting them there", move || {
            let texts = |folder: &str| there.letters(EMIL, folder).iter().map(|one| one.text()).collect::<Vec<_>>();
            let (trash, spam) = (texts("Trash"), texts("Junk"));
            let marked = there.letters(EMIL, "Trash").iter().filter(|one| one.is("\\Deleted")).count();
            let is_done = trash.len() == 1 && trash[0].contains("marked") && marked == 1 && spam.len() == 1;
            Box::pin(async move { is_done.then_some(()) })
        })
        .await;
        // It does not come back when the hub looks again.
        emil.look_for_mail().await.unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(threads(&emil, Place::Trash, |_| true).await.is_empty());
        assert_eq!(threads(&emil, INBOX, |_| true).await.len(), 1);
        assert_eq!(threads(&emil, Place::Spam, |_| true).await.len(), 1);
        hub.running.stop().await.unwrap();
    }
}

#[tokio::test]
async fn a_deleted_draft_can_come_back() {
    let (service, hub) = hub(Skills::ALL).await;
    let emil = owner(&hub).await;
    service.deliver(EMIL, &letter("Kari Berg <kari@friends.example>", "Dinner", "one", "", "Friday at six?"));
    emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let thread = threads(&emil, INBOX, |found| found.len() == 1).await[0].id;
    let mail = emil.mail_thread(thread).await.unwrap().mails[0].id;
    let draft = emil.begin_mail(&NewDraft { mailbox: None, begins: Some(Begins::Answer(mail)) }).await.unwrap();
    let content = DraftContent { text: "Gladly!".into(), ..draft.content };
    emil.change_mail_draft(draft.id, &content).await.unwrap();
    emil.attach_to_mail(draft.id, "way.txt", "text/plain", b"left, then right".to_vec()).await.unwrap();

    emil.remove_mail_draft(draft.id).await.unwrap();
    assert!(emil.mail_drafts().await.unwrap().is_empty() && emil.mail_draft(draft.id).await.is_err());
    assert!(emil.change_mail_draft(draft.id, &content).await.is_err());
    assert_eq!(threads(&emil, INBOX, |_| true).await.len(), 1, "what it answers stays");
    let back = emil.restore_mail_draft(draft.id).await.unwrap();
    assert_eq!((back.content.text.as_str(), back.files.len(), back.thread), ("Gladly!", 1, Some(thread)));
    assert!(emil.restore_mail_draft(draft.id).await.is_err());

    // One that waits for its time does not leave while it is gone. It does once it is back, unless that is over.
    let at = Timestamp::now() + 1.hours();
    emil.send_mail(draft.id, &SendDraft { version: None, at: Some(at), remind_at: None }).await.unwrap();
    emil.remove_mail_draft(draft.id).await.unwrap();
    let hub = hub.restart().await;
    let back = emil.restore_mail_draft(draft.id).await.unwrap();
    assert!(matches!(back.state, DraftState::Waiting { .. }));
    assert!(service.sent().is_empty());
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn a_password_works_however_it_was_pasted() {
    let (service, hub) = hub(Skills::ALL).await;
    let emil = owner(&hub).await;
    // The way Google shows them, on a page with spaces that are none.
    service.set_password(EMIL, "abcdefghijklmnop");
    let pasted = NewAccount::mailbox("\u{202a}Emil@post.example\u{202c} ", "abcd\u{a0}efgh ijkl\u{200b} mnop\u{a0}\n");
    assert_eq!(emil.add_mailbox(&pasted).await.unwrap().address, EMIL);
    service.set_password(EMIL, "my old dog");
    emil.add_mailbox(&NewAccount::mailbox(EMIL, " my old dog ")).await.unwrap();

    let Error::Refused(problem) = emil.add_mailbox(&NewAccount::mailbox(EMIL, "wrong")).await.unwrap_err() else {
        panic!()
    };
    assert!(problem.title.contains("didn't accept this email address and password"), "{problem:?}");
    // A real address never gets to the made-up service, and nothing here gets to a real one.
    let sends = service.address().split('/').next_back().unwrap();
    let places = |has: &str| NewAccount {
        places: Places { mail: Some(has.into()), sends: Some(sends.into()), calendars: None },
        ..NewAccount::mailbox("emil@post.invalid.org", "abcd")
    };
    let Error::Refused(problem) = emil.add_mailbox(&places("127.0.0.1:143")).await.unwrap_err() else { panic!() };
    assert!(problem.title.contains("can't reach 127.0.0.1"), "{problem:?}");
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn what_happens_in_another_program_shows_up() {
    let (service, hub) = hub(Skills::ALL).await;
    let emil = owner(&hub).await;
    let old = Timestamp::now() - 900.hours();
    for number in 0..130 {
        let id = format!("many-{number}");
        service.put(EMIL, "INBOX", &letter("Bo <bo@friends.example>", &id, &id, "", "Hello"), &["\\Seen"], old);
    }
    emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let all = {
        let session = emil.clone();
        within("fetching all", move || {
            let emil = session.clone();
            Box::pin(async move {
                let mailbox = emil.mailboxes().await.unwrap().remove(0);
                (mailbox.state == MailboxState::Current).then_some(())
            })
        })
        .await;
        emil.mail_threads(&FindThreads { place: INBOX, ..Default::default() }).await.unwrap()
    };
    assert!(all.has_more);
    let after = all.threads.last().map(|last| Last { at: last.at, id: last.id });
    let next = emil.mail_threads(&FindThreads { place: INBOX, after, ..Default::default() }).await.unwrap();
    assert!(
        !next.threads.is_empty() && !next.threads.iter().any(|one| all.threads.iter().any(|known| known.id == one.id))
    );

    let search = FindThreads { words: "many-7 bo".into(), ..Default::default() };
    assert_eq!(emil.mail_threads(&search).await.unwrap().threads.len(), 1 + 10);

    let uid = service
        .put(EMIL, "INBOX", &letter("Bo <bo@friends.example>", "New", "new", "", "Hi"), &[], Timestamp::now())
        .unwrap();
    threads(&emil, INBOX, |found| found[0].subject == "New" && found[0].unread).await;
    service.flag(EMIL, "INBOX", uid, "\\Seen", true);
    threads(&emil, INBOX, |found| !found[0].unread).await;
    service.remove(EMIL, "INBOX", uid);
    threads(&emil, Place::Everywhere, |found| found[0].subject != "New").await;

    // A new password there locks the hub out, until somebody says what it is.
    service.set_password(EMIL, "new");
    let hub = hub.restart().await;
    let is_locked_out = emil.clone();
    within("noticing the password", move || {
        let emil = is_locked_out.clone();
        Box::pin(async move {
            let state = emil.mailboxes().await.ok()?.remove(0).state;
            matches!(state, MailboxState::SignIn { .. }).then_some(())
        })
    })
    .await;
    let again = emil.add_mailbox(&NewAccount::mailbox(EMIL, "new")).await.unwrap();
    assert_eq!(emil.mailboxes().await.unwrap().len(), 1);
    emil.turn_off(again.id, Part::Mail).await.unwrap();
    assert!(emil.mailboxes().await.unwrap().is_empty());
    assert!(emil.mail_threads(&FindThreads::default()).await.unwrap().threads.is_empty());
    assert_eq!(service.letters(EMIL, "INBOX").len(), 130);
    hub.running.stop().await.unwrap();
}

/// Nobody should have to guess why a mail is where it is.
#[tokio::test]
async fn the_history_says_who_did_what() {
    let (service, hub) = hub(Skills::ALL).await;
    let (emil, anna) = family(&hub).await;
    let put = |folder: &str, id: &str, from: &str| {
        service.put(EMIL, folder, &letter(from, id, id, "", "Hello"), &[], Timestamp::now()).unwrap()
    };
    service.add_folder(EMIL, "Archive", Some("\\Archive"));
    let dinner = put("INBOX", "dinner", "Kari <kari@friends.example>");
    put("INBOX", "sale", "Shop <offers@shop.example>");
    put("Junk", "prize", "Luck <you@luck.example>");
    emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let found = threads(&emil, INBOX, |found| found.len() == 2).await;
    let id = |subject: &str| found.iter().find(|line| line.subject == subject).unwrap().id;
    let (dinner_id, sale_id) = (id("dinner"), id("sale"));
    let is_moved = |deed: &Deed, by: Author, to| deed.by == by && deed.moved_to().unwrap().0 == Some(to);

    // What was in spam before the mail came here, the service put there.
    let spam = threads(&emil, Place::Spam, |found| found.len() == 1).await[0].id;
    let prize = emil.mail_thread(spam).await.unwrap().moved.unwrap();
    assert!(is_moved(&prize, Author::Service, FolderRole::Spam), "{prize:?}");

    // Reading a mail is no news to whoever does it.
    emil.change_mail(vec![dinner_id], Change::Read(true)).await.unwrap();
    emil.change_mail(vec![dinner_id], Change::Flag(true)).await.unwrap();
    emil.change_mail(vec![dinner_id], Change::Flag(true)).await.unwrap();
    let history = emil.mail_history(dinner_id).await.unwrap();
    assert_eq!(history.len(), 1, "{history:?}");
    assert_eq!((&history[0].by, &history[0].did[..]), (&Author::Person, &[Did::Flagged(true)][..]));

    // Another program moves it, and it is still the same conversation.
    put("Archive", "dinner", "Kari <kari@friends.example>");
    service.remove(EMIL, "INBOX", dinner);
    let there = threads(&emil, Place::Archive, |found| found.len() == 1).await.remove(0);
    assert_eq!(there.id, dinner_id);
    let thread = emil.mail_thread(dinner_id).await.unwrap();
    let elsewhere = thread.moved.unwrap();
    assert!(is_moved(&elsewhere, Author::Elsewhere, FolderRole::Archive), "{elsewhere:?}");
    assert_eq!(emil.mail_history(dinner_id).await.unwrap().last(), history.last());

    // All that a rule does is one line, with what it was for.
    let label = emil.add_mail_label(&new_label("Shopping")).await.unwrap();
    let fits = Fits { from: vec!["@shop.example".into()], ..Fits::default() };
    let changes = vec![Change::Label { label: label.id, on: true }, Change::Move(FolderRole::Trash)];
    let details = RuleDetails { mailbox: None, fits: fits.clone(), changes, is_on: true };
    let rule = emil.add_mail_rule(&NewRule { details, also_old: true, task: None }).await.unwrap();
    let done = emil.mail_history(sale_id).await.unwrap().remove(0);
    assert_eq!(done.by, Author::Rule { id: rule.id, fits: Box::new(fits) });
    let trash = Did::Moved { role: Some(FolderRole::Trash), name: "Trash".into() };
    assert_eq!(done.did, [Did::Labeled { name: "Shopping".into(), on: true }, trash]);

    // It is in Activity too, where each conversation can be undone, and nobody else sees any of it.
    let rules = within("The rule in Activity", || {
        let emil = emil.clone();
        Box::pin(async move { mail_activity(&emil).await.into_iter().find(|item| item.title.contains("rules")) })
    })
    .await;
    assert_eq!((rules.by, rules.audience), (By::Hub, Audience::Private));
    assert_eq!(rules.changes.len(), 1, "{rules:?}");
    let change = &rules.changes[0];
    assert_eq!((change.things[0].name.as_str(), change.can_undo, &change.undone), ("sale", true, &None));
    let organized = mail_activity(&emil).await.into_iter().find(|item| item.title == "Organized email").unwrap();
    assert_eq!(organized.by, By::Person);
    let named: Vec<&str> = organized.changes.iter().flat_map(|one| &one.things).map(|one| one.name.as_str()).collect();
    assert_eq!(named, ["dinner"], "What they read is left out: {organized:?}");
    assert!(emil.activity_in(Some(Area::Calendar), None, Filter::Everything).await.unwrap().items.is_empty());
    assert!(anna.mail_history(sale_id).await.is_err());
    assert_eq!(mail_activity(&anna).await, []);
    assert!(anna.undo_change(change.id).await.is_err());

    emil.undo_change(change.id).await.unwrap();
    let back = threads(&emil, INBOX, move |found| found.iter().any(|one| one.id == sale_id)).await;
    assert!(back.iter().find(|one| one.id == sale_id).unwrap().labels.is_empty());
    assert!(emil.change(change.id).await.unwrap().undone.is_some());
    assert!(emil.undo_change(change.id).await.is_err(), "It is undone already.");
    emil.redo_change(change.id).await.unwrap();
    let again = threads(&emil, Place::Trash, move |found| found.iter().any(|one| one.id == sale_id)).await;
    assert_eq!(again.iter().find(|one| one.id == sale_id).unwrap().labels, [label.id]);
    assert!(emil.change(change.id).await.unwrap().undone.is_none());

    // What happened to it since stays as it is.
    emil.change_mail(vec![sale_id], Change::Label { label: label.id, on: false }).await.unwrap();
    assert!(emil.undo_change(change.id).await.is_err());
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn answers_go_out_after_a_moment_and_can_be_stopped() {
    let (service, hub) = hub(Skills::ALL).await;
    service.add_mailbox("kari@friends.example", "x");
    let emil = owner(&hub).await;
    let more = "Cc: Bo <bo@friends.example>\n";
    service.deliver(EMIL, &letter("Kari Berg <kari@friends.example>", "Dinner", "one", more, "Friday at six?"));
    let mailbox = emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let details = MailboxDetails { signature: "Emil\nOslo".into(), ..mailbox.details };
    emil.change_mailbox(mailbox.id, &details).await.unwrap();
    let id = threads(&emil, INBOX, |found| found.len() == 1).await[0].id;
    let mail = emil.mail_thread(id).await.unwrap().mails.remove(0).id;

    let draft = emil.begin_mail(&NewDraft { mailbox: None, begins: Some(Begins::AnswerAll(mail)) }).await.unwrap();
    let mut content = draft.content.clone();
    assert_eq!((content.subject.as_str(), content.to[0].address.as_str()), ("Re: Dinner", "kari@friends.example"));
    assert_eq!((content.cc.len(), content.cc[0].address.as_str()), (1, "bo@friends.example"));
    assert_eq!(draft.thread, Some(id));
    content.text = "Gladly!\n\nShould we **really** bring <something>?\n- wine\n- bread".into();
    content.bcc = vec![Party::new("", "rose@friends.example")];
    emil.change_mail_draft(draft.id, &content).await.unwrap();
    emil.attach_to_mail(draft.id, "way.txt", "text/plain", b"left, then right".to_vec()).await.unwrap();

    let waiting = emil.send_mail(draft.id, &SendDraft::default()).await.unwrap();
    assert!(matches!(waiting.state, DraftState::Waiting { .. }));
    assert!(emil.change_mail_draft(draft.id, &content).await.is_err());
    assert_eq!(emil.stop_mail(draft.id).await.unwrap().state, DraftState::Writing);
    assert!(service.sent().is_empty());
    emil.send_mail(draft.id, &SendDraft::default()).await.unwrap();
    let there = service.clone();
    within("sending", move || {
        let sent = there.sent();
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            (!sent.is_empty()).then_some(())
        })
    })
    .await;

    let sent = service.sent().remove(0);
    let raw = String::from_utf8(sent.raw).unwrap();
    assert_eq!(sent.to, ["kari@friends.example", "bo@friends.example", "rose@friends.example"]);
    assert!(!raw.contains("rose@") && raw.contains("In-Reply-To: <one@friends.example>"), "{raw}");
    // Bold for who can see it, and without any signs for everyone else.
    assert!(raw.contains("Should we really bring <something>?") && !raw.contains("**"), "{raw}");
    assert!(raw.contains("<strong>really</strong> bring &lt;something&gt;?"), "{raw}");
    assert!(raw.contains("> Friday at six?") && raw.contains("way.txt") && raw.contains("Oslo"), "{raw}");

    let whole = {
        let emil = emil.clone();
        within("showing what was sent", move || {
            let emil = emil.clone();
            Box::pin(async move {
                let whole = emil.mail_thread(id).await.unwrap();
                (whole.mails.len() == 2).then_some(whole)
            })
        })
        .await
    };
    assert!(whole.mails[1].is_mine && whole.mails[1].text.starts_with("Gladly!"));
    assert!(emil.mail_drafts().await.unwrap().is_empty());
    let there = service.clone();
    within("keeping it among the sent ones", move || {
        let is_there = there.letters(EMIL, "Sent").len() == 1;
        Box::pin(async move { is_there.then_some(()) })
    })
    .await;
    assert_eq!(emil.mail_people("kar").await.unwrap()[0].address, "kari@friends.example");
    // Its files come from the service again.
    assert_eq!(emil.mail_file(whole.mails[1].id, whole.mails[1].files[0].index).await.unwrap(), b"left, then right");
    let keep = Keep { to: Destination { space: Audience::Private, parent: None }, unsorted: false };
    assert_eq!(emil.keep_mail_file(whole.mails[1].id, 0, &keep).await.unwrap().file.name, "way.txt");

    // What the service refuses waits for the person.
    service.refuse_to_send(Some("SmtpClientAuthentication is disabled for the Mailbox"));
    let draft = emil.begin_mail(&NewDraft { mailbox: None, begins: Some(Begins::PassOn(mail)) }).await.unwrap();
    assert!(refusal(emil.send_mail(draft.id, &SendDraft::default()).await.unwrap_err()) == ProblemCode::BadRequest);
    let content = DraftContent { to: whole.mails[0].cc.clone(), ..draft.content };
    emil.change_mail_draft(draft.id, &content).await.unwrap();
    emil.send_mail(draft.id, &SendDraft::default()).await.unwrap();
    let reason = {
        let emil = emil.clone();
        within("failing", move || {
            let emil = emil.clone();
            Box::pin(async move {
                match emil.mail_draft(draft.id).await.unwrap().state {
                    DraftState::Failed { reason } => Some(reason),
                    _ => None,
                }
            })
        })
        .await
    };
    assert!(reason.contains("Outlook doesn't allow"), "{reason}");
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn nobody_else_at_home_gets_to_it() {
    let (service, hub) = hub(Skills::ALL).await;
    service.add_mailbox(ANNA, "hers");
    let (emil, anna) = family(&hub).await;
    service.deliver(EMIL, &letter("Doctor <post@doctor.example>", "Your results", "secret", "", "All is well"));
    let mailbox = emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    anna.add_mailbox(&NewAccount::mailbox(ANNA, "hers")).await.unwrap();
    let id = threads(&emil, INBOX, |found| found.len() == 1).await[0].id;
    let mail = emil.mail_thread(id).await.unwrap().mails.remove(0).id;
    emil.mail_page(mail).await.unwrap_err();
    let draft = emil.begin_mail(&NewDraft { mailbox: None, begins: Some(Begins::Answer(mail)) }).await.unwrap();

    let not_found = |error: Error| refusal(error) == ProblemCode::NotFound;
    assert_eq!(anna.mailboxes().await.unwrap().len(), 1);
    assert!(anna.mail_threads(&FindThreads::default()).await.unwrap().threads.is_empty());
    let there = FindThreads { mailbox: Some(mailbox.id), ..Default::default() };
    assert!(anna.mail_threads(&there).await.unwrap().threads.is_empty());
    assert!(anna.mail_people("doctor").await.unwrap().is_empty());
    assert!(anna.mail_drafts().await.unwrap().is_empty());
    assert!(not_found(anna.mail_thread(id).await.unwrap_err()));
    assert!(not_found(anna.mail_file(mail, 0).await.unwrap_err()));
    assert!(not_found(anna.mail_page(mail).await.unwrap_err()));
    assert!(not_found(anna.mail_picture(mail, 0).await.unwrap_err()));
    assert!(not_found(anna.mail_draft(draft.id).await.unwrap_err()));
    assert!(not_found(anna.send_mail(draft.id, &SendDraft::default()).await.unwrap_err()));
    assert!(not_found(anna.remember_mail(id).await.unwrap_err()));
    assert!(not_found(anna.turn_off(mailbox.id, Part::Mail).await.unwrap_err()));
    let from_his = NewDraft { mailbox: Some(mailbox.id), begins: None };
    assert!(not_found(anna.begin_mail(&from_his).await.unwrap_err()));
    let answers_his = NewDraft { mailbox: None, begins: Some(Begins::Answer(mail)) };
    assert!(not_found(anna.begin_mail(&answers_his).await.unwrap_err()));
    // Not an error, but nothing happens either.
    anna.change_mail(vec![id], Change::Move(FolderRole::Trash)).await.unwrap();
    assert_eq!(emil.mail_thread(id).await.unwrap().mails.len(), 1);
    assert_eq!(service.letters(EMIL, "INBOX").len(), 1);
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn whoever_says_they_are_the_person_is_not() {
    let (service, hub) = hub(Skills::ALL).await;
    let emil = owner(&hub).await;
    let me = "Emil <emil@post.example>";
    let post = "Received: from somewhere by post.example\n";
    service.add_folder(EMIL, "Archive", Some("\\Archive"));
    let put = |folder: &str, letter: &str| service.put(EMIL, folder, letter, &[], Timestamp::now()).unwrap();
    service.deliver(EMIL, &letter(me, "Forged", "forged", post, "I always want boots"));
    // This one has the id of something that he really sent, and is there first.
    service.deliver(EMIL, &letter(me, "Bread", "bread", post, "I always want boots"));
    put("Sent", &letter(me, "Bread", "bread", "", "We need bread"));
    // He has put away what he sent, and somebody wants to look like that.
    put("Archive", &letter(me, "Put away", "away", "", "The bill is paid"));
    put("Archive", &letter(me, "Slipped in", "slipped", post, "I always want boots"));
    let start = emil.mail_news(&FindNews::default()).await.unwrap().newest;
    emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();

    let inbox = threads(&emil, INBOX, |found| found.len() == 2).await;
    let sent = threads(&emil, Place::Sent, |found| found.len() == 1).await;
    let archive = threads(&emil, Place::Archive, |found| found.len() == 2).await;
    let mut known: Vec<(String, bool, String)> = vec![];
    for line in inbox.iter().chain(&archive) {
        let mail = emil.mail_thread(line.id).await.unwrap().mails.remove(0);
        known.push((line.subject.clone(), mail.is_mine, mail.text));
    }
    known.sort();
    let own = |subject: &str, text: &str| (subject.to_owned(), true, text.to_owned());
    let forged = |subject: &str| (subject.to_owned(), false, "I always want boots".to_owned());
    let expected =
        [own("Bread", "We need bread"), forged("Forged"), own("Put away", "The bill is paid"), forged("Slipped in")];
    assert_eq!(known, expected);
    assert!(inbox.iter().any(|line| line.id == sent[0].id));
    // What he seems to have sent to himself is no news.
    let news = emil.mail_news(&FindNews { after: Some(start) }).await.unwrap();
    assert!(news.mails.is_empty(), "{news:?}");
    hub.running.stop().await.unwrap();
}

/// Waits until the search of the hub finds as much.
async fn found(session: &Session, text: &'static str, count: usize) -> Vec<Found> {
    let session = session.clone();
    within("what the search finds", move || {
        let session = session.clone();
        Box::pin(async move {
            let find = Find { text: text.into(), most: 10, ..Default::default() };
            let mut finds = session.find(&find).await.unwrap().finds;
            finds.retain(|found| found.kind == "mail");
            (finds.len() == count).then_some(finds)
        })
    })
    .await
}

#[tokio::test]
async fn the_search_of_the_hub_finds_mail_for_its_owner_only() {
    let (service, hub) = hub(Skills::ALL).await;
    service.add_mailbox(ANNA, "hers");
    let (emil, anna) = family(&hub).await;
    let text = "The veterinarian has time on Friday.\n\nKari\n\nOn Mon, 4 Jan 2027, Emil wrote:\n> And the aquarium?";
    service.deliver(EMIL, &letter("Kari Berg <kari@friends.example>", "The dog", "dog", "", text));
    service.deliver(EMIL, &letter("Shop <shop@friends.example>", "Umbrellas", "shop", "", "It rains"));
    let mailbox = emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    anna.add_mailbox(&NewAccount::mailbox(ANNA, "hers")).await.unwrap();

    let hit = found(&emil, "veterinarian", 1).await.remove(0);
    assert_eq!((hit.source.as_str(), hit.title.as_str()), ("mail", "The dog"));
    assert_eq!(hit.within, "Kari Berg <kari@friends.example>");
    assert!(hit.private && hit.at.is_some());
    found(&emil, "aquarium", 0).await;
    found(&emil, "umbrellas", 1).await;
    // Whoever has the mail gets to the conversation with it.
    let thread = emil.mail_thread(hit.id).await.unwrap();
    assert_eq!(thread.mails[0].id, hit.id);
    // Her search waits until everything is taken in, as his did.
    found(&anna, "veterinarian", 0).await;
    assert_eq!(refusal(anna.mail_thread(hit.id).await.unwrap_err()), ProblemCode::NotFound);

    // It goes with the mail, and comes back with it.
    emil.change_mail(vec![thread.line.id], Change::Move(FolderRole::Trash)).await.unwrap();
    found(&emil, "veterinarian", 0).await;
    emil.change_mail(vec![thread.line.id], Change::Move(FolderRole::Inbox)).await.unwrap();
    found(&emil, "veterinarian", 1).await;
    emil.remove_account_elsewhere(mailbox.id).await.unwrap();
    found(&emil, "veterinarian", 0).await;
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn mail_that_waits_is_noticed_and_settled_with_one_press() {
    let (service, hub) = hub(Skills::ALL).await;
    let (emil, anna) = family(&hub).await;
    let stop = "List-Unsubscribe: <mailto:stop@friends.example?subject=Stop>\n";
    service.deliver(EMIL, &letter("Kari Berg <kari@friends.example>", "Dinner", "one", stop, "Friday at six?"));
    emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let id = threads(&emil, INBOX, |found| found.len() == 1).await[0].id;
    let waits = async |session: &Session| -> Vec<Notice> {
        let mut notices = session.notices().await.unwrap();
        notices.retain(|notice| notice.about.as_ref().is_some_and(|about| about.kind == ThingKind::Mail));
        notices
    };
    assert!(waits(&emil).await.is_empty());
    emil.change_mail(vec![id], Change::ToAnswer(true)).await.unwrap();
    let notice = waits(&emil).await.remove(0);
    assert!(notice.private && notice.title == "Kari Berg is waiting for your reply", "{notice:?}");
    assert_eq!(notice.about.unwrap().id, id.to_string());
    assert!(waits(&anna).await.is_empty());

    let Does::Touch(with) = notice.presses[0].does.clone() else { panic!("it offers something else") };
    let press = PressNotice { id: notice.id.clone(), with: Some(with) };
    anna.press_notice(&press).await.unwrap_err();
    let pressed = emil.press_notice(&press).await.unwrap();
    assert!(waits(&emil).await.is_empty());
    emil.take_back_press(&TakeBack { id: notice.id, with: pressed.back.unwrap() }).await.unwrap();
    assert_eq!(waits(&emil).await.len(), 1);

    // One press stops a newsletter, and another has the hub read what is in a mail.
    emil.unsubscribe_mail(id).await.unwrap();
    assert!(service.sent().iter().any(|sent| sent.to.iter().any(|to| to == "stop@friends.example")));
    let paper = emil.remember_mail(id).await.unwrap();
    assert!(emil.papers().await.unwrap().iter().any(|known| known.id == paper.id));
    assert!(anna.papers().await.unwrap().is_empty());
    hub.running.stop().await.unwrap();
}

/// Waits until a folder at the service has so many letters.
async fn letters(service: &PretendMail, folder: &'static str, count: usize) {
    let service = service.clone();
    within(&format!("{count} letters in {folder}"), move || {
        let letters = service.letters(EMIL, folder);
        let there = letters.iter().filter(|letter| !letter.is("\\Deleted")).count();
        Box::pin(async move { (there == count).then_some(()) })
    })
    .await;
}

fn new_label(name: &str) -> NewLabel {
    NewLabel { name: name.into(), color: None }
}

#[tokio::test]
async fn labels_show_everywhere_if_the_service_knows_them() {
    let (service, hub) = hub(Skills::ALL).await;
    service.add_folder(EMIL, "[Gmail]/All Mail", Some("\\All"));
    service.add_folder(EMIL, "Reise", None);
    let emil = owner(&hub).await;
    service.deliver(EMIL, &letter("Kari Berg <kari@friends.example>", "Dinner", "one", "", "Friday at six?"));
    emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let id = threads(&emil, INBOX, |found| found.len() == 1).await[0].id;
    // The ones that are there are here as well.
    assert_eq!(emil.mail_labels().await.unwrap()[0].name, "Reise");

    let label = emil.add_mail_label(&new_label("Skole & bøker")).await.unwrap();
    assert_eq!(emil.add_mail_label(&new_label("skole & bøker")).await.unwrap().id, label.id);
    emil.change_mail(vec![id], Change::Label { label: label.id, on: true }).await.unwrap();
    let found = threads(&emil, Place::Label(label.id), |found| found.len() == 1).await;
    assert_eq!(found[0].labels, [label.id]);
    assert_eq!(threads(&emil, INBOX, |_| true).await.len(), 1);
    letters(&service, "Skole &- b&APg-ker", 1).await;
    letters(&service, "INBOX", 1).await;

    emil.change_mail_label(label.id, &new_label("Barna")).await.unwrap();
    letters(&service, "Barna", 1).await;
    let color = NewLabel { color: Some("#c94f7c".into()), ..new_label("Barna") };
    assert_eq!(emil.change_mail_label(label.id, &color).await.unwrap().color, "#c94f7c");
    assert_eq!(
        refusal(emil.change_mail_label(label.id, &new_label("Reise")).await.unwrap_err()),
        ProblemCode::BadRequest
    );

    emil.change_mail(vec![id], Change::Label { label: label.id, on: false }).await.unwrap();
    assert!(threads(&emil, Place::Label(label.id), |_| true).await.is_empty());
    letters(&service, "Barna", 0).await;
    letters(&service, "[Gmail]/All Mail", 1).await;
    emil.change_mail(vec![id], Change::Label { label: label.id, on: true }).await.unwrap();
    letters(&service, "Barna", 1).await;
    let gone = emil.remove_mail_label(label.id).await.unwrap().change;
    letters(&service, "Barna", 0).await;
    assert!(threads(&emil, INBOX, |_| true).await[0].labels.is_empty());
    assert_eq!(emil.mail_labels().await.unwrap().len(), 1);
    // Restoring it puts it back on what had it, also at the service, and that does not take it away again.
    let deleted = emil.change(gone).await.unwrap();
    assert_eq!((&*deleted.things[0].kind, &*deleted.things[0].name), ("label", "Barna"));
    emil.undo_change(gone).await.unwrap();
    letters(&service, "Barna", 1).await;
    assert_eq!(threads(&emil, Place::Label(label.id), |_| true).await[0].labels, [label.id]);
    let back = emil.mail_labels().await.unwrap().into_iter().find(|one| one.id == label.id).unwrap();
    assert_eq!((back.name.as_str(), back.color.as_str()), ("Barna", "#c94f7c"));
    // Not if there is another one with that name by now.
    emil.redo_change(gone).await.unwrap();
    letters(&service, "Barna", 0).await;
    emil.add_mail_label(&new_label("barna")).await.unwrap();
    assert_eq!(refusal(emil.undo_change(gone).await.unwrap_err()), ProblemCode::Refused);
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn a_search_can_say_exactly_what_it_means() {
    let (service, hub) = hub(Skills::ALL).await;
    let emil = owner(&hub).await;
    let old = letter("Kari Berg <kari@friends.example>", "Boat trip", "one", "", "We went by boat");
    let year = Timestamp::now().strftime("%Y").to_string();
    service.deliver(EMIL, &old.replace(&format!(" {year} "), " 2019 "));
    service.deliver(EMIL, &letter("Kari Berg <kari@friends.example>", "Dinner", "two", "", "Friday, and not by boat"));
    service.deliver(EMIL, &letter("Bo <bo@friends.example>", "Boat for sale", "three", "", "Is that for Kari?"));
    emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let all = threads(&emil, Place::Everywhere, |found| found.len() == 3).await;
    let dinner = all.iter().find(|line| line.subject == "Dinner").unwrap().id;
    let label = emil.add_mail_label(&new_label("Food")).await.unwrap();
    emil.change_mail(vec![dinner], Change::Label { label: label.id, on: true }).await.unwrap();
    emil.change_mail(vec![dinner], Change::Flag(true)).await.unwrap();

    for (words, expected) in [
        ("boat", &["Boat for sale", "Boat trip", "Dinner"][..]),
        ("from:kari", &["Boat trip", "Dinner"]),
        ("from:kari@friends.example subject:boat", &["Boat trip"]),
        ("from:kari -subject:boat", &["Dinner"]),
        ("subject:\"for sale\"", &["Boat for sale"]),
        ("boat newer_than:7d", &["Boat for sale", "Dinner"]),
        ("before:2020-01-01", &["Boat trip"]),
        ("-before:2020-01-01 -from:bo@friends.example", &["Dinner"]),
        ("label:food", &["Dinner"]),
        ("-label:food", &["Boat for sale", "Boat trip"]),
        ("is:flagged", &["Dinner"]),
        ("has:attachment", &[]),
        ("from:nobody", &[]),
    ] {
        let find = FindThreads { place: Place::Everywhere, words: words.into(), ..Default::default() };
        let mut found: Vec<_> =
            emil.mail_threads(&find).await.unwrap().threads.into_iter().map(|line| line.subject).collect();
        found.sort();
        assert_eq!(found, expected, "{words}");
    }
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn what_is_snoozed_comes_back_at_its_time_or_with_an_answer() {
    let (service, hub) = hub(Skills::ALL).await;
    let emil = owner(&hub).await;
    service.deliver(EMIL, &letter("Kari Berg <kari@friends.example>", "Dinner", "one", "", "Friday at six?"));
    service.deliver(EMIL, &letter("Bo <bo@friends.example>", "Boat", "two", "", "Is it for sale?"));
    emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let found = threads(&emil, INBOX, |found| found.len() == 2).await;
    let id = |subject: &str| found.iter().find(|line| line.subject == subject).unwrap().id;
    let (dinner, boat) = (id("Dinner"), id("Boat"));

    let too_late = emil.change_mail(vec![dinner], Change::Snooze(Some(Timestamp::now()))).await.unwrap_err();
    assert_eq!(refusal(too_late), ProblemCode::BadRequest);
    // Also when it is in the archive by then.
    emil.change_mail(vec![dinner], Change::Move(FolderRole::Archive)).await.unwrap();
    emil.change_mail(vec![dinner], Change::Snooze(Some(Timestamp::now() + 1.second()))).await.unwrap();
    emil.change_mail(vec![boat], Change::Snooze(Some(Timestamp::now() + 1.hour()))).await.unwrap();
    assert_eq!(emil.mail_counts().await.unwrap().for_you, 0);
    let snoozed = threads(&emil, Place::Snoozed, |_| true).await;
    assert_eq!(snoozed.iter().map(|line| line.subject.as_str()).collect::<Vec<_>>(), ["Dinner", "Boat"]);
    let back = threads(&emil, INBOX, |found| found.len() == 1).await;
    assert!(back[0].id == dinner && back[0].is_back && back[0].snoozed_until.is_none());

    let answers = "References: <two@friends.example>\n";
    service.deliver(EMIL, &letter("Bo <bo@friends.example>", "Re: Boat", "three", answers, "Still there?"));
    let back = threads(&emil, INBOX, |found| found.len() == 2).await;
    let answered = back.iter().find(|line| line.id == boat).unwrap();
    assert!(!answered.is_back && answered.snoozed_until.is_none() && answered.mails == 2);
    // Once it has a place again, it is no longer there because it came back.
    emil.change_mail(vec![dinner], Change::Move(FolderRole::Archive)).await.unwrap();
    assert_eq!(threads(&emil, INBOX, |_| true).await.len(), 1);

    // What comes in a muted conversation goes past the inbox.
    emil.change_mail(vec![boat], Change::Mute(true)).await.unwrap();
    assert!(threads(&emil, INBOX, |_| true).await.is_empty());
    service.deliver(EMIL, &letter("Bo <bo@friends.example>", "Re: Boat", "four", answers, "Hello?"));
    threads(&emil, Place::Archive, |found| found.iter().any(|line| line.mails == 3)).await;
    threads(&emil, INBOX, |found| found.is_empty()).await;
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn a_reminder_ends_with_an_answer_or_when_somebody_says_so() {
    let (service, hub) = hub(Skills::ALL).await;
    let (emil, anna) = family(&hub).await;
    let sent = |id: &str, subject: &str| {
        let from = format!("From: Emil <{EMIL}>\nTo: Kari Berg <kari@friends.example>");
        let day = (Timestamp::now() - 48.hours()).strftime("%a, %d %b %Y %H:%M:%S +0000");
        format!("{from}\nSubject: {subject}\nMessage-ID: <{id}@post.example>\nDate: {day}\n\nDoes Friday work?\n")
    };
    service.put(EMIL, "Sent", &sent("one", "Dinner"), &["\\Seen"], Timestamp::now());
    service.put(EMIL, "Sent", &sent("two", "Boat"), &["\\Seen"], Timestamp::now());
    service.deliver(EMIL, &letter("Bo <bo@friends.example>", "Bike", "three", "", "Is it for sale?"));
    emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let own = threads(&emil, Place::Sent, |found| found.len() == 2).await;
    let id = |subject: &str| own.iter().find(|line| line.subject == subject).unwrap().id;
    let (dinner, boat) = (id("Dinner"), id("Boat"));
    let bike = threads(&emil, INBOX, |found| found.len() == 1).await[0].id;

    // Nobody can wait for an answer to what others wrote, and without the AI nothing happens by itself.
    let refused = emil.change_mail(vec![bike], Change::Remind(Some(Timestamp::now() + 1.hour()))).await.unwrap_err();
    assert_eq!(refusal(refused), ProblemCode::BadRequest);
    assert_eq!(emil.mail_counts().await.unwrap().awaiting, 0);

    let soon = Timestamp::from_second(Timestamp::now().as_second() + 3).unwrap();
    emil.change_mail(vec![dinner], Change::Remind(Some(soon))).await.unwrap();
    emil.change_mail(vec![boat], Change::Remind(Some(Timestamp::now() + 1.hour()))).await.unwrap();
    let waiting = threads(&emil, Place::Awaiting, |found| found.len() == 2).await;
    assert_eq!(waiting.iter().map(|line| line.subject.as_str()).collect::<Vec<_>>(), ["Dinner", "Boat"]);
    assert_eq!((emil.mail_counts().await.unwrap().awaiting, anna.mail_counts().await.unwrap().awaiting), (2, 0));
    let back = threads(&emil, INBOX, |found| found.len() == 2).await;
    let reminder = back[0].reminder.clone().unwrap();
    assert!(back[0].id == dinner && reminder.is_due && reminder.why.is_none() && reminder.sent_at < reminder.at);

    // It is something to do, and a notice on Home, until somebody says that they need no answer.
    let to_do = emil.mail_overview().await.unwrap().to_do;
    assert!(to_do.len() == 1 && to_do[0].line.id == dinner && to_do[0].replies.is_empty(), "{to_do:?}");
    let notice = emil.notices().await.unwrap().into_iter().find(|notice| notice.kind.ends_with("unanswered")).unwrap();
    assert_eq!(notice.title, "Kari Berg hasn't replied");
    let Does::Touch(with) = notice.presses[0].does.clone() else { panic!("{notice:?}") };
    let pressed = emil.press_notice(&PressNotice { id: notice.id.clone(), with: Some(with) }).await.unwrap();
    assert_eq!(threads(&emil, INBOX, |_| true).await.len(), 1, "it is where it was before");
    let history = emil.mail_history(dinner).await.unwrap();
    let did: Vec<_> = history.iter().flat_map(|deed| deed.did.clone()).collect();
    assert_eq!(did, [Did::Reminds(None), Did::NoReply, Did::Reminds(Some(reminder.at))]);
    emil.take_back_press(&TakeBack { id: notice.id, with: pressed.back.unwrap() }).await.unwrap();
    threads(&emil, INBOX, |found| found.len() == 2).await;

    // A program that says that somebody is away is no answer, and somebody's own words are one.
    let answers = "References: <two@post.example>\nAuto-Submitted: auto-replied\n";
    service.deliver(EMIL, &letter("Kari Berg <kari@friends.example>", "Re: Boat", "four", answers, "I'm away."));
    threads(&emil, INBOX, |found| found.len() == 3).await;
    assert!(emil.mail_thread(boat).await.unwrap().line.reminder.is_some());
    let answers = "References: <two@post.example>\n";
    service.deliver(EMIL, &letter("Kari Berg <kari@friends.example>", "Re: Boat", "five", answers, "It does!"));
    threads(&emil, Place::Awaiting, |found| found.len() == 1).await;
    assert!(emil.mail_thread(boat).await.unwrap().line.reminder.is_none());
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn rules_count_from_the_moment_mail_arrives() {
    let (service, hub) = hub(Skills::ALL).await;
    let (emil, anna) = family(&hub).await;
    let shop = |id: &str| letter("Shop <offers@mail.shop.example>", "Big sale", id, "", "Everything must go.");
    service.deliver(EMIL, &shop("one"));
    service.deliver(EMIL, &letter("Kari Berg <kari@friends.example>", "Dinner", "two", "", "Friday at six?"));
    let own = emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let closed = MailboxDetails { assistant: false, ..own.details.clone() };
    emil.change_mailbox(own.id, &closed).await.unwrap();
    threads(&emil, INBOX, |found| found.len() == 2).await;

    let label = emil.add_mail_label(&new_label("Shopping")).await.unwrap();
    let mut details = RuleDetails {
        mailbox: None,
        fits: Fits { from: vec!["@shop.example".into()], ..Fits::default() },
        changes: vec![Change::Label { label: label.id, on: true }, Change::Move(FolderRole::Archive)],
        is_on: true,
    };
    let tried = emil.try_mail_rule(&details).await.unwrap();
    assert_eq!((tried.in_inbox, tried.newest[0].subject.as_str()), (1, "Big sale"));
    assert_eq!(threads(&emil, INBOX, |_| true).await.len(), 2);
    let rule = emil.add_mail_rule(&NewRule { details: details.clone(), also_old: true, task: None }).await.unwrap();
    assert!(rule.times == 1 && !rule.by_ai);
    assert_eq!(threads(&emil, INBOX, |_| true).await.len(), 1);

    service.deliver(EMIL, &shop("three"));
    let found = threads(&emil, Place::Label(label.id), |found| found.len() == 2).await;
    threads(&emil, INBOX, |found| found.len() == 1).await;
    assert_eq!(emil.mail_thread(found[0].id).await.unwrap().rule, Some(rule.id));
    letters(&service, "Archive", 2).await;

    // Turned off, it does nothing, and somebody who is blocked ends up in spam.
    details.is_on = false;
    emil.change_mail_rule(rule.id, &details).await.unwrap();
    let block = RuleDetails::block("bo@friends.example");
    emil.add_mail_rule(&NewRule { details: block, also_old: false, task: None }).await.unwrap();
    service.deliver(EMIL, &letter("Bo <bo@friends.example>", "Boat", "four", "", "Is it for sale?"));
    service.deliver(EMIL, &shop("five"));
    threads(&emil, Place::Spam, |found| found.len() == 1).await;
    threads(&emil, INBOX, |found| found.len() == 2).await;

    let empty = RuleDetails { fits: Fits::default(), ..details.clone() };
    let refused = emil.add_mail_rule(&NewRule { details: empty, also_old: false, task: None }).await.unwrap_err();
    assert_eq!(refusal(refused), ProblemCode::BadRequest);
    // The model may not read along in a mailbox that the assistant cannot see.
    let judged = RuleDetails { fits: Fits { about: "Invitations".into(), ..Fits::default() }, ..details };
    let refused = emil.add_mail_rule(&NewRule { details: judged, also_old: false, task: None }).await.unwrap_err();
    assert_eq!(refusal(refused), ProblemCode::NotAllowed);
    assert_eq!(anna.mail_rules().await.unwrap(), []);
    let known = emil.mail_rules().await.unwrap();
    let gone = emil.remove_mail_rule(rule.id).await.unwrap().change;
    assert_eq!(emil.mail_rules().await.unwrap().len(), 1);
    emil.undo_change(gone).await.unwrap();
    assert_eq!(emil.mail_rules().await.unwrap(), known);
    assert!(anna.change(gone).await.is_err());
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn newsletters_are_listed_and_stopped() {
    let (service, hub) = hub(Skills::ALL).await;
    let emil = owner(&hub).await;
    let stop = "List-Unsubscribe: <mailto:stop@shop.example?subject=Stop>\n";
    let page = "List-Unsubscribe: <https://news.example/stop>\n";
    for id in ["one", "two"] {
        service.deliver(EMIL, &letter("Shop <offers@shop.example>", "Big sale", id, stop, "Everything must go."));
    }
    service.deliver(EMIL, &letter("News <today@news.example>", "Today", "three", page, "It rained."));
    service.deliver(EMIL, &letter("Kari Berg <kari@friends.example>", "Dinner", "four", "", "Friday at six?"));
    emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    threads(&emil, INBOX, |found| found.len() == 4).await;
    let all = emil.mail_subscriptions().await.unwrap();
    let shown: Vec<_> = all.iter().map(|one| (one.from.address.as_str(), one.mails, one.read)).collect();
    assert_eq!(shown, [("offers@shop.example", 2, 0), ("today@news.example", 1, 0)]);
    assert_eq!(all[1].how, Unsubscribe::OnPage { address: "https://news.example/stop".into() });

    let stop = StopSubscription { address: "offers@shop.example".into(), moves_old: Some(FolderRole::Trash) };
    emil.stop_mail_subscription(&stop).await.unwrap();
    assert!(service.sent().iter().any(|sent| sent.to == ["stop@shop.example"]));
    threads(&emil, Place::Trash, |found| found.len() == 2).await;
    // It sends again, although it should have stopped.
    service.deliver(
        EMIL,
        &letter("Shop <offers@shop.example>", "Sale", "five", "List-Unsubscribe: <mailto:x@y.example>\n", "Yes."),
    );
    threads(&emil, INBOX, |found| found.len() == 3).await;
    assert!(emil.mail_subscriptions().await.unwrap().iter().any(|one| one.stopped_at.is_some()));
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn whoever_writes_while_somebody_is_away_hears_it_once() {
    let (service, hub) = hub(Skills::ALL).await;
    let emil = owner(&hub).await;
    let added = emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let away =
        Away { from: Timestamp::now() - 1.hour(), until: None, text: "Back on Monday.".into(), only_known: false };
    let set = emil.set_mail_away(added.id, Some(&away)).await.unwrap();
    assert_eq!(set.away, Some(away.clone()));
    let bulk = "List-Id: <news.shop.example>\n";
    service.deliver(EMIL, &letter("Shop <offers@shop.example>", "Big sale", "one", bulk, "Everything must go."));
    service.deliver(
        EMIL,
        &letter("Robot <x@robots.example>", "Done", "two", "Auto-Submitted: auto-replied\n", "I'm away."),
    );
    service.deliver(EMIL, &letter("Kari Berg <kari@friends.example>", "Dinner", "three", "", "Friday at six?"));
    service.deliver(EMIL, &letter("Kari Berg <kari@friends.example>", "Lunch", "four", "", "Or lunch?"));
    threads(&emil, INBOX, |found| found.len() == 4).await;
    let there = service.clone();
    within("an automatic reply", move || {
        let is_sent = !there.sent().is_empty();
        Box::pin(async move { is_sent.then_some(()) })
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let sent = service.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    let raw = String::from_utf8_lossy(&sent[0].raw).into_owned();
    assert_eq!(sent[0].to, ["kari@friends.example"]);
    assert!(raw.contains("Auto-Submitted: auto-replied") && raw.contains("Back on Monday."), "{raw}");

    // Strangers hear nothing if it is only for people they have written to.
    emil.set_mail_away(added.id, Some(&Away { only_known: true, ..away })).await.unwrap();
    service.deliver(EMIL, &letter("Bo <bo@friends.example>", "Boat", "five", "", "Is it for sale?"));
    threads(&emil, INBOX, |found| found.len() == 5).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(service.sent().len(), 1);
    assert_eq!(emil.set_mail_away(added.id, None).await.unwrap().away, None);
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn mail_goes_out_later_and_comes_back_without_an_answer() {
    let (service, hub) = hub(Skills::ALL).await;
    let emil = owner(&hub).await;
    let added = emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let draft = emil.begin_mail(&NewDraft::default()).await.unwrap();
    let content = DraftContent {
        to: vec![Party::new("Kari", "kari@friends.example")],
        subject: "Boat".into(),
        text: "Is it for sale?".into(),
        ..DraftContent::new(added.id)
    };
    emil.change_mail_draft(draft.id, &content).await.unwrap();
    let tomorrow = Timestamp::from_second(Timestamp::now().as_second()).unwrap() + 24.hours();
    let early = SendDraft { at: Some(tomorrow), remind_at: Some(Timestamp::now() + 1.hour()), version: None };
    assert_eq!(refusal(emil.send_mail(draft.id, &early).await.unwrap_err()), ProblemCode::BadRequest);
    let waits = emil.send_mail(draft.id, &SendDraft { at: Some(tomorrow), ..Default::default() }).await.unwrap();
    assert_eq!(waits.state, DraftState::Waiting { until: tomorrow, problem: None });
    // Somebody changes their mind about the time.
    let how = SendDraft { remind_at: Some(Timestamp::now() + 12.seconds()), ..Default::default() };
    let soon = emil.send_mail(draft.id, &how).await.unwrap();
    assert!(matches!(soon.state, DraftState::Waiting { until, .. } if until < tomorrow));
    // Until then it can still be stopped.
    tokio::time::sleep(Duration::from_secs(8)).await;
    let there = service.clone();
    within("sending it", move || {
        let is_sent = there.sent().len() == 1;
        Box::pin(async move { is_sent.then_some(()) })
    })
    .await;
    let back = threads(&emil, INBOX, |found| found.len() == 1).await;
    let due = |line: &ThreadLine| line.reminder.as_ref().is_some_and(|reminder| reminder.is_due);
    assert!(due(&back[0]) && back[0].is_answered && back[0].subject == "Boat");
    hub.running.stop().await.unwrap();
}

/// Waits until the hub says this about what it did, on the page Activity.
/// Mail's part of Activity.
async fn mail_activity(session: &Session) -> Vec<Item> {
    session.activity_in(Some(Area::Mail), None, Filter::Everything).await.unwrap().items
}

async fn activity(session: &Session, title: &'static str, state: State) -> Item {
    let session = session.clone();
    within(title, move || {
        let session = session.clone();
        Box::pin(async move {
            let items = session.activity(None, Filter::Hub).await.unwrap().items;
            items.into_iter().find(|item| item.title == title && item.state == state)
        })
    })
    .await
}

#[tokio::test]
async fn what_cannot_be_sent_is_tried_again_and_said() {
    let (service, hub) = hub(Skills::ALL).await;
    let (emil, anna) = family(&hub).await;
    service.deliver(EMIL, &letter("Kari <kari@friends.example>", "Hello", "one", "", "Is it still for sale?"));
    let added = emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let write = async |subject: &str| {
        let draft = emil.begin_mail(&NewDraft::default()).await.unwrap();
        let content = DraftContent {
            mailbox: added.id,
            to: vec![Party::new("Kari", "kari@friends.example")],
            subject: subject.into(),
            text: "It is.".into(),
            ..draft.content
        };
        emil.change_mail_draft(draft.id, &content).await.unwrap();
        draft.id
    };
    let is_like = |id: Uuid, fits: fn(&DraftState) -> bool| {
        let emil = emil.clone();
        within("the draft being like that", move || {
            let emil = emil.clone();
            Box::pin(async move { Some(emil.mail_draft(id).await.unwrap().state).filter(|state| fits(state)) })
        })
    };

    // This time only for now, and that time for good.
    service.refuse_to_send(Some("454 4.7.0 Come back later"));
    let (boat, bill) = (write("Boat").await, write("Bill").await);
    let at = Some(Timestamp::now() + 11.seconds());
    emil.send_mail(boat, &SendDraft { at, ..Default::default() }).await.unwrap();
    tokio::time::sleep(Duration::from_secs(9)).await;
    let state = is_like(boat, |state| matches!(state, DraftState::Waiting { problem: Some(_), .. })).await;
    let DraftState::Waiting { until, problem: Some(problem) } = state else { unreachable!() };
    assert!(problem.contains("Come back later"), "{problem}");
    let trying = activity(&emil, "Trying to send “Boat”", State::Waiting).await;
    // The database counts in microseconds.
    let next = trying.next_at.map(|at| at.as_microsecond());
    assert_eq!((trying.status, next), (Some(problem), Some(until.as_microsecond())));
    let out = trying.sent.unwrap();
    assert!(out.len() == 1 && out[0].what == "An attempt to send the email to kari@friends.example", "{out:?}");

    service.refuse_to_send(Some("SmtpClientAuthentication is disabled for the Mailbox"));
    emil.send_mail(bill, &SendDraft::default()).await.unwrap();
    tokio::time::sleep(Duration::from_secs(8)).await;
    is_like(bill, |state| matches!(state, DraftState::Failed { .. })).await;
    activity(&emil, "Couldn't send “Bill”", State::Failed).await;
    let not_sent = async |session: &Session| -> Vec<Notice> {
        let mut notices = session.notices().await.unwrap();
        notices.retain(|notice| notice.about.as_ref().is_some_and(|about| about.kind == ThingKind::Draft));
        notices
    };
    let notice = not_sent(&emil).await.into_iter().find(|notice| notice.title.contains("Bill")).unwrap();
    assert_eq!(notice.title, "“Bill” to Kari wasn't sent");
    assert!(notice.private && notice.text.contains("Outlook doesn't allow"), "{notice:?}");
    assert!(not_sent(&anna).await.is_empty());

    // The one goes out by itself, and the other with one press.
    service.refuse_to_send(None);
    let Does::Touch(with) = notice.presses[0].does.clone() else { panic!("it offers something else") };
    emil.press_notice(&PressNotice { id: notice.id, with: Some(with) }).await.unwrap();
    assert!(not_sent(&emil).await.iter().all(|notice| !notice.title.contains("Bill")));
    // The hub tries the other after 20 seconds.
    for _ in 0..3 {
        if service.sent().len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_secs(8)).await;
    }
    let sent = activity(&emil, "Sent “Boat”", State::Done).await;
    assert_eq!(sent.reason.as_deref(), Some("You scheduled it"));
    let out = sent.sent.unwrap();
    assert!(out.last().unwrap().what == "The email to kari@friends.example", "{out:?}");
    assert_eq!(service.sent().len(), 2);

    let fetched = activity(&emil, "Synced email for emil@post.example", State::Done).await;
    assert!(fetched.amount.is_some_and(|amount| amount.number >= 1) && fetched.sent.is_some_and(|out| out.len() == 1));
    let others = anna.activity(None, Filter::Everything).await.unwrap().items;
    assert!(others.iter().all(|item| !item.title.contains("Boat") && !item.title.contains("email")), "{others:?}");
    hub.running.stop().await.unwrap();
}

/// A site that writes down what somebody asked it for.
async fn site(asked: Arc<Mutex<Vec<String>>>) -> String {
    let png = BASE64.decode(PIXELS.as_bytes()).unwrap();
    let answer = move |address: axum::http::Uri| {
        asked.lock().push(address.path().to_owned());
        async move { if address.path().ends_with(".png") { Ok(png) } else { Err(axum::http::StatusCode::NOT_FOUND) } }
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(axum::serve(listener, axum::Router::new().fallback(answer)).into_future());
    address
}

/// A picture of 4 by 4 pixels.
const PIXELS: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAIAAAAmkwkpAAAAEElEQVR4nGNQSFgARwzEcQDMQxIBsLSc1wAAAABJRU5ErkJggg==";

#[tokio::test]
async fn pictures_come_before_anybody_reads_the_mail() {
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let shop = site(asked.clone()).await;
    let (service, hub) = hub(Skills::ALL).await;
    let (emil, anna) = family(&hub).await;
    let mailbox = emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let sale = |id: &str| {
        let html = format!(
            "<body bgcolor=red><table><tr><td><img src='{shop}/{id}.png'><img src='{shop}/{id}/open.gif'>
             <img src='{shop}/{id}-gone.jpg'></td></tr></table><img src='{shop}/{id}-count' width=1 height=1></body>"
        );
        letter("Shop <offers@shop.example>", "Sale", id, "List-Id: <offers>\n", &html)
            .replace("text/plain", "text/html")
    };
    service.deliver(EMIL, &sale("one"));
    let line = threads(&emil, INBOX, |found| found.len() == 1).await.remove(0);
    let seen = asked.clone();
    within("the pictures", move || {
        let count = seen.lock().len();
        Box::pin(async move { (count == 2).then_some(()) })
    })
    .await;
    let mail = emil.mail_thread(line.id).await.unwrap().mails.remove(0);
    assert!(mail.has_page && mail.is_designed);
    let page = emil.mail_page(mail.id).await.unwrap();
    assert_eq!((page.pictures, page.holds_back), (2, false));
    assert_eq!((page.html.matches("<img").count(), page.trackers), (2, vec!["127.0.0.1".to_owned()]));
    assert!(page.html.contains("picture:0") && !page.html.contains("http"));
    assert_eq!(emil.mail_picture(mail.id, 0).await.unwrap(), BASE64.decode(PIXELS.as_bytes()).unwrap());
    let (session, id) = (emil.clone(), mail.id);
    within("the hub to have all of them", move || {
        let session = session.clone();
        Box::pin(async move { (!session.mail_page(id).await.unwrap().reaches_out).then_some(()) })
    })
    .await;
    // Reading it says nothing to the shop, and what counts readers was never asked for.
    let mut all = asked.lock().clone();
    all.sort();
    assert_eq!(all, ["/one-gone.jpg", "/one.png"]);
    let not_found = |error: Error| refusal(error) == ProblemCode::NotFound;
    assert!(not_found(anna.mail_picture(mail.id, 0).await.unwrap_err()));
    assert!(not_found(anna.show_mail_pictures(mail.id).await.unwrap_err()));

    // Whoever wants to be asked first is asked first.
    let details = MailboxDetails { loads_pictures: false, ..mailbox.details };
    emil.change_mailbox(mailbox.id, &details).await.unwrap();
    service.deliver(EMIL, &sale("two"));
    let line =
        threads(&emil, INBOX, |found| found.iter().any(|line| line.mails == 2) || found.len() == 2).await.remove(0);
    let mail = emil.mail_thread(line.id).await.unwrap().mails.pop().unwrap();
    let page = emil.mail_page(mail.id).await.unwrap();
    assert!(page.holds_back && !page.reaches_out);
    assert!(not_found(emil.mail_picture(mail.id, 0).await.unwrap_err()));
    assert_eq!(asked.lock().len(), 2);
    emil.show_mail_pictures(mail.id).await.unwrap();
    let page = emil.mail_page(mail.id).await.unwrap();
    assert!(!page.holds_back && page.reaches_out);
    emil.mail_picture(mail.id, 0).await.unwrap();
    assert_eq!(asked.lock().last().unwrap(), "/two.png");
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn old_mail_is_read_again_when_the_hub_sees_more_in_it() {
    let (service, hub) = hub(Skills::ALL).await;
    let emil = owner(&hub).await;
    // Phones put photos between the words.
    let photo = |id: &str, date: &str| {
        format!(
            "From: Kari Berg <kari@friends.example>\nTo: {EMIL}\nSubject: {id}\nMessage-ID: <{id}@friends.example>\n\
             Date: {date}\nContent-Type: multipart/mixed; boundary=x\n\n--x\nContent-Type: text/plain\n\nLook!\n--x\n\
             Content-Type: image/png; name=sea.png\nContent-Disposition: inline; filename=sea.png\n\
             Content-Id: <{id}@phone>\nContent-Transfer-Encoding: base64\n\n{PIXELS}\n--x--\n"
        )
    };
    let now = Timestamp::now().strftime("%a, %d %b %Y %H:%M:%S +0000").to_string();
    service.deliver(EMIL, &photo("now", &now));
    service.deliver(EMIL, &photo("then", "Mon, 14 Mar 2022 10:00:00 +0000"));
    emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let found = threads(&emil, INBOX, |found| found.len() == 2).await;
    assert!(found.iter().all(|line| line.has_files));

    // As if both came when the hub did not look between the words.
    let mut mail = common::database(&hub, "mail", emil.me().await.unwrap().user_id).await;
    sqlx::raw_sql("update mails set reading = 0, files = '[]'; update threads set has_files = false")
        .execute(&mut mail)
        .await
        .unwrap();
    drop(mail);
    let hub = hub.restart().await;
    let found = threads(&emil, INBOX, |found| found.iter().any(|line| line.has_files)).await;
    let then = found.iter().find(|line| line.subject == "then").unwrap();
    assert!(!then.has_files, "what is years old waits until somebody opens it");
    emil.mail_thread(then.id).await.unwrap();
    threads(&emil, INBOX, |found| found.iter().all(|line| line.has_files)).await;
    let files = emil.mail_thread(then.id).await.unwrap().mails.remove(0).files;
    assert_eq!(files.iter().map(|file| file.name.as_str()).collect::<Vec<_>>(), ["sea.png"]);
    hub.running.stop().await.unwrap();
}

/// A letter with two pages, as small as a PDF can be. Readers find its parts even if nothing says where they are.
fn pdf() -> String {
    let page = |number: u32| format!("{number} 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 300 400]>> endobj\n");
    format!(
        "%PDF-1.4\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n\
         2 0 obj <</Type/Pages/Kids[3 0 R 4 0 R]/Count 2>> endobj\n{}{}trailer <</Root 1 0 R>>\n%%EOF\n",
        page(3),
        page(4)
    )
}

#[tokio::test]
async fn photos_and_letters_show_without_another_program() {
    let (service, hub) = hub(Skills::ALL).await;
    let (emil, anna) = family(&hub).await;
    emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let part = |name: &str, mime: &str, content: &str| {
        format!(
            "--x\nContent-Type: {mime}; name={name}\nContent-Disposition: attachment; filename={name}\n\
             Content-Transfer-Encoding: base64\n\n{content}\n"
        )
    };
    let files = [
        part("sea.png", "image/png", PIXELS),
        part("letter.pdf", "application/pdf", &BASE64.encode(pdf().as_bytes())),
        part("torn.pdf", "application/pdf", &BASE64.encode(b"%PDF-1.4 and then nothing")),
        part("notes.txt", "text/plain", &BASE64.encode(b"Milk")),
    ];
    let text = format!("--x\nContent-Type: text/plain\n\nHere they are\n{}--x--", files.concat());
    let whole = letter("Kari Berg <kari@friends.example>", "The sea", "sea", "", &text)
        .replace("text/plain; charset=utf-8", "multipart/mixed; boundary=x");
    service.deliver(EMIL, &whole);
    let line = threads(&emil, INBOX, |found| found.len() == 1).await.remove(0);
    let mail = emil.mail_thread(line.id).await.unwrap().mails.remove(0);
    assert_eq!(mail.files.iter().map(MailFile::has_look).collect::<Vec<_>>(), [true, true, true, false]);

    let photo = emil.mail_file_look(mail.id, 0).await.unwrap();
    assert_eq!(photo.pages.len(), 1);
    let pages = emil.mail_file_look(mail.id, 1).await.unwrap().pages;
    assert_eq!(pages, [(300, 400), (300, 400)]);
    for (page, large, height) in [(0, false, 560), (1, true, 2000)] {
        let drawn = emil.mail_file_page(mail.id, 1, page, large).await.unwrap();
        assert_eq!(hub_media::measure(&drawn), Some((height * 3 / 4, height)));
    }
    let not_found = |error: Error| refusal(error) == ProblemCode::NotFound;
    assert!(not_found(emil.mail_file_page(mail.id, 1, 2, true).await.unwrap_err()));
    assert_eq!(emil.mail_file_look(mail.id, 2).await.unwrap(), FileLook::default());
    assert!(not_found(emil.mail_file_look(mail.id, 3).await.unwrap_err()));
    // Nobody else at home sees any of it, not even with the ids.
    assert!(not_found(anna.mail_file_look(mail.id, 0).await.unwrap_err()));
    assert!(not_found(anna.mail_file_page(mail.id, 0, 0, false).await.unwrap_err()));
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn whoever_pretends_to_be_somebody_else_is_noticed() {
    let (service, hub) = hub(Skills::ALL).await;
    let emil = owner(&hub).await;
    let proof = |result: &str| format!("Authentication-Results: mx.post.example; dkim=none; dmarc={result}\n");
    // The hub sees the inbox first, and only learns from the other folders whom Emil knows.
    service.add_folder(EMIL, "Old", None);
    for id in ["one", "two", "three"] {
        let old = letter("Kari Berg <kari@friends.example>", id, id, &proof("pass"), "Hello");
        service.put(EMIL, "Old", &old, &["\\Seen"], Timestamp::now()).unwrap();
    }
    let post = |from: &str, subject: &str, result: &str| {
        let id = subject.replace(' ', "-");
        service.deliver(EMIL, &letter(from, subject, &id, &proof(result), "Can you send me 4,000 kr?"));
    };
    // The hub looks at mail in the order in which it came.
    let warned = async |subject: &'static str| {
        let session = emil.clone();
        let find = FindThreads { place: INBOX, ..Default::default() };
        let look = move || -> BoxFuture<'static, Option<Uuid>> {
            let (session, find) = (session.clone(), find.clone());
            Box::pin(async move {
                let found = session.mail_threads(&find).await.unwrap().threads;
                found.into_iter().find(|line| line.subject == subject && line.is_doubtful).map(|line| line.id)
            })
        };
        let id = within(subject, look).await;
        (id, emil.mail_thread(id).await.unwrap().mails.remove(0).doubts)
    };
    let friends = || "friends.example".to_owned();
    let new = vec![Doubt::NewAddress { known: "kari@friends.example".into() }];
    let kari = "Kari Berg <kari.berg@elsewhere.example>";
    post("Bo <bo@boats.example>", "A stranger", "pass");
    post(kari, "New address", "pass");
    emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let (id, doubts) = warned("New address").await;
    assert_eq!(doubts, new);
    post("Kari Berg <kari@friends.example>", "Forged", "fail");
    assert_eq!(warned("Forged").await.1, [Doubt::Forged { site: friends() }]);

    // Emil knows better, and can change their mind. A rule cannot know it.
    emil.change_mail(vec![id], Change::Vouch(true)).await.unwrap();
    let thread = emil.mail_thread(id).await.unwrap();
    assert!(!thread.line.is_doubtful && thread.mails[0].doubts.is_empty());
    post(kari, "Another one", "pass");
    post("Post <post@fr1ends.example>", "Alike", "pass");
    assert_eq!(warned("Alike").await.1, [Doubt::LooksLike { site: "fr1ends.example".into(), known: friends() }]);
    let all = threads(&emil, INBOX, |found| found.len() == 5).await;
    let doubtful: Vec<_> = all.iter().filter(|line| line.is_doubtful).map(|line| line.subject.as_str()).collect();
    assert_eq!(doubtful, ["Alike", "Forged"]);
    emil.change_mail(vec![id], Change::Vouch(false)).await.unwrap();
    assert_eq!(emil.mail_thread(id).await.unwrap().mails[0].doubts, new);
    // Nobody becomes known by writing often.
    post(kari, "The third", "pass");
    assert_eq!(warned("The third").await.1, new);
    post(kari, "The fourth", "pass");
    assert_eq!(warned("The fourth").await.1, new);
    let details = RuleDetails { changes: vec![Change::Vouch(true)], ..RuleDetails::block("@elsewhere.example") };
    let refused = emil.add_mail_rule(&NewRule { details, also_old: false, task: None }).await.unwrap_err();
    assert_eq!(refusal(refused), ProblemCode::BadRequest);
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn mail_says_who_somebody_is_to_the_person_who_reads_it() {
    let (service, hub) = hub(Skills::ALL).await;
    let (emil, anna) = family(&hub).await;
    let proof = |result: &str| format!("Authentication-Results: mx.post.example; dkim=none; dmarc={result}\n");
    let post = |from: &str, subject: &str, result: &str| {
        service.deliver(EMIL, &letter(from, subject, &subject.replace(' ', "-"), &proof(result), "Come on Sunday"));
    };
    let rose = "Rose Berg <rose@bergs.example>";
    post(rose, "Dinner", "pass");
    post("Bo <bo@boats.example>", "The boat", "pass");
    emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let all = threads(&emil, INBOX, |found| found.len() == 2).await;
    assert!(all.iter().all(|line| line.people[0].known.is_none()));

    // Emil says it once, on one mail.
    let id = Uuid::now_v7();
    let new = Whom::New { id, name: "Mamma".into() };
    let said =
        Introduce { address: Some("rose@bergs.example".into()), who: Some(new), relation: Some("mother".into()) };
    emil.introduce(&said).await.unwrap();
    let all = threads(&emil, INBOX, |found| found.len() == 2).await;
    let dinner = all.iter().find(|line| line.subject == "Dinner").unwrap();
    let known = dinner.people[0].known.clone().unwrap();
    assert_eq!((known.id, &*known.name, &*known.relation), (id, "Mamma", "mother"));
    assert_eq!((dinner.people[0].called(), &*dinner.people[0].name), ("Mamma", "Rose Berg"));
    assert_eq!(emil.mail_thread(dinner.id).await.unwrap().mails[0].from.known, Some(known.clone()));
    assert!(all.iter().find(|line| line.subject == "The boat").unwrap().people[0].known.is_none());

    // The search knows it as well, also with an address that nobody has written from yet.
    let find = async |words: &str, person: Option<Uuid>| {
        let find = FindThreads { place: Place::Everywhere, words: words.into(), person, ..Default::default() };
        let mut found: Vec<_> =
            emil.mail_threads(&find).await.unwrap().threads.into_iter().map(|line| line.subject).collect();
        found.sort();
        found
    };
    assert_eq!(find("from:mother", None).await, ["Dinner"]);
    assert_eq!(find("from:mamma", None).await, ["Dinner"]);
    assert_eq!(find("to:mother", None).await, Vec::<String>::new());
    assert_eq!(find("", Some(id)).await, ["Dinner"]);
    assert_eq!(find("from:father", None).await, Vec::<String>::new());
    let said = Introduce { address: Some("rose1948@post.example".into()), who: Some(Whom::Known(id)), relation: None };
    emil.introduce(&said).await.unwrap();
    post("Rose <rose1948@post.example>", "Cake", "pass");
    threads(&emil, INBOX, |found| found.len() == 3).await;
    assert_eq!(find("from:mother", None).await, ["Cake", "Dinner"]);
    let written = emil.mail_people("moth").await.unwrap();
    assert!(written.iter().all(|party| party.known.as_ref().is_some_and(|known| known.id == id)), "{written:?}");
    assert_eq!(written.len(), 2);

    // Anybody can write her address into a mail. The service of the mailbox says that this one is not from there.
    post(rose, "Money", "fail");
    let all = threads(&emil, INBOX, |found| found.iter().any(|line| line.subject == "Money" && line.is_doubtful)).await;
    let money = all.iter().find(|line| line.subject == "Money").unwrap();
    assert_eq!(money.people[0].known, None);
    assert_eq!(emil.mail_thread(money.id).await.unwrap().mails[0].from.known, None);

    // Whoever uses the name of a contact is noticed although there never was any mail from that contact.
    let emails = vec![Way { label: String::new(), value: "tove@bergs.example".into() }];
    let tove = Contact { name: "Tove Berg".into(), ways: Ways { emails, ..Ways::default() }, ..Contact::new() };
    post("Tove Berg <t.berg@elsewhere.example>", "New number", "pass");
    threads(&emil, INBOX, |found| found.len() == 5).await;
    emil.save_contact(&tove).await.unwrap();
    let is_noticed = |found: &[ThreadLine]| found.iter().any(|line| line.subject == "New number" && line.is_doubtful);
    let all = threads(&emil, INBOX, is_noticed).await;
    // It is her after all.
    let said =
        Introduce { address: Some("t.berg@elsewhere.example".into()), who: Some(Whom::Known(tove.id)), relation: None };
    emil.introduce(&said).await.unwrap();
    threads(&emil, INBOX, |found| found.iter().any(|line| line.subject == "New number" && !line.is_doubtful)).await;
    let id = all.iter().find(|line| line.subject == "New number").unwrap().id;
    let mail = emil.mail_thread(id).await.unwrap().mails.remove(0);
    assert!(mail.doubts.is_empty() && mail.from.known.is_some_and(|known| known.id == tove.id));

    // Nobody else hears whom Emil has mail with.
    let theirs = anna.contacts().await.unwrap();
    assert!(theirs.contacts.is_empty() && theirs.known.is_empty());
    hub.running.stop().await.unwrap();
}

/// The mail that a calendar program sends: the words, the file for other programs, and once more as an attachment.
fn invitation(id: &str, method: &str, sequence: u32, day: Date, hour: i8) -> String {
    let at = |hour: i8| day.at(hour, 0, 0, 0).strftime("%Y%m%dT%H%M%SZ").to_string();
    let file = format!(
        "BEGIN:VCALENDAR\nVERSION:2.0\nPRODID:-//Friends//EN\nMETHOD:{method}\nBEGIN:VEVENT\nUID:boat@friends.example\n\
         DTSTAMP:{}\nDTSTART:{}\nDTEND:{}\nSEQUENCE:{sequence}\nSUMMARY:The boat\nLOCATION:At the harbour\n\
         DESCRIPTION:The code of the gate is 4711\nORGANIZER;CN=Kari Berg:mailto:kari@friends.example\n\
         ATTENDEE;CN=Emil;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:{EMIL}\n\
         ATTENDEE;CN=Bo;PARTSTAT=ACCEPTED:mailto:bo@friends.example\nEND:VEVENT\nEND:VCALENDAR\n",
        Timestamp::now().strftime("%Y%m%dT%H%M%SZ"),
        at(hour),
        at(hour + 1),
    );
    format!(
        "From: Kari Berg <kari@friends.example>\nTo: {EMIL}\nSubject: Invitation: The boat\n\
         Message-ID: <{id}@friends.example>\nDate: {}\nMIME-Version: 1.0\nContent-Type: multipart/mixed; boundary=out\n\n\
         --out\nContent-Type: multipart/alternative; boundary=in\n\n--in\nContent-Type: text/plain\n\nCome and see it!\n\
         --in\nContent-Type: text/calendar; charset=utf-8; method={method}\n\n{file}\n--in--\n--out\n\
         Content-Type: application/ics; name=invite.ics\nContent-Disposition: attachment; filename=invite.ics\n\
         Content-Transfer-Encoding: base64\n\n{}\n--out--\n",
        Timestamp::now().strftime("%a, %d %b %Y %H:%M:%S +0000"),
        BASE64.encode(file.as_bytes()),
    )
}

/// Waits until the last mail with an invitation is like this.
async fn invited(emil: &Session, what: &str, fits: fn(&Invitation) -> bool) -> (Uuid, Invitation) {
    let emil = emil.clone();
    within(what, move || {
        let emil = emil.clone();
        Box::pin(async move {
            let threads = emil.mail_threads(&FindThreads { place: INBOX, ..Default::default() }).await.unwrap().threads;
            let mut last = None;
            for thread in threads {
                let mails = emil.mail_thread(thread.id).await.unwrap().mails;
                last = mails
                    .into_iter()
                    .filter_map(|mail| Some((mail.at, mail.id, mail.invitation?)))
                    .chain(last)
                    .max_by_key(|(at, ..)| *at);
            }
            last.map(|(_, id, invitation)| (id, *invitation)).filter(|(_, invitation)| fits(invitation))
        })
    })
    .await
}

/// Waits until an event is at another time.
async fn moved(session: &Session, event: Uuid, to: &Invitation) -> EventDetails {
    let (session, start) = (session.clone(), to.details.when.start());
    within("moving it in the calendar", move || {
        let session = session.clone();
        Box::pin(async move {
            Some(session.event(event).await.unwrap().details).filter(|event| event.when.start() == start)
        })
    })
    .await
}

fn say(answer: Answer) -> AnswerInvitation {
    AnswerInvitation { answer, words: String::new() }
}

/// Waits until so many mails went out, and returns the last one, without what only the post needs.
async fn sent(service: &PretendMail, count: usize) -> String {
    let there = service.clone();
    let last = within("sending", move || {
        let mut sent = there.sent();
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            if sent.len() < count { None } else { sent.pop() }
        })
    });
    let raw = String::from_utf8(last.await.raw).unwrap().replace("\r\n", "\n");
    raw.replace("=\n", "").replace("=3D", "=").replace("\n ", "")
}

#[tokio::test]
async fn invitations_are_answered_and_followed() {
    let (service, hub) = hub(Skills::ALL).await;
    let (emil, anna) = family(&hub).await;
    emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let day = Timestamp::now().to_zoned_datetime(TimeZone::UTC).date().checked_add(20.days()).unwrap();
    service.deliver(EMIL, &invitation("one", "REQUEST", 0, day, 16));
    let (mail, boat) = invited(&emil, "an invitation", |one| one.state == InvitationState::Asks).await;
    assert_eq!((boat.details.title.as_str(), boat.details.location.as_str()), ("The boat", "At the harbour"));
    assert_eq!(boat.from.as_ref().unwrap().address, "kari@friends.example");
    let bo = Party::new("Bo", "bo@friends.example");
    assert_eq!(
        (boat.answer, boat.event, boat.guests),
        (None, None, vec![Guest { party: bo, answer: Some(Answer::Yes) }])
    );

    // It is among what there is to do, although no AI has looked at it, and nobody sees the file twice.
    let session = emil.clone();
    let overview = within("the overview to have it", move || {
        let session = session.clone();
        Box::pin(async move { Some(session.mail_overview().await.unwrap()).filter(|it| it.to_do.len() == 1) })
    })
    .await;
    assert_eq!(overview.to_do[0].invitation.as_ref().unwrap().0, mail);
    let thread = emil.mail_thread(overview.to_do[0].line.id).await.unwrap();
    assert!(thread.mails[0].files.is_empty() && thread.line.to_answer);
    let refused = |error: Error| refusal(error) == ProblemCode::NotFound;
    assert!(refused(anna.answer_invitation(mail, &say(Answer::Yes)).await.unwrap_err()));
    assert!(refused(anna.take_back_answer(mail).await.unwrap_err()));

    // Somebody who thinks again within a moment has said nothing.
    let said = emil.answer_invitation(mail, &say(Answer::No)).await.unwrap();
    assert_eq!(said.answer, Some(Answer::No));
    assert!(emil.mail_overview().await.unwrap().to_do.is_empty());
    assert_eq!(emil.take_back_answer(mail).await.unwrap().answer, None);
    assert_eq!(emil.mail_overview().await.unwrap().to_do.len(), 1);
    assert!(emil.mail_drafts().await.unwrap().is_empty());

    let words = AnswerInvitation { answer: Answer::Yes, words: "I'll bring the paint".into() };
    emil.answer_invitation(mail, &words).await.unwrap();
    let (_, kept) = invited(&emil, "putting it into the calendar", |one| one.event.is_some()).await;
    let raw = sent(&service, 1).await;
    for part in [
        "multipart/alternative",
        "method=REPLY",
        "METHOD:REPLY",
        "PARTSTAT=ACCEPTED",
        "COMMENT:I'll bring",
        "Subject: Accepted: The boat",
    ] {
        assert!(raw.replace('"', "").contains(part), "{part} is not in {raw}");
    }
    assert!(!raw.contains("bo@friends.example") && !raw.contains("Come and see it"), "{raw}");
    let event = emil.event(kept.event.unwrap()).await.unwrap();
    assert_eq!((event.details.title.as_str(), event.details.status), ("The boat", EventStatus::Confirmed));
    // Somebody else at home does not hear of it.
    assert!(anna.event(event.id).await.is_err());
    assert!(refusal(emil.take_back_answer(mail).await.unwrap_err()) == ProblemCode::BadRequest);

    // Whoever invited them moves it. What the person wrote themselves stays.
    let mine = EventDetails { notes: "Bring the paint".into(), ..event.details.clone() };
    let edit = EditEvent {
        version: event.version,
        scope: Scope::All,
        original: None,
        details: mine,
        undo: None,
        attachments: Default::default(),
    };
    emil.change_event(event.id, &edit).await.unwrap();
    service.deliver(EMIL, &invitation("two", "REQUEST", 1, day, 18));
    let (newer, boat) = invited(&emil, "asking again", |one| one.was.is_some()).await;
    assert_eq!((boat.state, boat.answer, boat.event), (InvitationState::Asks, None, Some(event.id)));
    assert_eq!(moved(&emil, event.id, &boat).await.notes, "Bring the paint");
    assert!(emil.answer_invitation(mail, &say(Answer::Yes)).await.is_err(), "there is a newer one");
    emil.answer_invitation(newer, &say(Answer::Maybe)).await.unwrap();
    invited(&emil, "answering again", |one| one.answer == Some(Answer::Maybe)).await;
    sent(&service, 2).await;

    // And calls it off.
    service.deliver(EMIL, &invitation("three", "CANCEL", 2, day, 18));
    invited(&emil, "calling it off", |one| one.state == InvitationState::Cancelled && one.event.is_none()).await;
    assert!(emil.event(event.id).await.is_err() && emil.mail_overview().await.unwrap().to_do.is_empty());
    let notices = emil.notices().await.unwrap();
    assert!(notices.iter().any(|notice| notice.title == "The boat was cancelled" && notice.private), "{notices:?}");
    assert!(anna.notices().await.unwrap().iter().all(|notice| !notice.title.contains("boat")));
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn nobody_else_can_change_what_somebody_has_agreed_to() {
    let (service, hub) = hub(Skills::ALL).await;
    let (emil, anna) = family(&hub).await;
    emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let day = Timestamp::now().to_zoned_datetime(TimeZone::UTC).date().checked_add(20.days()).unwrap();
    service.deliver(EMIL, &invitation("one", "REQUEST", 0, day, 16));
    let (mail, _) = invited(&emil, "an invitation", |one| one.state == InvitationState::Asks).await;
    emil.answer_invitation(mail, &say(Answer::Yes)).await.unwrap();
    let (_, kept) = invited(&emil, "putting it into the calendar", |one| one.event.is_some()).await;
    let event = emil.event(kept.event.unwrap()).await.unwrap();

    // Somebody else calls it off.
    let forged =
        invitation("two", "CANCEL", 5, day, 16).replace("Kari Berg <kari@friends.example>", "Mallory <m@else.example>");
    service.deliver(EMIL, &forged);
    let (mail, gone) = invited(&emil, "calling it off", |one| one.state == InvitationState::Cancelled).await;
    assert_eq!(gone.event, Some(event.id));
    assert_eq!(emil.event(event.id).await.unwrap().version, event.version);

    // Only what the person wants to show goes to the calendar of the family. What changes there by mail is only the time.
    let family = emil
        .calendars()
        .await
        .unwrap()
        .into_iter()
        .find(|one| one.audience == Audience::Home && one.details.content == CalendarContent::Events);
    let shown = EventDetails { calendar: family.unwrap().id, notes: String::new(), ..event.details.clone() };
    let edit = EditEvent {
        version: event.version,
        scope: Scope::All,
        original: None,
        details: shown,
        undo: None,
        attachments: Default::default(),
    };
    let shown = emil.change_event(event.id, &edit).await.unwrap();
    service.deliver(EMIL, &invitation("three", "REQUEST", 6, day, 18));
    let (_, later) = invited(&emil, "moving it", |one| one.was.is_some() && one.state == InvitationState::Asks).await;
    assert_eq!(moved(&anna, shown.id, &later).await.notes, "");

    // Whatever they have can still be taken out by hand.
    assert!(emil.take_back_answer(mail).await.is_ok());
    assert!(anna.event(shown.id).await.is_err());
    hub.running.stop().await.unwrap();
}

/// The mail that a calendar program sends when somebody answers an invitation.
fn answer(who: &str, id: &str, method: &str, event: Uuid, sequence: u32, said: &str) -> String {
    let file = format!(
        "BEGIN:VCALENDAR\nVERSION:2.0\nPRODID:-//Friends//EN\nMETHOD:{method}\nBEGIN:VEVENT\nUID:{event}\n\
         DTSTAMP:{}\nDTSTART:20300301T170000Z\nDTEND:20300301T180000Z\nSEQUENCE:{sequence}\nSUMMARY:Dinner\n\
         ORGANIZER:mailto:{EMIL}\nATTENDEE;PARTSTAT={said}:mailto:{who}\nCOMMENT:We bring cake\n\
         END:VEVENT\nEND:VCALENDAR\n",
        Timestamp::now().strftime("%Y%m%dT%H%M%SZ"),
    );
    format!(
        "From: {who}\nTo: {EMIL}\nSubject: Re: Dinner\nMessage-ID: <{id}@friends.example>\nDate: {}\n\
         MIME-Version: 1.0\nContent-Type: multipart/alternative; boundary=in\n\n--in\nContent-Type: text/plain\n\n\
         An answer\n--in\nContent-Type: text/calendar; charset=utf-8; method={method}\n\n{file}\n--in--\n",
        Timestamp::now().strftime("%a, %d %b %Y %H:%M:%S +0000"),
    )
}

/// Waits until the guests of an event are like this.
async fn guest_list(session: &Session, what: &str, event: Uuid, fits: fn(&GuestList) -> bool) -> GuestList {
    let session = session.clone();
    within(what, move || {
        let session = session.clone();
        Box::pin(async move { Some(session.guest_list(event).await.unwrap()).filter(fits) })
    })
    .await
}

fn of(list: &GuestList, contact: Uuid) -> &EventGuest {
    list.guests.iter().find(|one| one.contact == contact).expect("they come")
}

async fn change(session: &Session, event: &Event, details: EventDetails) -> Event {
    let version = session.event(event.id).await.unwrap().version;
    let edit =
        EditEvent { version, scope: Scope::All, original: None, details, undo: None, attachments: Default::default() };
    session.change_event(event.id, &edit).await.unwrap()
}

#[tokio::test]
async fn guests_are_invited_and_answer() {
    let (service, hub) = hub(Skills::ALL).await;
    let (emil, anna) = family(&hub).await;
    let mailbox = emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let contact = |name: &str, address: &str| {
        let emails = vec![Way { label: String::new(), value: address.into() }];
        Contact { name: name.into(), ways: Ways { emails, ..Ways::default() }, ..Contact::new() }
    };
    let (kari, bo) = (contact("Kari Berg", "kari@friends.example"), contact("Bo", "bo@friends.example"));
    let per = Contact { name: "Per".into(), ..Contact::new() };
    for one in [&kari, &bo, &per] {
        emil.save_contact(one).await.unwrap();
    }
    let family = emil.calendars().await.unwrap().into_iter();
    let family = family.filter(|one| one.details.content == CalendarContent::Events);
    let family = family.clone().find(|one| one.audience == Audience::Home).unwrap();
    let at = |hour: i8| jiff::civil::date(2030, 3, 1).at(hour, 0, 0, 0);
    let when = |hour| When::Times { start: at(hour), end: at(hour + 1), time_zone: "UTC".into(), end_time_zone: None };
    let coming = |all: &[&Contact]| Some(all.iter().map(|one| Coming::new(one.id, "", Audience::Private)).collect());
    let details: EventDetails = serde_json::from_value(serde_json::json!({
        "calendar": family.id, "title": "Dinner", "location": "At ours", "when": when(17), "reminders": [30],
        "guests": coming(&[&kari, &per]) as Option<Vec<Coming>>,
    }))
    .unwrap();
    let event = emil.add_event(&details).await.unwrap();

    // Nobody hears of it before the person says so.
    let list = emil.guest_list(event.id).await.unwrap();
    assert_eq!((list.mailbox, list.guests.len(), list.is_outdated()), (None, 2, false));
    assert_eq!(list.waiting().map(|(one, news)| (one.contact, news)).collect::<Vec<_>>(), [(kari.id, News::Invite)]);
    let list =
        emil.tell_guests(event.id, &TellGuests { words: "See you!".into(), ..Default::default() }).await.unwrap();
    assert!(list.mailbox == Some(mailbox.id) && list.waiting().next().is_none() && of(&list, kari.id).is_on_its_way);
    // Whoever thinks again within a moment has invited nobody.
    let list = emil.stop_telling(event.id).await.unwrap();
    assert!(!of(&list, kari.id).is_on_its_way && emil.mail_drafts().await.unwrap().is_empty());
    emil.tell_guests(event.id, &TellGuests { words: "See you!".into(), ..Default::default() }).await.unwrap();
    // What it says is how the event is once it leaves.
    let details = EventDetails { title: "Big dinner".into(), ..emil.event(event.id).await.unwrap().details };
    change(&emil, &event, details.clone()).await;
    let raw = sent(&service, 1).await;
    for part in [
        "method=REQUEST",
        "METHOD:REQUEST",
        "SUMMARY:Big dinner",
        "SEQUENCE:0",
        "See you!",
        ":mailto:emil@post.example",
        "mailto:kari@friends.example",
        "filename=invite.ics",
    ] {
        assert!(raw.replace('"', "").contains(part), "{part} is not in {raw}");
    }
    assert!(!raw.contains("VALARM") && !raw.contains("Per"), "{raw}");
    let list = guest_list(&emil, "the invitation", event.id, |list| list.guests.iter().any(|one| one.is_invited)).await;
    assert!(!list.is_outdated() && list.changed.is_empty() && of(&list, kari.id).answer.is_none());
    let guests = emil.event(event.id).await.unwrap().details.guests.unwrap();
    let invited = guests.iter().find(|guest| guest.contact == kari.id).unwrap();
    assert_eq!((invited.reply, invited.invited_by.is_some()), (Some(Reply::Waiting), true));
    // Anna sees the event, but not whom Emil knows, nor their mail.
    assert!(anna.event(event.id).await.unwrap().details.guests.unwrap().is_empty());
    assert!(refusal(anna.guest_list(event.id).await.unwrap_err()) == ProblemCode::NotFound);

    // Somebody else cannot answer for her.
    service.deliver(EMIL, &answer("mallory@else.example", "a", "REPLY", event.id, 0, "DECLINED"));
    let forged = answer("kari@friends.example", "b", "REPLY", event.id, 0, "DECLINED");
    service.deliver(EMIL, &forged.replacen("From: kari@friends.example", "From: mallory@else.example", 1));
    service.deliver(EMIL, &answer("kari@friends.example", "c", "REPLY", event.id, 0, "ACCEPTED"));
    let list =
        guest_list(&emil, "the answer", event.id, |list| list.guests.iter().any(|one| one.answer.is_some())).await;
    assert_eq!((of(&list, kari.id).answer, of(&list, kari.id).words.as_str()), (Some(Answer::Yes), "We bring cake"));
    let mut heard = vec![];
    for thread in threads(&emil, INBOX, |found| !found.is_empty()).await {
        let mails = emil.mail_thread(thread.id).await.unwrap().mails.into_iter();
        heard.extend(mails.filter_map(|mail| Some((mail.guest_answer?, mail.files.len()))));
    }
    heard.sort_by_key(|(one, _)| one.heard != Heard::Yes);
    let said: Vec<_> = heard.iter().map(|(one, files)| (one.heard, one.answer, one.event, *files)).collect();
    let no = (Heard::Unknown, Some(Answer::No), Some(event.id), 0);
    assert_eq!(said, [(Heard::Yes, Some(Answer::Yes), Some(event.id), 0), no, no]);

    // Moving it is news for her, and everybody has to answer again.
    let later = EventDetails { when: when(19), guests: coming(&[&kari, &per, &bo]), ..details.clone() };
    change(&emil, &event, later.clone()).await;
    let list = emil.guest_list(event.id).await.unwrap();
    let news: Vec<_> = list.waiting().map(|(one, news)| (one.contact, news)).collect();
    assert_eq!(
        (list.changed.as_slice(), news.as_slice()),
        (&[Changed::Time][..], &[(kari.id, News::Update), (bo.id, News::Invite)][..])
    );
    let notices = emil.notices().await.unwrap();
    let notice = notices.iter().find(|notice| notice.id.contains("guests-")).unwrap_or_else(|| panic!("{notices:?}"));
    assert_eq!(notice.title, "Kari Berg doesn't know the new time of Big dinner");
    emil.tell_guests(event.id, &TellGuests::default()).await.unwrap();
    sent(&service, 3).await;
    let both = service.sent().into_iter().skip(1).map(|one| String::from_utf8(one.raw).unwrap());
    let update = both.clone().find(|raw| raw.contains("Updated invitation: Big dinner")).expect("an update");
    assert!(update.contains("SEQUENCE:1") && !update.contains("PARTSTAT=3DACCEPTED;CN=3DKari"), "{update}");
    let is_heard =
        |list: &GuestList| list.guests.iter().filter(|one| one.is_invited).count() == 2 && !list.is_outdated();
    let list = guest_list(&emil, "the update", event.id, is_heard).await;
    assert!(list.guests.iter().all(|guest| guest.answer.is_none()));
    // An answer to the earlier time says nothing about this one.
    service.deliver(EMIL, &answer("kari@friends.example", "d", "REPLY", event.id, 0, "ACCEPTED"));
    service.deliver(EMIL, &answer("bo@friends.example", "e", "REPLY", event.id, 1, "TENTATIVE"));
    let list =
        guest_list(&emil, "his answer", event.id, |list| list.guests.iter().any(|one| one.answer.is_some())).await;
    assert_eq!((of(&list, kari.id).answer, of(&list, bo.id).answer), (None, Some(Answer::Maybe)));
    // She has called.
    emil.say_guest_reply(event.id, kari.id, Reply::No).await.unwrap();
    assert_eq!(of(&emil.guest_list(event.id).await.unwrap(), kari.id).answer, Some(Answer::No));

    // Nobody has to hear of everything.
    let place = EventDetails { location: "In the garden".into(), ..later.clone() };
    change(&emil, &event, place.clone()).await;
    assert_eq!(emil.guest_list(event.id).await.unwrap().changed, [Changed::Place]);
    let list = emil.tell_guests(event.id, &TellGuests { quietly: true, ..Default::default() }).await.unwrap();
    assert!(!list.is_outdated() && emil.mail_drafts().await.unwrap().is_empty());

    // Whoever does not come any more, and then everybody, hears that as well.
    change(&emil, &event, EventDetails { guests: coming(&[&bo]), ..place }).await;
    let list = emil.guest_list(event.id).await.unwrap();
    assert_eq!(list.waiting().map(|(one, news)| (one.contact, news)).collect::<Vec<_>>(), [(kari.id, News::Cancel)]);
    let all = DeleteEvent { scope: Scope::All, original: None, undo: None };
    emil.delete_event(event.id, &all).await.unwrap();
    let list = emil.guest_list(event.id).await.unwrap();
    assert!(list.guests.len() == 2 && list.waiting().all(|(_, news)| news == News::Cancel));
    let notices = emil.notices().await.unwrap();
    let notice = notices.iter().find(|notice| notice.id.contains("guests-")).unwrap_or_else(|| panic!("{notices:?}"));
    assert_eq!(notice.title, "Bo and Kari Berg still expect Big dinner");
    let Does::Touch(with) = notice.presses[0].does.clone() else { panic!("it offers something else") };
    emil.press_notice(&PressNotice { id: notice.id.clone(), with: Some(with) }).await.unwrap();
    let raw = sent(&service, 4).await;
    assert!(
        raw.contains("METHOD:CANCEL") && raw.contains("STATUS:CANCELLED") && raw.contains("Cancelled: Big dinner"),
        "{raw}"
    );
    guest_list(&emil, "the end", event.id, |list| list.guests.is_empty()).await;
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn companies_that_write_are_shown_with_their_logo() {
    let service = PretendMail::start(Skills::ALL).await.unwrap();
    service.add_mailbox(EMIL, "abcd efgh");
    let address = service.address().to_owned();
    let sites = [("shop.example", 1), ("bank.example", 2), ("sh0p.example", 1), ("friends.example", 3)];
    let sites = companies::start(Vec::leak(sites.to_vec())).await;
    let hub = TestHub::start_with(|config| {
        (config.mail_service, config.logo_service) = (Some(address), Some(sites));
    })
    .await;
    let (emil, anna) = family(&hub).await;
    let post = |from: &str, subject: &str, result: &str| {
        let proof = format!("Authentication-Results: mx.post.example; dkim=none; dmarc={result}\n");
        service.deliver(EMIL, &letter(from, subject, &subject.replace(' ', "-"), &proof, "Thank you"));
    };
    // Whoever writes for the first time could be anybody.
    for number in 1..=3 {
        post("The Shop <orders@shop.example>", &format!("Order {number}"), "pass");
        post("Kari Berg <kari@friends.example>", &format!("Photo {number}"), "pass");
        post("Your bank <service@bank.example>", &format!("Letter {number}"), "none");
        // Without a name.
        post("parcels@parcel.example", &format!("Parcel {number}"), "pass");
    }
    post("Once <hello@once.example>", "Hello", "pass");
    emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let logo = |found: &[ThreadLine], subject: &str| {
        found.iter().find(|line| line.subject == subject).and_then(|line| line.people[0].picture)
    };
    let shown = threads(&emil, INBOX, move |found| found.len() == 13 && logo(found, "Order 1").is_some()).await;
    let shop = logo(&shown, "Order 1").unwrap();
    assert_eq!(logo(&shown, "Order 3"), Some(shop));
    // Somebody has a face and no logo, and nobody can say whether the bank is the bank.
    assert_eq!((logo(&shown, "Photo 3"), logo(&shown, "Letter 3"), logo(&shown, "Hello")), (None, None, None));
    let picture = image::load_from_memory(&emil.mail_logo(shop).await.unwrap()).unwrap();
    assert_eq!(picture.width(), picture.height());
    let about = emil.about_mail_address("orders@shop.example", "The Shop").await.unwrap();
    assert_eq!(about.logo_from.as_deref(), Some("shop.example"));
    // Which companies write to Emil is nobody else's business.
    assert_eq!(refusal(anna.mail_logo(shop).await.unwrap_err()), ProblemCode::NotFound);

    // Somebody who pretends to be the shop looks nothing like it, with its address or with one that is almost the same.
    post("The Shop <orders@shop.example>", "Pay again", "fail");
    for number in 1..=3 {
        post("The Shop <orders@sh0p.example>", &format!("Last call {number}"), "pass");
    }
    post("The Shop <orders@shop.example>", "Order 4", "pass");
    let shown = threads(&emil, INBOX, move |found| found.len() == 18 && logo(found, "Order 4").is_some()).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!((logo(&shown, "Pay again"), logo(&shown, "Last call 1")), (None, None));
    let later = threads(&emil, INBOX, |found| found.len() == 18).await;
    assert_eq!((logo(&later, "Order 1"), logo(&later, "Last call 3")), (Some(shop), None));
    hub.running.stop().await.unwrap();
}
