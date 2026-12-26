//! Drafts that somebody goes on with in another program.

mod common;

use std::time::{Duration, Instant};

use common::{TestHub, owner};
use hub_client::{
    Session,
    protocol::{accounts::NewAccount, activity::Filter, mail::*},
};
use hub_pretend_mail::{Letter, PretendMail, Skills};
use jiff::{Timestamp, ToSpan};
use uuid::Uuid;

const EMIL: &str = "emil@post.example";
const DRAFTS: &str = "Drafts";

async fn hub(skills: Skills) -> (PretendMail, TestHub, Session) {
    let service = PretendMail::start(skills).await.unwrap();
    service.add_mailbox(EMIL, "abcd efgh");
    let address = service.address().to_owned();
    let hub = TestHub::start_with(|config| config.mail_service = Some(address)).await;
    let emil = owner(&hub).await;
    (service, hub, emil)
}

/// Waits until something is there. The hub gives people time to write, and only looks now and then.
macro_rules! until {
    ($what:literal, $look:expr) => {{
        let begun = Instant::now();
        loop {
            if let Some(found) = $look {
                break found;
            }
            assert!(begun.elapsed() < Duration::from_secs(20), "{} did not happen", $what);
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }};
}

/// The only draft here.
async fn only(emil: &Session, fits: impl Fn(&Draft) -> bool) -> Option<Draft> {
    let mut drafts = emil.mail_drafts().await.unwrap();
    (drafts.len() == 1 && fits(&drafts[0])).then(|| drafts.remove(0))
}

/// The only draft at the service.
fn there(service: &PretendMail, fits: impl Fn(&str) -> bool) -> Option<Letter> {
    let mut all = service.letters(EMIL, DRAFTS);
    (all.len() == 1 && fits(&all[0].text())).then(|| all.remove(0))
}

/// What another program puts there, with a page.
fn typed(id: &str, more: &str, page: &str) -> String {
    format!(
        "From: Emil <{EMIL}>\nTo: Kari Berg <kari@friends.example>\nMessage-ID: <{id}@phone.example>\n{more}\
         MIME-Version: 1.0\nContent-Type: text/html; charset=utf-8\n\n{page}\n"
    )
}

/// Somebody goes on with a draft in another program: a new one is there, and the old one is gone.
fn go_on(service: &PretendMail, id: &str, more: &str, page: &str) {
    let old: Vec<u32> = service.letters(EMIL, DRAFTS).iter().map(|letter| letter.uid).collect();
    service.put(EMIL, DRAFTS, &typed(id, more, page), &["\\Draft", "\\Seen"], Timestamp::now());
    old.into_iter().for_each(|uid| service.remove(EMIL, DRAFTS, uid));
}

async fn begin(emil: &Session, subject: &str, text: &str) -> Draft {
    let draft = emil.begin_mail(&NewDraft::default()).await.unwrap();
    let content = DraftContent {
        to: vec![Party::new("Kari Berg", "kari@friends.example")],
        bcc: vec![Party::new("", "rose@friends.example")],
        subject: subject.into(),
        text: text.into(),
        ..draft.content
    };
    emil.change_mail_draft(draft.id, &content).await.unwrap()
}

#[tokio::test]
async fn somebody_goes_on_with_a_draft_in_another_program_and_back() {
    let (service, hub, emil) = hub(Skills::ALL).await;
    let mailbox = emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let details = MailboxDetails { signature: "Emil\nOslo".into(), ..mailbox.details };
    emil.change_mailbox(mailbox.id, &details).await.unwrap();

    // From here to there, with everything that is in it.
    let draft = begin(&emil, "Boat", "Hi **Kari**,\nis it dry?").await;
    emil.attach_to_mail(draft.id, "way.txt", "text/plain", b"left, then right".to_vec()).await.unwrap();
    let first = until!("the draft being there", there(&service, |raw| raw.contains("way.txt")));
    let raw = first.text();
    assert!(raw.contains("Bcc:") && raw.contains("rose@friends.example") && raw.contains("Subject: Boat"), "{raw}");
    assert!(raw.contains("<strong>Kari</strong>") && raw.contains("Oslo") && first.is("\\Draft"), "{raw}");
    until!("the app hearing of it", only(&emil, |draft| draft.is_synced).await);
    let content = DraftContent { text: "Hi Kari,\nis it dry by now?".into(), ..draft.content };
    let changed = emil.change_mail_draft(draft.id, &content).await.unwrap();
    assert!(!changed.is_synced);
    until!("the new one taking its place", there(&service, |raw| raw.contains("by now?")));

    // From there to here. It is the same draft, and what the hub puts below by itself is not in the text.
    let signature = "<div>-- <br>Emil<br>Oslo</div>";
    let page = |text: &str| format!("<div>Hi Kari,</div><div><br></div><div>{text}</div>{signature}");
    go_on(&service, "two", "Subject: The boat\n", &page("is it <span style=\"color: red\">dry</span>?"));
    let there_now = until!("the words from the phone", only(&emil, |draft| draft.content.subject == "The boat").await);
    assert_eq!((there_now.id, there_now.content.text.as_str()), (draft.id, "Hi Kari,\n\nis it dry?"));
    assert!(there_now.is_styled && there_now.is_synced && there_now.files.is_empty());
    assert!(there_now.content.bcc.is_empty() && there_now.changed_at > changed.changed_at);

    // Its colours stay as long as nobody changes the words.
    let content = DraftContent { subject: "Our boat".into(), ..there_now.content.clone() };
    assert!(emil.change_mail_draft(draft.id, &content).await.unwrap().is_styled);
    let raw = until!("the new subject", there(&service, |raw| raw.contains("Subject: Our boat"))).text();
    assert!(raw.contains("color: red") && raw.matches("Oslo").count() == 2, "once as a page and once as text: {raw}");
    let content = DraftContent { text: "Is it dry?".into(), ..content };
    assert!(!emil.change_mail_draft(draft.id, &content).await.unwrap().is_styled);
    let raw = until!("the new words", there(&service, |raw| raw.contains("<p>Is it dry?</p>"))).text();
    assert!(!raw.contains("color: red") && raw.contains("Oslo"), "{raw}");

    // Whoever writes in both places at once keeps both.
    until!("the app hearing of it", only(&emil, |draft| draft.is_synced).await);
    let content = DraftContent { text: "Written here".into(), ..content };
    emil.change_mail_draft(draft.id, &content).await.unwrap();
    go_on(&service, "three", "Subject: Our boat\n", &page("Written there"));
    let both = until!("both", Some(emil.mail_drafts().await.unwrap()).filter(|drafts| drafts.len() == 2));
    let texts: Vec<_> = both.iter().map(|draft| draft.content.text.as_str()).collect();
    assert!(texts.contains(&"Written here") && texts.contains(&"Hi Kari,\n\nWritten there"), "{texts:?}");
    until!("both being there", Some(()).filter(|()| service.letters(EMIL, DRAFTS).len() == 2));

    // What goes in one place goes in the other.
    let other = both.iter().find(|one| one.id != draft.id).unwrap().id;
    emil.remove_mail_draft(other).await.unwrap();
    let last = until!("one of them going", there(&service, |raw| raw.contains("Written here")));
    emil.restore_mail_draft(other).await.unwrap();
    until!("it coming back", Some(()).filter(|()| service.letters(EMIL, DRAFTS).len() == 2));
    service.remove(EMIL, DRAFTS, last.uid);
    assert_eq!(until!("the other going", only(&emil, |_| true).await).id, other);

    // What waits for its time is not there, or somebody could send it twice. And nothing stays behind.
    let at = Timestamp::now() + 1.hours();
    emil.send_mail(other, &SendDraft { at: Some(at), ..Default::default() }).await.unwrap();
    until!("it being gone there", Some(()).filter(|()| service.letters(EMIL, DRAFTS).is_empty()));
    emil.stop_mail(other).await.unwrap();
    until!("it being there again", there(&service, |_| true));
    emil.send_mail(other, &SendDraft::default()).await.unwrap();
    until!("it being sent", Some(()).filter(|()| !service.sent().is_empty()));
    until!("no draft being left", Some(()).filter(|()| service.letters(EMIL, DRAFTS).is_empty()));
    assert!(emil.mail_drafts().await.unwrap().is_empty());
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn an_answer_that_is_only_begun_is_no_answer() {
    let (service, hub, emil) = hub(Skills::ALL).await;
    // As at Gmail, where all mail is in one folder, drafts included.
    service.add_folder(EMIL, "All Mail", Some("\\All"));
    let mail = format!(
        "From: Kari Berg <kari@friends.example>\nTo: {EMIL}\nSubject: Dinner\nMessage-ID: <one@friends.example>\n\n\
         Friday at six?\n\nOr on Saturday?\n"
    );
    service.deliver(EMIL, &mail);
    let more = "Subject: Re: Dinner\nIn-Reply-To: <one@friends.example>\nReferences: <one@friends.example>\n";
    let quote = "<div class=\"gmail_quote\"><div class=\"gmail_attr\">On Fri, 25 Dec 2026, Kari Berg wrote:<br></div>\
                 <blockquote class=\"gmail_quote\">Friday at six?<br><br>Or on Saturday?</blockquote></div>";
    let page = format!("<div dir=\"ltr\">Friday is <b>fine</b>!</div><br>{quote}");
    service.put(EMIL, DRAFTS, &typed("begun", more, &page), &["\\Draft"], Timestamp::now());

    let mailbox = emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let draft = until!("the draft from the phone", only(&emil, |_| true).await);
    assert_eq!((draft.content.text.as_str(), draft.is_styled), ("Friday is **fine**!", false));
    let find = FindThreads { place: Place::Inbox(None), ..Default::default() };
    let line = emil.mail_threads(&find).await.unwrap().threads.remove(0);
    let whole = emil.mail_thread(line.id).await.unwrap();
    assert_eq!((whole.mails.len(), draft.thread), (1, Some(line.id)), "nobody has answered yet");
    assert_eq!(draft.quotes, Some(whole.mails[0].id), "the hub puts it below by itself");

    // Whoever writes for a while leaves nothing behind there.
    for text in ["Friday is good.", "Friday is good. I'll bring cake."] {
        let content = DraftContent { text: text.into(), ..draft.content.clone() };
        emil.change_mail_draft(draft.id, &content).await.unwrap();
        until!("the new words", there(&service, |raw| raw.contains(&format!("<p>{text}</p>"))));
    }
    until!("the old ones being gone", Some(()).filter(|()| service.letters(EMIL, "Trash").is_empty()));
    assert_eq!(service.letters(EMIL, "All Mail").len(), 2);
    let raw = there(&service, |_| true).unwrap().text();
    assert!(raw.contains("> Or on Saturday?") && raw.contains("In-Reply-To: <one@friends.example>"), "{raw}");
    let entries = emil.activity(None, Filter::Hub).await.unwrap();
    let entry = entries.items.iter().find(|item| item.title.starts_with("Synced drafts")).expect("nothing is hidden");
    assert!(entry.reason.is_some() && entry.sent.is_some(), "{entry:?}");

    // Somebody may want to keep them at home.
    let details = MailboxDetails { syncs_drafts: false, ..mailbox.details };
    emil.change_mailbox(mailbox.id, &details).await.unwrap();
    let own: Uuid = begin(&emil, "Only here", "Nobody else sees this.").await.id;
    tokio::time::sleep(Duration::from_secs(7)).await;
    assert_eq!(service.letters(EMIL, DRAFTS).len(), 1);
    assert!(!emil.mail_draft(own).await.unwrap().is_synced);
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn a_service_that_knows_little_keeps_drafts_as_well() {
    let (service, hub, emil) = hub(Skills::NONE).await;
    let other = typed("other", "Subject: Of another program\n", "Hello");
    let marked =
        service.put(EMIL, DRAFTS, &typed("marked", "Subject: Marked\n", "Gone"), &["\\Deleted"], Timestamp::now());
    service.put(EMIL, DRAFTS, &other, &["\\Draft"], Timestamp::now());
    emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    until!("the one from there", only(&emil, |draft| draft.content.subject == "Of another program").await);
    let draft = begin(&emil, "Mine", "One").await;
    until!("mine being there", Some(()).filter(|()| service.letters(EMIL, DRAFTS).len() == 3));
    let content = DraftContent { text: "Two".into(), ..draft.content };
    emil.change_mail_draft(draft.id, &content).await.unwrap();
    let new = |letter: &Letter| letter.text().contains("<p>Two</p>");
    until!(
        "the new one",
        Some(()).filter(|()| {
            let letters = service.letters(EMIL, DRAFTS);
            letters.len() == 3 && letters.iter().any(new)
        })
    );
    // The hub removes only what is its own to remove.
    assert!(service.letters(EMIL, DRAFTS).iter().any(|letter| Some(letter.uid) == marked && letter.is("\\Deleted")));

    // After a restart, everything is still the same draft.
    let hub = hub.restart().await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(emil.mail_drafts().await.unwrap().len(), 2);
    assert_eq!(service.letters(EMIL, DRAFTS).len(), 3);
    hub.running.stop().await.unwrap();
}
