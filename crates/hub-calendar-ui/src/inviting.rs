//! Inviting the guests of an event by email. The hub writes these emails and hears what the guests answer, see
//! [`hub_client::protocol::mail::GuestList`]. The app asks before anybody gets one, and says who gets what.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, SharedString, Window, component::input::TextareaState, div, px};
use hub_app::{Account, Loaded, failure, go_to_and, gone, online, went_wrong, window_used_last};
use hub_calls_ui::meeting_link;
use hub_client::{
    Error, Session,
    protocol::{
        calendar::Guest,
        contacts::{CONTACTS, Contacts},
        mail::{Changed, DRAFTS, EventGuest, GuestList, MAIL, Mailbox, News, TellGuests},
    },
};
use hub_ui::{ActiveStyle, Choice, LongField, StyledText, Sure, smooth, switch};
use jiff::civil::Date;
use uuid::Uuid;

use crate::{CALENDAR, guests::listed, open::open_event_of};

/// The part of a form that invites guests by email, with all that the app knows about them for it.
pub struct Inviting {
    /// None if it is still to be saved.
    event: Option<Uuid>,
    guests: Vec<Guest>,
    shape: Shape,
    mailboxes: Loaded<Vec<Mailbox>>,
    contacts: Loaded<Contacts>,
    list: Loaded<GuestList>,
    /// What the person says. Before that, only those hear of changes who were invited.
    is_on: Option<bool>,
    /// Where somebody has already decided to send something, there is no switch.
    is_decided: bool,
    mailbox: Option<Uuid>,
    words: Entity<TextareaState>,
}

/// What matters about an event for those who are invited to it.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Shape {
    pub is_over: bool,
    pub has_meeting: bool,
    /// Somebody has changed what the guests know about it.
    pub is_changed: bool,
}

/// Who gets what, by their names.
#[derive(Default)]
struct Whom {
    /// With their addresses.
    invited_now: Vec<String>,
    /// They have an invitation.
    invited: Vec<String>,
    /// They have one too, but do not come any more.
    removed: Vec<String>,
    without_address: Vec<String>,
}

impl Inviting {
    pub fn new(event: Option<Uuid>, guests: &[Guest], window: &mut Window, cx: &mut Context<Self>) -> Self {
        Loaded::follow(
            cx,
            &[MAIL],
            |this: &mut Self| &mut this.mailboxes,
            |session| async move { session.mailboxes().await },
        );
        Loaded::follow(
            cx,
            &[CONTACTS],
            |this: &mut Self| &mut this.contacts,
            |session| async move { session.contacts().await },
        );
        if let Some(event) = event {
            let list = move |session: Session| async move { session.guest_list(event).await };
            Loaded::follow(cx, &["events", CONTACTS, DRAFTS, MAIL], |this: &mut Self| &mut this.list, list);
        }
        Self {
            event,
            guests: guests.to_vec(),
            shape: Shape::default(),
            mailboxes: Loaded::Loading,
            contacts: Loaded::Loading,
            list: Loaded::Loading,
            is_on: None,
            is_decided: false,
            mailbox: None,
            words: cx.new(|cx| TextareaState::new(window, cx).placeholder("Add a message")),
        }
    }

    /// How the event is in the form.
    pub fn follow(&mut self, guests: &[Guest], shape: Shape, cx: &mut Context<Self>) {
        if (self.guests.as_slice(), self.shape) != (guests, shape) {
            (self.guests, self.shape) = (guests.to_vec(), shape);
            cx.notify();
        }
    }

    /// Without the switch, for somebody who has chosen to send something.
    pub fn decide(&mut self, cx: &mut Context<Self>) {
        (self.is_on, self.is_decided) = (Some(true), true);
        cx.notify();
    }

    /// What the hub knows about the guests. Nothing without a mailbox.
    pub fn list(&self) -> Option<&GuestList> {
        self.list.ready()
    }

    fn whom(&self) -> Whom {
        let mut whom = Whom::default();
        let known = self.list().map(|list| list.guests.as_slice()).unwrap_or_default();
        let contacts = self.contacts.ready().map(|all| all.contacts.as_slice()).unwrap_or_default();
        for guest in &self.guests {
            let known = known.iter().find(|one| one.contact == guest.contact);
            if known.is_some_and(|known| known.is_invited) {
                whom.invited.push(guest.name.clone());
                continue;
            }
            let contact = contacts.iter().find(|contact| contact.id == guest.contact);
            match contact.and_then(|contact| contact.ways.email()) {
                Some(address) => whom.invited_now.push(format!("{} ({address})", guest.name)),
                None => whom.without_address.push(guest.name.clone()),
            }
        }
        let is_removed = |one: &&EventGuest| one.is_invited && !self.guests.iter().any(|g| g.contact == one.contact);
        whom.removed = known.iter().filter(is_removed).map(|one| one.name.clone()).collect();
        whom
    }

    /// Whether the person can send anybody an email about this.
    fn is_possible(&self, whom: &Whom) -> bool {
        let is_theirs = self.list().is_none_or(|list| list.host.is_none() && (!list.is_over || self.event.is_none()));
        let has_somebody = !(whom.invited_now.is_empty() && whom.invited.is_empty() && whom.removed.is_empty());
        let has_mailbox = self.mailboxes.ready().is_some_and(|all| !all.is_empty());
        is_theirs && has_somebody && has_mailbox && !self.shape.is_over
    }

    fn is_on(&self, whom: &Whom) -> bool {
        self.is_possible(whom) && self.is_on.unwrap_or(!whom.invited.is_empty() || !whom.removed.is_empty())
    }

    /// Whether there is somebody to invite who has not got an invitation and does not get one now.
    pub fn can_invite(&self) -> bool {
        let is_waiting = |list: &GuestList| list.waiting().any(|(_, news)| news == News::Invite);
        self.list().is_some_and(is_waiting) && self.mailboxes.ready().is_some_and(|all| !all.is_empty())
    }

    /// Whether emails go out once the event is saved.
    pub fn sends(&self) -> bool {
        let whom = self.whom();
        let has_news = !whom.invited_now.is_empty() || !whom.removed.is_empty();
        self.is_on(&whom) && (has_news || self.shape.is_changed && !whom.invited.is_empty())
    }

    /// What to do once the event is saved, or nothing.
    pub fn how(&self, cx: &App) -> Option<TellGuests> {
        let whom = self.whom();
        if self.is_on(&whom) {
            let words = self.words.read(cx).value().trim().to_owned();
            return Some(TellGuests { mailbox: self.from().map(|from| from.id), words, ..TellGuests::default() });
        }
        // Whoever turns it off has decided, so nobody has to ask again.
        let knows = self.is_possible(&whom) && !(whom.invited.is_empty() && whom.removed.is_empty());
        knows.then(|| TellGuests { quietly: true, ..TellGuests::default() })
    }

    /// The mailbox where the emails come from. It stays the same for everybody who is invited to an event.
    fn from(&self) -> Option<&Mailbox> {
        let all = self.mailboxes.ready()?;
        let first = self.list().and_then(|list| list.mailbox).filter(|_| self.has_invited());
        let chosen = first.or(self.mailbox);
        chosen.and_then(|id| all.iter().find(|mailbox| mailbox.id == id)).or(all.first())
    }

    fn has_invited(&self) -> bool {
        self.list().is_some_and(|list| list.guests.iter().any(|guest| guest.is_invited))
    }

    /// Who gets what, in full sentences.
    fn explained(&self, whom: &Whom, is_on: bool) -> Vec<String> {
        let mut lines = vec![];
        let Whom { invited_now, invited, removed, without_address } = whom;
        let one = |names: &[String], one: &'static str, more: &'static str| if names.len() == 1 { one } else { more };
        if is_on {
            if let Some(from) = self.from().filter(|_| !invited_now.is_empty()) {
                let link = if self.shape.has_meeting { "video meeting link, " } else { "" };
                lines.push(format!(
                    "{} {} an invitation from {} with the title, time, location, {link}notes and guest list. They can \
                     accept or decline in their own calendar app, and you'll see their {} here.",
                    listed(invited_now),
                    one(invited_now, "gets", "get"),
                    from.address,
                    one(invited_now, "reply", "replies"),
                ));
            }
            if !invited.is_empty() {
                let gets = one(invited, "gets", "get");
                let update = "an update if you change the title, time, location or notes";
                lines.push(format!("{} {gets} {update}.", listed(invited)));
            }
            if !removed.is_empty() {
                let gets = one(removed, "gets", "get");
                lines.push(format!("{} {gets} an email saying they're no longer invited.", listed(removed)));
            }
            if !without_address.is_empty() {
                lines.push(format!(
                    "{} {} no email address in your contacts, so they won't get an invitation.",
                    listed(without_address),
                    one(without_address, "has", "have"),
                ));
            }
        } else if !invited.is_empty() || !removed.is_empty() {
            let all = [invited.as_slice(), removed].concat();
            lines.push(format!("{} won't get an email about what you change now.", listed(&all)));
        }
        lines
    }
}

impl Render for Inviting {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let whom = self.whom();
        let line = |words: String| div().text_caption(&style).child(words);
        let has_guests = !self.guests.is_empty() || !whom.removed.is_empty();
        let host = self.list().and_then(|list| list.host.clone());
        let content = if !has_guests || self.shape.is_over {
            None
        } else if let Some(host) = host {
            let words = format!("{host} sends the invitations to this event, so only they can invite guests by email.");
            Some(div().child(line(words)))
        } else if self.mailboxes.ready().is_some_and(Vec::is_empty) {
            Some(div().child(line("To invite guests by email, connect a mailbox in Mail.".into())))
        } else if self.is_possible(&whom) {
            let is_on = self.is_on(&whom);
            let is_first = whom.invited.is_empty() && whom.removed.is_empty();
            let change = cx.listener(|this, on: &bool, _, cx| {
                this.is_on = Some(*on);
                cx.notify();
            });
            let label = if is_first { "Invite by email" } else { "Email guests about changes" };
            let choice = (!self.is_decided)
                .then(|| switch("invite", label, is_on, cx, move |on, window, cx| change(&on, window, cx)));
            let all = self.mailboxes.ready().map(Vec::as_slice).unwrap_or_default();
            let from = (is_on && all.len() > 1 && !self.has_invited()).then(|| {
                let ids: Vec<Uuid> = all.iter().map(|mailbox| mailbox.id).collect();
                let selected = self.from().and_then(|from| ids.iter().position(|id| *id == from.id));
                let options = all.iter().map(|mailbox| mailbox.address.clone().into()).collect();
                let pick = cx.listener(move |this, index: &usize, _, cx| {
                    this.mailbox = Some(ids[*index]);
                    cx.notify();
                });
                let choice = Choice::new("invite-from", options, selected).label("From");
                choice.on_pick(move |index, window, cx| pick(&index, window, cx))
            });
            // Not only once something is different, or the fields below it would move while somebody types in them.
            let message = is_on.then(|| LongField::new(&self.words, "Message").height(px(56.)));
            let lines = self.explained(&whom, is_on).into_iter().map(line);
            let lines = div().flex().flex_col().gap(px(6.)).children(lines);
            let more = smooth("invite-more").children(from.map(|from| div().pt(px(10.)).child(from)));
            let more = more.children(message.map(|message| div().pt(px(10.)).child(message)));
            Some(
                div()
                    .flex()
                    .flex_col()
                    .children(choice)
                    .child(div().when(!self.is_decided, |this| this.pt(px(6.))).child(lines))
                    .child(more),
            )
        } else {
            None
        };
        let begins = if self.is_decided { px(0.) } else { px(12.) };
        smooth("inviting").children(content.map(|content| content.pt(begins)))
    }
}

/// Tells the guests of these events what is new for them, or remembers that they need not know. They are one event and
/// what became of a part of it. `meeting` is the chat of the video meeting, whose link the guests get.
pub fn tell(events: Vec<Uuid>, how: TellGuests, meeting: Option<Uuid>, day: Date, cx: &mut App) {
    let Some(event) = events.last().copied() else { return };
    let link = meeting.filter(|_| !how.quietly).map(|chat| meeting_link(chat, true, cx));
    let session = Account::session(cx);
    cx.spawn(async move |cx| {
        let link = match link {
            Some(link) => match link.await {
                Ok(link) => Some(link),
                Err(why) => return cx.update(|cx| not_told(event, day, &why, cx)),
            },
            None => None,
        };
        let asked = events.clone();
        let told = cx.update(|cx| online(cx, tell_all(session, asked, TellGuests { link, ..how }))).await;
        cx.update(|cx| match told {
            Ok(guests) => {
                let Some(words) = on_their_way(&guests) else { return };
                gone(words, move |session| stop(session, events), cx);
            }
            Err(error) => {
                let why = failure(&error, cx);
                not_told(event, day, &why, cx);
            }
        });
    })
    .detach();
}

/// Those who get an email now.
async fn tell_all(session: Session, events: Vec<Uuid>, how: TellGuests) -> Result<Vec<EventGuest>, Error> {
    let mut told: Vec<EventGuest> = vec![];
    for event in events {
        // An event can be over, or somebody else invites its guests.
        let is_open = |list: &GuestList| list.host.is_none() && !list.is_over;
        if !guests_of(&session, event).await?.is_some_and(|list| is_open(&list)) {
            continue;
        }
        let list = session.tell_guests(event, &how).await?;
        for guest in list.guests.into_iter().filter(|guest| guest.is_on_its_way) {
            if !told.iter().any(|one| (one.contact, one.news) == (guest.contact, guest.news)) {
                told.push(guest);
            }
        }
    }
    Ok(told)
}

/// None if nobody was ever invited to it, and it is gone.
async fn guests_of(session: &Session, event: Uuid) -> Result<Option<GuestList>, Error> {
    match session.guest_list(event).await {
        Ok(list) => Ok(Some(list)),
        Err(error) if error.is_not_found() => Ok(None),
        Err(error) => Err(error),
    }
}

/// Stops all of it that has not gone out yet.
async fn stop(session: Session, events: Vec<Uuid>) -> Result<(), Error> {
    let mut stopped = Ok(());
    let mut is_any = false;
    // The last one is a part of the others, which stop along with it.
    for event in events.into_iter().rev() {
        match session.stop_telling(event).await {
            Ok(_) => is_any = true,
            Err(error) => stopped = stopped.and(Err(error)),
        }
    }
    if is_any { Ok(()) } else { stopped }
}

fn not_told(event: Uuid, day: Date, why: &SharedString, cx: &mut App) {
    let open = move |cx: &mut App| {
        go_to_and(CALENDAR.id, move |window, cx| open_event_of(event, day, window, cx), cx);
    };
    went_wrong(format!("The event was saved, but its guests didn't get an email. {why}"), open, cx);
}

/// What the app says while the emails can still be stopped.
fn on_their_way(guests: &[EventGuest]) -> Option<String> {
    let mut names: Vec<&str> = vec![];
    for guest in guests {
        if !names.contains(&guest.name.as_str()) {
            names.push(&guest.name);
        }
    }
    let are_all = |news: News| guests.iter().all(|guest| guest.news == Some(news));
    let what = match names.len() {
        0 => return None,
        1 if are_all(News::Invite) => "an invitation",
        1 if are_all(News::Cancel) => "a cancellation",
        1 => "an update",
        _ if are_all(News::Invite) => "invitations",
        _ if are_all(News::Cancel) => "cancellations",
        _ => "updates",
    };
    Some(format!("Sending {what} to {}…", listed(&names)))
}

/// Asks whether the guests should hear of a change that was not made in the form, if the person has invited any of them.
/// `was` are those who came before it.
pub fn ask(events: Vec<Uuid>, title: String, was: &[Guest], day: Date, cx: &mut App) {
    let me = cx.global::<Account>().me.person.id;
    if !was.iter().any(|guest| guest.invited_by == Some(me)) {
        return;
    }
    let (session, asked) = (Account::session(cx), events.clone());
    let lists = online(cx, async move {
        let mut lists = vec![];
        for event in asked {
            lists.extend(guests_of(&session, event).await?.filter(GuestList::is_outdated));
        }
        Ok::<_, Error>(lists)
    });
    cx.spawn(async move |cx| {
        // If it cannot be asked now, a notice on Home does it later.
        let Ok(lists) = lists.await else { return };
        let Some((heading, words, yes)) = what_they_miss(&lists, &title) else { return };
        let send = |quietly| {
            let events = events.clone();
            move |cx: &mut App| {
                tell(events.clone(), TellGuests { quietly, ..TellGuests::default() }, None, day, cx);
            }
        };
        cx.update(|cx| {
            // They may have changed it in the small window of the event, which is no page.
            let Some(window) = cx.active_window().or_else(|| window_used_last(cx)) else { return };
            let _ = window.update(cx, |_, window, cx| {
                Sure::either(heading, words, (yes, send(false)), ("Don't send", send(true)), window, cx);
            });
        });
    })
    .detach();
}

/// A question about those who know something that is wrong now, and the button that tells them.
fn what_they_miss(lists: &[GuestList], title: &str) -> Option<(&'static str, String, &'static str)> {
    let (names, is_cancelled) = outdated(lists)?;
    let is_one = names.len() == 1;
    let was = if is_one { "was" } else { "were" };
    let who = listed(&names);
    Some(if is_cancelled {
        let expect = if is_one { "expects" } else { "expect" };
        (
            "Send cancellation?",
            format!("{who} {was} invited by email and still {expect} “{title}”."),
            "Send cancellation",
        )
    } else {
        let miss = not_known(lists, is_one);
        ("Send update?", format!("{who} {was} invited by email and {miss} yet."), "Send update")
    })
}

/// Who they are, and whether all of them have to hear that nothing comes of it.
pub fn outdated(lists: &[GuestList]) -> Option<(Vec<&str>, bool)> {
    let (mut names, mut is_cancelled) = (vec![], true);
    for (guest, news) in lists.iter().flat_map(GuestList::waiting).filter(|(_, news)| *news != News::Invite) {
        is_cancelled &= news == News::Cancel;
        if !names.contains(&guest.name.as_str()) {
            names.push(guest.name.as_str());
        }
    }
    (!names.is_empty()).then_some((names, is_cancelled))
}

/// Such as `doesn't know the new time`.
pub fn not_known(lists: &[GuestList], is_one: bool) -> String {
    let is_moved = lists.iter().any(|list| list.changed.contains(&Changed::Time));
    let what = if is_moved { "the new time" } else { "about the changes" };
    format!("{} know {what}", if is_one { "doesn't" } else { "don't" })
}

#[cfg(test)]
mod tests {
    use hub_client::protocol::mail::Party;

    use super::*;

    fn guest(name: &str, news: Option<News>) -> EventGuest {
        EventGuest {
            contact: Uuid::now_v7(),
            name: name.into(),
            party: Some(Party::new(name, format!("{name}@friends.example"))),
            is_invited: news != Some(News::Invite),
            answer: None,
            words: String::new(),
            news,
            is_on_its_way: false,
        }
    }

    #[test]
    fn it_says_what_is_on_its_way() {
        let (kari, erik) = (guest("Kari", Some(News::Invite)), guest("Erik", Some(News::Invite)));
        assert_eq!(on_their_way(&[]), None);
        assert_eq!(on_their_way(std::slice::from_ref(&kari)).unwrap(), "Sending an invitation to Kari…");
        assert_eq!(on_their_way(&[kari.clone(), erik]).unwrap(), "Sending invitations to Kari and Erik…");
        let mixed = [kari, guest("Per", Some(News::Update))];
        assert_eq!(on_their_way(&mixed).unwrap(), "Sending updates to Kari and Per…");
        assert_eq!(on_their_way(&[guest("Per", Some(News::Cancel))]).unwrap(), "Sending a cancellation to Per…");
    }

    #[test]
    fn it_asks_only_about_those_who_know_something_wrong() {
        let list = |guests, changed| GuestList { guests, changed, ..GuestList::default() };
        let fine = list(vec![guest("Kari", None), guest("Erik", Some(News::Invite))], vec![]);
        assert_eq!(what_they_miss(&[fine.clone()], "Dinner"), None);
        let moved = list(vec![guest("Kari", Some(News::Update))], vec![Changed::Time]);
        let (_, words, yes) = what_they_miss(&[fine, moved], "Dinner").unwrap();
        assert_eq!(
            (words.as_str(), yes),
            ("Kari was invited by email and doesn't know the new time yet.", "Send update")
        );
        let gone = list(vec![guest("Kari", Some(News::Cancel)), guest("Per", Some(News::Cancel))], vec![]);
        let (_, words, yes) = what_they_miss(&[gone], "Dinner").unwrap();
        assert_eq!(
            (words.as_str(), yes),
            ("Kari and Per were invited by email and still expect “Dinner”.", "Send cancellation")
        );
    }
}
