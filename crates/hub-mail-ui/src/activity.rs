//! What happened to a conversation, or to all mail lately: who did it, when and why, and what a model got to read for it.
//! So nobody has to guess why an email is where it is.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, Entity, Role, SharedString, Window, div, px};
use hub_app::{Account, HomeAssistant, Loaded, failure, on_change, online};
use hub_chat_ui::{days::day_name, model_input};
use hub_client::{
    Error, Session,
    protocol::{
        ai::AiChoice,
        contacts::{CONTACTS, KNOWN},
        mail::{Author, Deed, Did, MAIL, Party, Thread},
    },
};
use hub_ui::{ActiveStyle, Button, DetailRows, Icon, Kind, StyledText, motion::Appears, open_one_beside, region};
use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};
use uuid::Uuid;

use crate::{post::Post, when, who, words};

const WIDTH: f32 = 540.;
const FACE: f32 = 30.;

/// Where somebody goes from here.
pub enum Go {
    Open(Uuid),
    Rules,
}

type OnGo = Rc<dyn Fn(Go, &mut App)>;

#[derive(Clone)]
enum What {
    /// Somebody wrote it, or the person did.
    Mail {
        from: Party,
        is_mine: bool,
    },
    Did(Deed),
}

#[derive(Clone)]
struct Entry {
    at: Timestamp,
    what: What,
    mailbox: Uuid,
    /// The conversation it happened to, where that is not plain.
    about: Option<(Uuid, SharedString)>,
}

pub struct Activity {
    /// None is all mail.
    thread: Option<Uuid>,
    found: Loaded<Vec<Entry>>,
    /// How many parts of it are in view, and what comes after them.
    parts: usize,
    next: Option<i64>,
    is_loading: bool,
    post: Entity<Post>,
    go: OnGo,
}

/// Shows it next to the page. Whoever asks for the same once more gets the window that is there.
pub fn open(thread: Option<Uuid>, go: impl Fn(Go, &mut App) + 'static, window: &mut Window, cx: &mut App) {
    let (key, title) = match thread {
        Some(thread) => (format!("mail-activity-{thread}"), "Activity"),
        None => ("mail-activity".to_owned(), "Mail activity"),
    };
    let make = move |_: &mut Window, cx: &mut App| cx.new(|cx| Activity::new(thread, Rc::new(go), cx));
    open_one_beside(key, title, px(WIDTH), make, window, cx);
}

/// The mails and all that happened to them, the newest first.
fn whole(thread: &Thread, history: Vec<Deed>) -> Vec<Entry> {
    let mailbox = thread.line.mailbox;
    // What the assistant has sent is there already, with who did it.
    let sent: Vec<Uuid> = history
        .iter()
        .flat_map(|deed| &deed.did)
        .filter_map(|did| if let Did::Sent { mail, .. } = did { Some(*mail) } else { None })
        .collect();
    let mails = thread.mails.iter().filter(|mail| !sent.contains(&mail.id)).map(|mail| Entry {
        at: mail.at,
        what: What::Mail { from: mail.from.clone(), is_mine: mail.is_mine },
        mailbox,
        about: None,
    });
    let deeds = history.into_iter().map(|deed| Entry { at: deed.at, what: What::Did(deed), mailbox, about: None });
    let mut all: Vec<Entry> = deeds.chain(mails).collect();
    all.sort_by_key(|entry| std::cmp::Reverse(entry.at));
    all
}

async fn fetch(session: Session, thread: Option<Uuid>, parts: usize) -> Result<(Vec<Entry>, Option<i64>), Error> {
    if let Some(id) = thread {
        let thread = session.mail_thread(id).await?;
        return Ok((whole(&thread, session.mail_history(id).await?), None));
    }
    let (mut all, mut next) = (vec![], None);
    for _ in 0..parts {
        let part = session.mail_activity(next).await?;
        all.extend(part.deeds.into_iter().map(|one| Entry {
            at: one.deed.at,
            what: What::Did(one.deed),
            mailbox: one.mailbox,
            about: Some((one.thread, words::subject(&one.subject))),
        }));
        next = part.next;
        if next.is_none() {
            break;
        }
    }
    Ok((all, next))
}

/// Everything that was done at once, as one sentence.
fn deeds(did: &[Did]) -> String {
    let time = |at: Timestamp| when::until(at);
    let mut words: Vec<String> = did.iter().map(|did| did.in_words(time)).collect();
    for words in words.iter_mut().skip(1) {
        if let Some(first) = words.get(..1).map(str::to_lowercase) {
            words.replace_range(..1, &first);
        }
    }
    words.join(", ")
}

/// Which model it was, and whether the mail left the home for it.
pub fn model(by: &AiChoice) -> String {
    match by.at_home {
        true => format!("{} (local)", by.name),
        false => format!("{} ({}, cloud)", by.name, by.provider),
    }
}

/// What stands for whoever has no face.
pub fn sign(by: &Author) -> Icon {
    match by {
        Author::Person => Icon::Person,
        Author::Assistant | Author::Sorter => Icon::Assistant,
        Author::Rule { .. } => Icon::Named("filter"),
        Author::Hub => Icon::Home,
        Author::Service => Icon::Cloud,
        Author::Elsewhere => Icon::Devices,
        Author::ToDo => Icon::Named("chores"),
    }
}

/// Who has put a conversation where it is, for whoever wonders. Nothing if it was the person. `service` is where their
/// mailbox is.
pub fn moved(deed: &Deed, service: &str, cx: &App) -> Option<String> {
    let (role, name) = deed.moved_to()?;
    let place = role.map_or(name, |role| role.name());
    let by = match deed.by {
        Author::Person => return None,
        Author::Assistant | Author::Sorter => HomeAssistant::called(cx).to_string(),
        Author::Rule { .. } => "a rule".into(),
        Author::Hub => return Some(format!("Moved to {place} automatically")),
        Author::Service => service.to_owned(),
        Author::Elsewhere => "another app or device".into(),
        Author::ToDo => "To-do".into(),
    };
    Some(format!("Moved to {place} by {by}"))
}

impl Activity {
    fn new(thread: Option<Uuid>, go: OnGo, cx: &mut Context<Self>) -> Self {
        on_change(cx, &[MAIL, CONTACTS, KNOWN], |this, cx| this.load(cx));
        let post = Post::of(cx);
        let mut this = Self { thread, found: Loaded::Loading, parts: 1, next: None, is_loading: false, post, go };
        this.load(cx);
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.is_loading = true;
        let answer = online(cx, fetch(Account::session(cx), self.thread, self.parts));
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| {
                this.is_loading = false;
                match answer {
                    Ok((all, next)) => (this.found, this.next) = (Loaded::Ready(all), next),
                    Err(error) if this.found.ready().is_none() => this.found = Loaded::Failed(failure(&error, cx)),
                    Err(_) => {}
                }
                cx.notify();
            })
        })
        .detach();
    }

    fn entry(&self, index: usize, entry: &Entry, is_last: bool, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let c = &style.colors;
        let sign = |by: &Author| {
            let round = div().flex().items_center().justify_center().size(px(FACE)).rounded_full().bg(c.subtle_hover);
            round.child(sign(by).size(px(16.)).text_color(c.text_secondary)).into_any_element()
        };
        let service = || {
            let known = self.post.read(cx).mailbox(entry.mailbox).map(|mailbox| words::service(mailbox).to_owned());
            known.unwrap_or_else(|| "your email provider".into())
        };
        let assistant = || {
            let face = HomeAssistant::face(("face", index), px(FACE), cx).into_any_element();
            (face, HomeAssistant::begins(cx).to_string())
        };
        let ((face, name), did) = match &entry.what {
            What::Mail { is_mine: true, .. } => (self.me(cx), "Sent an email".to_owned()),
            What::Mail { from, .. } => {
                let face = who::avatar(from, px(FACE)).into_any_element();
                ((face, from.called().to_owned()), "Sent an email".into())
            }
            What::Did(deed) => {
                let by = match &deed.by {
                    Author::Person => self.me(cx),
                    Author::Assistant | Author::Sorter => assistant(),
                    Author::Rule { .. } => (sign(&deed.by), "Rule".into()),
                    Author::Hub => (sign(&deed.by), "Hub".into()),
                    Author::Service => (sign(&deed.by), hub_app::words::capital(&service())),
                    Author::Elsewhere => (sign(&deed.by), "Another app or device".into()),
                    Author::ToDo => (sign(&deed.by), "To-do".into()),
                };
                (by, deeds(&deed.did))
            }
        };
        let time = region().time(TimeZone::system().to_datetime(entry.at).time());
        let head = div()
            .flex()
            .items_baseline()
            .gap(px(8.))
            .child(div().flex_1().min_w_0().truncate().text_strong(&style).child(name))
            .child(div().flex_none().text_caption(&style).child(time));
        let about = entry.about.clone().map(|(thread, subject)| {
            let go = self.go.clone();
            div()
                .id(("about", index))
                .role(Role::Link)
                .aria_label(subject.clone())
                .truncate()
                .text_body(&style)
                .text_color(c.accent_text)
                .cursor_pointer()
                .hover(|this| this.underline())
                .on_click(move |_, _, cx| go(Go::Open(thread), cx))
                .child(subject)
        });
        let details = match &entry.what {
            What::Did(deed) => self.details(index, deed),
            What::Mail { .. } => None,
        };
        // A line leads from each one to what was before it.
        let line = (!is_last).then(|| div().flex_1().w(px(1.)).bg(c.divider));
        div()
            .flex()
            .gap(px(12.))
            .child(div().flex_none().flex().flex_col().items_center().gap(px(4.)).child(face).children(line))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .pt(px(3.))
                    .pb(px(if is_last { 0. } else { 14. }))
                    .child(head)
                    .child(div().text_body(&style).child(did))
                    .children(about)
                    .children(details),
            )
    }

    fn me(&self, cx: &App) -> (AnyElement, String) {
        (who::my_avatar(px(FACE), cx).into_any_element(), "You".into())
    }

    /// Why it was done, and what a model got to read for it.
    fn details(&self, index: usize, deed: &Deed) -> Option<AnyElement> {
        let why = match &deed.by {
            Author::Elsewhere => Some("Changed outside the hub, for example on your phone".into()),
            Author::ToDo => Some("Changed on your list in To-do".into()),
            Author::Service => Some("It was there before the email reached your hub".into()),
            _ => deed.why.clone(),
        };
        let fits = match &deed.by {
            Author::Rule { fits, .. } => Some(hub_app::words::capital(&words::fitting(fits))),
            _ => None,
        };
        if why.is_none() && fits.is_none() && deed.model.is_none() {
            return None;
        }
        let input = deed.request.map(|request| {
            Button::new(("input", index), "Show model input")
                .icon(Icon::Chip)
                .kind(Kind::Subtle)
                .on_click(move |_, window, cx| model_input::open_request(request, window, cx))
        });
        let rules = fits.is_some().then(|| {
            let go = self.go.clone();
            Button::new(("rules", index), "Show rules")
                .icon(Icon::Named("filter"))
                .kind(Kind::Subtle)
                .on_click(move |_, _, cx| go(Go::Rules, cx))
        });
        let rows = DetailRows::new().reason(why).lines("Applies to", fits).model(deed.model.as_ref().map(model));
        let buttons: Vec<_> = rules.into_iter().chain(input).collect();
        let buttons = (!buttons.is_empty()).then(|| div().flex().gap(px(4.)).ml(px(-8.)).children(buttons));
        Some(div().flex().flex_col().gap(px(4.)).pt(px(6.)).child(rows).children(buttons).into_any_element())
    }

    fn all(&self, all: &[Entry], cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let zone = TimeZone::system();
        let today = ZonedDateTime::now().date();
        let day = |entry: &Entry| zone.to_datetime(entry.at).date();
        let mut days: Vec<AnyElement> = Vec::new();
        let mut index = 0;
        for group in all.chunk_by(|one, other| day(one) == day(other)) {
            let rows = group.iter().enumerate().map(|(at, entry)| {
                index += 1;
                self.entry(index, entry, at + 1 == group.len(), cx)
            });
            let rows: Vec<_> = rows.collect();
            let name = div().text_strong(&style).text_color(c.text_secondary).child(day_name(day(&group[0]), today));
            days.push(div().flex().flex_col().gap(px(12.)).child(name).children(rows).into_any_element());
        }
        let nothing = days.is_empty().then(|| {
            div().text_body(&style).text_color(c.text_secondary).child(
                "Nothing yet. This shows what the assistant, your rules and other apps do with your email, and why.",
            )
        });
        let more = self.next.is_some().then(|| {
            let more =
                Button::new("more", "Show more").busy(self.is_loading).on_click(cx.listener(|this, _, _, cx| {
                    this.parts += 1;
                    this.load(cx);
                    cx.notify();
                }));
            div().flex().child(more)
        });
        let has_input = all.iter().any(|entry| matches!(&entry.what, What::Did(deed) if deed.request.is_some()));
        let kept = has_input
            .then(|| div().text_caption(&style).child("Only you can see this. Model input is kept for 30 days."));
        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .children(nothing)
            .children(days)
            .children(more)
            .children(kept)
            .appears("mail-activity")
            .into_any_element()
    }
}

impl Render for Activity {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match &self.found {
            Loaded::Ready(all) => self.all(&all.clone(), cx),
            waiting => div().min_h(px(200.)).child(waiting.show(cx, |_| div().into_any_element())).into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_done_at_once_is_one_sentence() {
        let did = [
            Did::Sorted(hub_client::protocol::mail::Kind::ForYou),
            Did::NeedsReply(true),
            Did::Labeled { name: "House".into(), on: true },
        ];
        assert_eq!(deeds(&did), "Sorted into Personal, marked as needs reply, added the label House");
        assert_eq!(deeds(&[]), "");
    }

    #[test]
    fn it_says_whether_a_model_is_at_home() {
        let by = AiChoice { name: "Claude Haiku 5.5".into(), provider: "Claude".into(), ..AiChoice::default() };
        assert_eq!(model(&by), "Claude Haiku 5.5 (Claude, cloud)");
        assert_eq!(model(&AiChoice { name: "Qwen".into(), at_home: true, ..by }), "Qwen (local)");
    }
}
