//! Drafts: what goes out below them, and going on with them in another program.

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

/// A mail as somebody would read it, and not in the lines that it travels in.
fn read(raw: &[u8]) -> String {
    let mut text = String::from_utf8_lossy(raw).replace("\r\n", "\n");
    for (sign, is) in [("=\n", ""), ("=20\n", " \n"), ("=3D", "=")] {
        text = text.replace(sign, is);
    }
    text
}

struct There {
    letter: Letter,
    text: String,
}

/// The only draft at the service.
fn there(service: &PretendMail, fits: impl Fn(&str) -> bool) -> Option<There> {
    let mut all = service.letters(EMIL, DRAFTS);
    let text = read(all.first()?.text().as_bytes());
    (all.len() == 1 && fits(&text)).then(|| There { letter: all.remove(0), text })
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
    let raw = &first.text;
    assert!(raw.contains("Bcc:") && raw.contains("rose@friends.example") && raw.contains("Subject: Boat"), "{raw}");
    assert!(raw.contains("<strong>Kari</strong>") && raw.contains("Oslo") && first.letter.is("\\Draft"), "{raw}");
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
    let raw = until!("the new subject", there(&service, |raw| raw.contains("Subject: Our boat"))).text;
    assert!(raw.contains("color: red") && raw.matches("Oslo").count() == 2, "once as a page and once as text: {raw}");
    let content = DraftContent { text: "Is it dry?".into(), ..content };
    assert!(!emil.change_mail_draft(draft.id, &content).await.unwrap().is_styled);
    let raw = until!("the new words", there(&service, |raw| raw.contains("<p>Is it dry?</p>"))).text;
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
    service.remove(EMIL, DRAFTS, last.letter.uid);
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
    let original = draft.original.as_ref().filter(|_| draft.content.quotes).and_then(|original| original.mail);
    assert_eq!(original, Some(whole.mails[0].id), "the hub puts it below by itself");

    // Whoever writes for a while leaves nothing behind there.
    for text in ["Friday is good.", "Friday is good. I'll bring cake."] {
        let content = DraftContent { text: text.into(), ..draft.content.clone() };
        emil.change_mail_draft(draft.id, &content).await.unwrap();
        until!("the new words", there(&service, |raw| raw.contains(&format!("<p>{text}</p>"))));
    }
    until!("the old ones being gone", Some(()).filter(|()| service.letters(EMIL, "Trash").is_empty()));
    assert_eq!(service.letters(EMIL, "All Mail").len(), 2);
    let raw = there(&service, |_| true).unwrap().text;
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
    let new = |letter: &Letter| read(letter.text().as_bytes()).contains("<p>Two</p>");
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

/// A mail that somebody designed, with a picture that came with it, one that did not, and a file.
fn designed() -> String {
    format!(
        "From: Shop <news@shop.example>\nTo: {EMIL}\nSubject: Boats\nMessage-ID: <boats@shop.example>\nMIME-Version: 1.0\n\
         Content-Type: multipart/mixed; boundary=m\n\n--m\nContent-Type: multipart/related; boundary=r\n\n--r\n\
         Content-Type: text/html; charset=utf-8\n\n<html><head><style>.sale {{ color: #b3261e }} \
         @media (max-width: 500px) {{ .sale {{ font-size: 30px }} }}</style></head><body bgcolor=\"#ffeecc\">\
         <p class=\"sale\">Half price</p><img src=\"cid:logo@shop\" width=\"40\">\
         <img src=\"https://shop.example/boat.png?a=1&amp;b=2\" width=\"400\">\
         <img src=\"https://shop.example/open.gif\" width=\"1\" height=\"1\"></body></html>\n--r\n\
         Content-Type: image/png; name=logo.png\nContent-ID: <logo@shop>\nContent-Transfer-Encoding: base64\n\n{PIXELS}\n--r--\n\
         --m\nContent-Type: application/pdf; name=boats.pdf\nContent-Disposition: attachment; filename=boats.pdf\n\n%PDF-1.4\n--m--\n"
    )
}

/// A picture of 4 by 4 pixels.
const PIXELS: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAIAAAAmkwkpAAAAEElEQVR4nGP4z8AARwzEcQCukw/x0F8jngAAAABJRU5ErkJggg==";

async fn only_mail(emil: &Session) -> Mail {
    let find = FindThreads { place: Place::Inbox(None), ..Default::default() };
    let line = until!("the mail", emil.mail_threads(&find).await.unwrap().threads.pop());
    emil.mail_thread(line.id).await.unwrap().mails.remove(0)
}

#[tokio::test]
async fn what_somebody_passes_on_looks_the_way_it_came() {
    let (service, hub, emil) = hub(Skills::ALL).await;
    service.deliver(EMIL, &designed());
    let mailbox = emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let details = MailboxDetails { signature: "Emil\nOslo".into(), ..mailbox.details };
    emil.change_mailbox(mailbox.id, &details).await.unwrap();
    let mail = only_mail(&emil).await;
    let draft = emil.begin_mail(&NewDraft { mailbox: None, begins: Some(Begins::PassOn(mail.id)) }).await.unwrap();
    let names: Vec<_> = draft.files.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(names, ["boats.pdf"], "the picture is where it was");
    let original = draft.original.unwrap();
    assert_eq!((original.mail, original.is_passed_on, original.at), (Some(mail.id), true, Some(mail.at)));
    assert_eq!(original.from.unwrap().address, "news@shop.example");

    // Whoever writes sees what goes out below, before it does.
    let shown = emil.draft_original(draft.id).await.unwrap();
    assert!(shown.html.contains("Forwarded message") && shown.html.contains("Half price"), "{}", shown.html);
    assert_eq!(shown.pictures, 2, "what counts readers is gone: {}", shown.html);
    assert!(emil.draft_picture(draft.id, 0).await.unwrap().starts_with(b"\x89PNG"));

    // It still goes out once the original is gone for good.
    let thread = mail.id;
    let to_trash = Change::Move(FolderRole::Trash);
    let line = emil.mail_thread(thread).await.unwrap().line.id;
    emil.change_mail(vec![line], to_trash).await.unwrap();
    assert_eq!(emil.erase_mail(&Erase::Threads(vec![line])).await.unwrap().mails, 1);
    let draft = emil.mail_draft(draft.id).await.unwrap();
    assert!(draft.original.as_ref().is_some_and(|original| original.mail.is_none() && original.is_passed_on));
    assert!(emil.draft_original(draft.id).await.unwrap().html.contains("Half price"));
    let content = DraftContent {
        to: vec![Party::new("Kari", "kari@friends.example")],
        text: "Look at **this**!".into(),
        ..draft.content
    };
    emil.change_mail_draft(draft.id, &content).await.unwrap();
    emil.send_mail(draft.id, &SendDraft::default()).await.unwrap();
    until!("it being sent", Some(()).filter(|()| !service.sent().is_empty()));
    let raw = read(&service.sent().remove(0).raw);
    let place = |what: &str| raw.rfind(what).unwrap_or_else(|| panic!("no {what} in {raw}"));
    assert!(place("<strong>this</strong>") < place("-- <br>") && place("-- <br>") < place("Forwarded message"));
    assert!(raw.contains("<p class=\"sale\" style=\"color: #b3261e;\">Half price</p>"), "{raw}");
    assert!(raw.contains("background-color: #ffeecc") && raw.contains("@media (max-width: 500px)"), "{raw}");
    assert!(raw.contains("https://shop.example/boat.png?a=1&amp;b=2") && !raw.contains("open.gif"), "{raw}");
    let name = raw.split("src=\"cid:").nth(1).and_then(|rest| rest.split('"').next()).unwrap();
    assert!(raw.contains(&format!("Content-ID: <{name}>")) && raw.contains("multipart/related"), "{raw}");
    assert!(raw.contains("boats.pdf") && raw.contains("Subject: Fwd: Boats"), "{raw}");
    hub.running.stop().await.unwrap();
}

#[tokio::test]
async fn people_decide_what_goes_out_below_an_answer() {
    let (service, hub, emil) = hub(Skills::ALL).await;
    service.deliver(EMIL, &designed());
    let mailbox = emil.add_mailbox(&NewAccount::mailbox(EMIL, "abcd efgh")).await.unwrap();
    let details = MailboxDetails { signature: "Emil\nOslo".into(), ..mailbox.details };
    emil.change_mailbox(mailbox.id, &details).await.unwrap();
    let mail = only_mail(&emil).await;
    let answer = NewDraft { mailbox: None, begins: Some(Begins::Answer(mail.id)) };
    let draft = emil.begin_mail(&answer).await.unwrap();
    assert!(draft.content.signs && draft.content.quotes && draft.files.is_empty());
    let write = async |draft: &Draft, content: DraftContent| {
        emil.change_mail_draft(draft.id, &content).await.unwrap();
    };
    write(&draft, DraftContent { text: "How long is it?".into(), ..draft.content.clone() }).await;
    let raw = until!("it being there", there(&service, |raw| raw.contains("How long is it?"))).text;
    assert!(raw.contains("Half price") && raw.contains("> Half price") && raw.contains("Oslo"), "{raw}");
    assert!(raw.contains("cid:") && raw.contains("Content-ID"), "{raw}");

    // Somebody goes on with it in another program, which has the original in it with its picture.
    until!("the app hearing of it", only(&emil, |draft| draft.is_synced).await);
    let signature = "<div>-- <br>Emil<br>Oslo</div>";
    let quote = "<div class=\"gmail_quote\"><div>On Fri, 25 Dec 2026, Shop wrote:<br></div><blockquote>\
                 <p style=\"color: #b3261e\">Half price</p><img src=\"cid:ii_1\"></blockquote></div>";
    let raw = format!(
        "From: {EMIL}\nTo: news@shop.example\nSubject: Re: Boats\nMessage-ID: <phone@phone.example>\n\
         In-Reply-To: <boats@shop.example>\nReferences: <boats@shop.example>\nMIME-Version: 1.0\n\
         Content-Type: multipart/related; boundary=r\n\n--r\nContent-Type: text/html\n\n\
         <div>How long is it, and how old?</div>{signature}{quote}\n--r\nContent-Type: image/png; name=logo.png\n\
         Content-ID: <ii_1>\nContent-Transfer-Encoding: base64\n\n{PIXELS}\n--r--\n"
    );
    let old = there(&service, |_| true).unwrap().letter.uid;
    service.put(EMIL, DRAFTS, &raw, &["\\Draft"], Timestamp::now());
    service.remove(EMIL, DRAFTS, old);
    let draft = until!("the words from the phone", only(&emil, |draft| draft.content.text.contains("how old")).await);
    assert_eq!(draft.content.text, "How long is it, and how old?");
    assert!(draft.content.quotes && draft.content.signs && !draft.is_styled && draft.files.is_empty(), "{draft:?}");

    // Neither of them has to go along.
    write(&draft, DraftContent { signs: false, quotes: false, ..draft.content.clone() }).await;
    let raw = until!("only the words", there(&service, |raw| !raw.contains("Half price"))).text;
    assert!(raw.contains("how old?") && !raw.contains("Oslo") && !raw.contains("Content-ID"), "{raw}");
    assert!(raw.contains("In-Reply-To: <boats@shop.example>"), "it is still an answer: {raw}");
    write(&draft, draft.content.clone()).await;
    until!("all of it again", there(&service, |raw| raw.contains("Half price") && raw.contains("Oslo")));
    hub.running.stop().await.unwrap();
}
