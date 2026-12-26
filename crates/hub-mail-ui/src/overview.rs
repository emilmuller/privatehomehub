//! What the mail of the last days comes down to: what to do, with replies to choose from, and what is new.

use std::{collections::HashSet, time::Duration};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, Entity, EventEmitter, Role, SharedString, Window, div, px};
use hub_app::{Account, HomeAssistant, Loaded, failure, on_change, online, online_aside, words::many};
use hub_chat_ui::days::short_time;
use hub_client::protocol::{
    contacts::{CONTACTS, KNOWN},
    mail::{
        AnswerInvitation, Change, Invitation, MAIL, MailAccess, Overview as Found, OverviewLine, ReplyIdea, ThreadLine,
    },
};
use hub_ui::{
    ActiveStyle, AssistantIcon, Button, Field, Icon, Kind, Scrolls, StyledText, Tick, motion::Appears, smooth, to_go_to,
};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::{
    ENVELOPE,
    ideas::ideas,
    invitation::{self, Deed, Shown, Size},
    post::Post,
    who, words,
};

const WIDEST: f32 = 720.;
/// As long as a tick takes to fill.
const TICKS: Duration = Duration::from_millis(320);
/// As long as a line takes to close.
const CLOSES: Duration = Duration::from_millis(320);

pub struct Overview {
    found: Loaded<Found>,
    post: Entity<Post>,
    question: Entity<InputState>,
    /// Just ticked, and not told to the hub yet.
    ticked: HashSet<Uuid>,
    /// Not there any more. They are still in the list while they close.
    closing: HashSet<Uuid>,
    /// Counts questions to the hub, so that a late answer does not replace a newer one.
    asked: usize,
}

/// What the page has to do about it.
pub enum Go {
    Open(Uuid),
    /// Opens it with the reply that somebody chose.
    Take(Uuid, ReplyIdea),
    Change(Uuid, Change),
    Newsletters,
    /// What the assistant, the rules and other apps did with all of it.
    Activity,
}

impl EventEmitter<Go> for Overview {}

/// The lines as they are now, and in between those that just went.
fn with_closing(new: Vec<OverviewLine>, old: &[OverviewLine]) -> (Vec<OverviewLine>, HashSet<Uuid>) {
    let stay: HashSet<Uuid> = new.iter().map(|one| one.line.id).collect();
    let mut lines = new;
    let mut closing = HashSet::new();
    for (index, one) in old.iter().enumerate().filter(|(_, one)| !stay.contains(&one.line.id)) {
        lines.insert(index.min(lines.len()), one.clone());
        closing.insert(one.line.id);
    }
    (lines, closing)
}

impl Overview {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // What else somebody has at a time changes what fits.
        on_change(cx, &[MAIL, CONTACTS, KNOWN, "events"], |this, cx| this.load(cx));
        let post = Post::of(cx);
        cx.observe(&post, |_, _, cx| cx.notify()).detach();
        let question = cx.new(|cx| InputState::new(window, cx).placeholder("Ask about your mail"));
        cx.subscribe_in(&question, window, |_, question, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                let words = question.read(cx).value().trim().to_owned();
                if !words.is_empty() {
                    question.update(cx, |question, cx| question.set_value("", window, cx));
                    cx.defer(move |cx| hub_chat_ui::ask(words, cx));
                }
            }
        })
        .detach();
        let mut this =
            Self { found: Loaded::Loading, post, question, ticked: HashSet::new(), closing: HashSet::new(), asked: 0 };
        this.load(cx);
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.asked += 1;
        let (asked, session) = (self.asked, Account::session(cx));
        let call = async move { session.mail_overview().await };
        let answer = if self.found.ready().is_some() { online_aside(cx, call) } else { online(cx, call) };
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                if this.asked != asked {
                    return;
                }
                match answer {
                    Ok(found) => this.take_in(found, cx),
                    Err(error) if this.found.ready().is_none() => this.found = Loaded::Failed(failure(&error, cx)),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn take_in(&mut self, mut found: Found, cx: &mut Context<Self>) {
        if let Some(old) = self.found.ready() {
            // A second answer may come while they still close, so these go now.
            let old: Vec<_> = old.to_do.iter().filter(|one| !self.closing.contains(&one.line.id)).cloned().collect();
            (found.to_do, self.closing) = with_closing(found.to_do, &old);
        }
        self.found = Loaded::Ready(found);
        if self.closing.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CLOSES).await;
            let _ = this.update(cx, |this, cx| {
                let closing = std::mem::take(&mut this.closing);
                if let Loaded::Ready(found) = &mut this.found {
                    found.to_do.retain(|one| !closing.contains(&one.line.id));
                }
                this.ticked.retain(|id| !closing.contains(id));
                cx.notify();
            });
        })
        .detach();
    }

    /// `done` is what a tick means there.
    fn tick(&mut self, id: Uuid, done: Change, cx: &mut Context<Self>) {
        if !self.ticked.insert(id) {
            self.ticked.remove(&id);
            return cx.notify();
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TICKS).await;
            let _ = this.update(cx, |this, cx| {
                // Unless somebody changed their mind.
                if this.ticked.contains(&id) {
                    cx.emit(Go::Change(id, done));
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// The invitation in a mail that stands here.
    fn invitation_in(&mut self, mail: Uuid) -> Option<&mut Invitation> {
        let Loaded::Ready(found) = &mut self.found else { return None };
        let mut all = found.to_do.iter_mut().filter_map(|one| one.invitation.as_mut());
        all.find(|(its, _)| *its == mail).map(|(_, invitation)| &mut **invitation)
    }

    /// Once it has an answer, there is nothing left to do about it, and the line closes.
    fn answer(&mut self, mail: Uuid, said: AnswerInvitation, cx: &mut Context<Self>) {
        let Some(shown) = self.invitation_in(mail) else { return };
        let before = shown.clone();
        shown.answer = Some(said.answer);
        let this = cx.weak_entity();
        let took = move |now: Option<Invitation>, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                if let (None, Some(shown)) = (now, this.invitation_in(mail)) {
                    shown.answer = None;
                    cx.notify();
                }
            });
        };
        invitation::say(mail, &before, Some(said), took, cx);
        cx.notify();
    }

    fn invited(&self, one: &OverviewLine, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (mail, shown) = one.invitation.as_ref()?;
        let (id, mail) = (one.line.id, *mail);
        let mailbox = self.post.read(cx).mailbox(one.line.mailbox);
        let can_write = mailbox.is_some_and(|mailbox| mailbox.details.access != MailAccess::Off);
        let shown = Shown { mail, invitation: shown, size: Size::Small, can_write };
        let this = cx.weak_entity();
        let on = move |deed: Deed, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| match deed {
                Deed::Say(answer) => this.answer(mail, AnswerInvitation { answer, words: String::new() }, cx),
                Deed::AnotherTime(idea) => cx.emit(Go::Take(id, idea)),
                // Where the whole of it is.
                Deed::Join(_) | Deed::Remove => cx.emit(Go::Open(id)),
            });
        };
        let line = div()
            .id(SharedString::from(format!("invited-{id}")))
            .role(Role::Button)
            .aria_label(shown.invitation.details.title.clone())
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Go::Open(id))))
            .child(invitation::invitation(&shown, on, cx));
        Some(line.into_any_element())
    }

    fn to_do(&self, one: &OverviewLine, is_first: bool, now: &ZonedDateTime, cx: &mut Context<Self>) -> Option<Div> {
        let style = cx.style();
        let c = &style.colors;
        let row = |tick: Option<AnyElement>, about: AnyElement| {
            div()
                .flex()
                .items_start()
                .gap(px(14.))
                .px(px(18.))
                .py(px(14.))
                .when(!is_first, |this| this.border_t_1().border_color(c.divider))
                .children(tick)
                .child(div().flex_1().min_w_0().child(about))
        };
        if let Some(invited) = self.invited(one, cx) {
            return Some(row(None, invited));
        }
        let line = &one.line;
        let id = line.id;
        let is_ticked = self.ticked.contains(&id);
        let mine = self.post.read(cx).addresses();
        let who = words::people(&line.people, &mine);
        // What to do, what that is about, until when, and what a tick means.
        let (title, about, due, done) = match (line.to_do.as_ref().filter(|to_do| !to_do.is_done), &line.reminder) {
            (Some(to_do), _) => {
                let due = to_do.due.map(|due| {
                    let (said, urgency) = hub_app::due(due, now.date());
                    div().flex_none().text_color(urgency.color(c)).child(said)
                });
                let about = format!("{who} · {}", words::subject(&line.subject));
                (to_do.text.clone(), about, due, Change::Done(true))
            }
            (None, Some(reminder)) => {
                let others: Vec<_> = line.people.iter().filter(|one| !words::is_mine(one, &mine)).cloned().collect();
                let about = reminder.why.clone().unwrap_or_else(|| words::subject(&line.subject).to_string());
                let sent = div().flex_none().child(words::sent(reminder, now.date()));
                let title = format!("Follow up with {}", words::people(&others, &mine));
                (title, about, Some(sent), Change::Remind(None))
            }
            (None, None) => return None,
        };
        let this = cx.weak_entity();
        let tick = move |_, _: &mut Window, cx: &mut App| drop(this.update(cx, |this, cx| this.tick(id, done, cx)));
        let tick = Tick::new(SharedString::from(format!("tick-{id}")), format!("Mark “{title}” as done"), is_ticked)
            .on_change(tick);
        let about = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_caption(&style)
            .child(div().min_w_0().truncate().child(about))
            .when_some(due, |this, due| this.child("·").child(due));
        let words = div()
            .id(SharedString::from(format!("to-do-{id}")))
            .role(Role::Button)
            .aria_label(format!("{title}. {who}"))
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(1.))
            .px(px(6.))
            .mx(px(-6.))
            .rounded(style.metrics.control_radius)
            .hover(|this| this.bg(c.subtle_hover))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Go::Open(id))))
            .child(
                div()
                    .text_strong(&style)
                    .when(is_ticked, |this| this.line_through().text_color(c.text_tertiary))
                    .child(title),
            )
            .child(about);
        let this = cx.weak_entity();
        let pick = move |idea: &ReplyIdea, _: &mut Window, cx: &mut App| {
            let idea = idea.clone();
            let _ = this.update(cx, |_, cx| cx.emit(Go::Take(id, idea)));
        };
        let replies = (!one.replies.is_empty() && !is_ticked).then(|| ideas(&id.to_string(), &one.replies, pick, cx));
        let about = div().flex().flex_col().gap(px(11.)).child(words).children(replies);
        Some(row(Some(div().pt(px(1.)).child(tick).into_any_element()), about.into_any_element()))
    }

    fn new_mail(&self, line: &ThreadLine, now: &ZonedDateTime, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let mine = self.post.read(cx).addresses();
        let who = words::people(&line.people, &mine);
        let face = line.people.last().map(|party| who::avatar(party, px(32.)));
        let id = line.id;
        let gist = line.gist.clone().unwrap_or_else(|| words::subject(&line.subject).to_string());
        let row = div()
            .id(SharedString::from(format!("new-{id}")))
            .role(Role::Button)
            .aria_label(format!("{who}. {gist}"))
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(16.))
            .py(px(9.));
        to_go_to(row, false, cx)
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Go::Open(id))))
            .children(face)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_body(&style).truncate().child(gist))
                    .child(div().text_caption(&style).truncate().child(who)),
            )
            .when(line.is_doubtful, |this| this.child(Icon::Warning.size(px(15.)).flex_none().text_color(c.critical)))
            .child(div().flex_none().text_caption(&style).child(short_time(line.at, now)))
            .into_any_element()
    }

    fn newsletters(&self, lines: &[ThreadLine], cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let mut names: Vec<String> = Vec::new();
        for name in lines.iter().filter_map(|line| Some(line.people.last()?.called().to_owned())) {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let row = div()
            .id("newsletters")
            .role(Role::Button)
            .aria_label("Show newsletters")
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(16.))
            .py(px(9.));
        to_go_to(row, false, cx)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(Go::Newsletters)))
            .child(div().flex_none().flex().items_center().justify_center().size(px(32.)).child(ENVELOPE.size(px(22.))))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_body(&style).child(many(lines.len(), "newsletter", "newsletters")))
                    .child(div().text_caption(&style).truncate().child(names.join(", "))),
            )
            .child(Icon::Forward.size(px(14.)).flex_none().text_color(style.colors.text_tertiary))
            .into_any_element()
    }

    /// The questions to the assistant go into a chat of their own.
    fn ask(&self, cx: &mut Context<Self>) -> AnyElement {
        Field::new(&self.question, format!("Ask {} about your mail", HomeAssistant::called(cx)))
            .bare()
            .large()
            .icon(Icon::Assistant)
            .into_any_element()
    }

    fn all(&self, found: &Found, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let now = ZonedDateTime::now();
        let open = found.to_do.iter().filter(|one| {
            let id = &one.line.id;
            !self.closing.contains(id) && !self.ticked.contains(id)
        });
        let (open, new) = (open.count(), found.news.len());
        let (title, more) = words::overview(open, new);
        let card = || {
            div().rounded(style.metrics.card_radius).bg(c.card).border_1().border_color(c.card_border).overflow_hidden()
        };
        let part = |title: &'static str| div().pl(px(4.)).pt(px(8.)).text_strong(&style).child(title);
        let mut lines = Vec::new();
        for (index, one) in found.to_do.iter().enumerate() {
            let row = self.to_do(one, index == 0, &now, cx).filter(|_| !self.closing.contains(&one.line.id));
            let id = SharedString::from(format!("closes-{}", one.line.id));
            lines.push(smooth(id).children(row));
        }
        // Whoever ticks something should know what that does.
        let to_do = (!lines.is_empty()).then(|| {
            let about = "From the emails in your inbox. They're on your list in To-do as well, so marking one as done here \
                         checks it off there. The email stays where it is.";
            let about = div().pl(px(4.)).text_caption(&style).max_w(style.metrics.measure).child(about);
            let head = div().flex().flex_col().gap(px(2.)).child(part("To-dos")).child(about);
            div().flex().flex_col().gap(px(8.)).child(head).child(card().children(lines))
        });
        let mut rows: Vec<AnyElement> = found.news.iter().map(|line| self.new_mail(line, &now, cx)).collect();
        if !found.newsletters.is_empty() {
            rows.push(self.newsletters(&found.newsletters, cx));
        }
        let news = (!rows.is_empty())
            .then(|| div().flex().flex_col().gap(px(8.)).child(part("New")).child(card().py(px(5.)).children(rows)));
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(AssistantIcon::new("mail-light", px(46.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_title(&style).child(title))
                            .child(div().text_body(&style).text_color(c.text_secondary).child(more)),
                    )
                    .child(
                        Button::new("mail-activity", "Activity")
                            .icon(Icon::History)
                            .kind(Kind::Subtle)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Go::Activity))),
                    ),
            )
            .child(self.ask(cx))
            .child(smooth("to-do").children(to_do))
            .child(smooth("news").children(news))
            .appears("mail-overview")
            .into_any_element()
    }

    /// As it stands where a conversation would be.
    pub fn alone(this: &Entity<Self>) -> AnyElement {
        div()
            .id("mail-overview")
            .size_full()
            .scrolls()
            .child(div().w_full().max_w(px(WIDEST)).mx_auto().px(px(28.)).pt(px(18.)).pb(px(40.)).child(this.clone()))
            .into_any_element()
    }
}

impl Render for Overview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match &self.found {
            Loaded::Ready(found) => self.all(&found.clone(), cx),
            waiting => waiting.show(cx, |_| div().into_any_element()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(id: u128) -> OverviewLine {
        let line = serde_json::json!({
            "id": Uuid::from_u128(id), "mailbox": Uuid::nil(), "subject": "", "beginning": "", "people": [],
            "at": "2027-01-12T10:00:00Z", "mails": 1, "unread": true, "flagged": false, "is_answered": false,
            "to_answer": true, "has_files": false, "kind": "for_you", "to_remember": false,
        });
        OverviewLine { line: serde_json::from_value(line).unwrap(), replies: vec![], invitation: None }
    }

    fn ids(lines: &[OverviewLine]) -> Vec<u128> {
        lines.iter().map(|one| one.line.id.as_u128()).collect()
    }

    #[test]
    fn what_goes_closes_where_it_was() {
        let (lines, closing) = with_closing(vec![line(1), line(3), line(4)], &[line(1), line(2), line(3)]);
        assert_eq!(ids(&lines), [1, 2, 3, 4]);
        assert_eq!(closing, HashSet::from([Uuid::from_u128(2)]));
    }
}
