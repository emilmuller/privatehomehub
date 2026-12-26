//! Rules: what happens with new mail, whoever or whatever it is from.

use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Context, Entity, Focusable, SharedString, Task, Window, div, px};
use hub_app::{
    Account, HomeAssistant, Loaded, did_not_work, failure, gone, on_change, online,
    words::{ago, many},
};
use hub_client::{
    Session,
    protocol::mail::{Change, Fits, FolderRole, Kind, MAIL, NewRule, Party, Rule, RuleDetails, TriedRule},
};
use hub_ui::{
    ActiveStyle, Asked, Button, Card, Choice, Field, Icon, Notice, Picked, StyledText, Tone, close_dialog,
    dialog_buttons, dialog_content, menu, on_off, open_dialog, row, side_heading, smooth, switch,
};
use uuid::Uuid;

use crate::{labels, post::Post, words};

/// How long somebody has to stop typing until the hub looks for what fits.
const PAUSE: Duration = Duration::from_millis(350);

pub struct Rules {
    post: Entity<Post>,
    all: Loaded<Vec<Rule>>,
}

impl Rules {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let post = Post::of(cx);
        cx.observe(&post, |_, _, cx| cx.notify()).detach();
        on_change(cx, &[MAIL], |_, cx| Self::load(cx));
        Self::load(cx);
        Self { post, all: Loaded::Loading }
    }

    fn load(cx: &mut Context<Self>) {
        let session = Account::session(cx);
        Loaded::fetch(cx, |this: &mut Self| &mut this.all, async move { session.mail_rules().await });
    }

    fn turn(&mut self, id: Uuid, on: bool, cx: &mut Context<Self>) {
        let Some(rule) = self.all.ready_mut().and_then(|all| all.iter_mut().find(|rule| rule.id == id)) else { return };
        rule.details.is_on = on;
        let (session, details) = (Account::session(cx), rule.details.clone());
        let answer = online(cx, async move { session.change_mail_rule(id, &details).await });
        cx.spawn(async move |this, cx| {
            if let Err(error) = answer.await {
                let _ = this.update(cx, |_, cx| {
                    did_not_work("The rule couldn't be changed.", &error, cx);
                    Self::load(cx);
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn remove(&mut self, rule: Rule, cx: &mut Context<Self>) {
        if let Some(all) = self.all.ready_mut() {
            all.retain(|one| one.id != rule.id);
        }
        let (session, id) = (Account::session(cx), rule.id);
        let answer = online(cx, async move { session.remove_mail_rule(id).await });
        let words = if rule.details.blocks().is_some() { "Unblocked" } else { "Rule deleted" };
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |_, cx| match answer {
                Ok(()) => {
                    let again = NewRule { details: rule.details, also_old: false, task: None };
                    let back = async move |session: Session| session.add_mail_rule(&again).await.map(drop);
                    gone(words, back, cx);
                }
                Err(error) => {
                    did_not_work("The rule couldn't be deleted.", &error, cx);
                    Self::load(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn line(&self, rule: &Rule, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let post = self.post.read(cx);
        let mut about = match rule.last_at {
            Some(at) if rule.times == 1 => format!("Applied once, {}", ago(at)),
            Some(at) => format!("Applied {} times, last {}", rule.times, ago(at)),
            None => "Not applied yet".to_owned(),
        };
        if rule.by_ai {
            about += &format!(". Created by {}", HomeAssistant::begins(cx));
        }
        if rule.is_paused {
            about += ". Paused with its task";
        }
        if let Some(mailbox) = rule.details.mailbox.and_then(|id| post.mailbox(id)) {
            about += &format!(". Only {}", mailbox.address);
        }
        let does: Vec<String> = rule.details.changes.iter().map(|change| does(change, post)).collect();
        let title = capital(&words::fitting(&rule.details.fits));
        let icon = if rule.details.fits.about.is_empty() { Icon::Named("filter") } else { Icon::Assistant };
        let c = cx.style().colors.clone();
        let front = icon.size(px(20.)).text_color(if rule.details.is_on { c.accent_text } else { c.text_disabled });
        let (this, id) = (cx.weak_entity(), rule.id);
        let on = on_off(("rule-on", index), title.clone(), rule.details.is_on, cx, move |on, _, cx| {
            let _ = this.update(cx, |this, cx| this.turn(id, on, cx));
        });
        let options = vec![Picked::from("Edit").icon(Icon::Edit), Picked::from("Delete").icon(Icon::Delete)];
        let (this, known) = (cx.weak_entity(), rule.clone());
        let trigger = Button::icon_only(("rule-more", index), Icon::More, "More");
        let more =
            menu(("rule-menu", index), trigger, Anchor::TopRight, options, move |index, window, cx| match index {
                0 => RuleForm::change(&known, window, cx),
                _ => drop(this.update(cx, |this, cx| this.remove(known.clone(), cx))),
            });
        let words = format!("{}. {about}", capital(&does.join(", ")));
        row(front, title, words, vec![on.into_any_element(), more.into_any_element()], index == 0, cx)
            .into_any_element()
    }

    fn blocked(&self, blocked: &[&Rule], cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let chips = blocked.iter().enumerate().map(|(index, rule)| {
            let who = rule.details.fits.from.join(", ");
            let known = (*rule).clone();
            let unblock = Button::icon_only(("unblock", index), Icon::Close, format!("Unblock {who}"))
                .small()
                .on_click(cx.listener(move |this, _, _, cx| this.remove(known.clone(), cx)));
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .pl(px(10.))
                .pr(px(3.))
                .rounded_full()
                .bg(c.control)
                .border_1()
                .border_color(c.control_border)
                .text_caption(&style)
                .text_color(c.text)
                .child(who)
                .child(unblock)
        });
        let chips: Vec<_> = chips.collect();
        div()
            .child(side_heading("Blocked senders", cx))
            .child(Card::new().child(div().flex().flex_wrap().gap(px(6.)).children(chips)))
            .into_any_element()
    }
}

fn capital(text: &str) -> String {
    hub_app::words::capital(text)
}

/// What a rule does, in a few words.
fn does(change: &Change, post: &Post) -> String {
    let folder = |id: Uuid| {
        let all = post.mailboxes.ready().into_iter().flatten().flat_map(|mailbox| &mailbox.folders);
        all.into_iter().find(|folder| folder.id == id).map_or("a folder", |folder| folder.name.as_str()).to_owned()
    };
    match *change {
        Change::Read(true) => "mark as read".into(),
        Change::Read(false) => "keep unread".into(),
        Change::Flag(true) => "flag".into(),
        Change::Flag(false) => "remove the flag".into(),
        Change::Move(FolderRole::Archive) => "archive".into(),
        Change::Move(FolderRole::Trash) => "move to trash".into(),
        Change::Move(FolderRole::Spam) => "move to spam".into(),
        Change::Move(_) => "keep in the inbox".into(),
        Change::MoveTo(id) => format!("move to “{}”", folder(id)),
        Change::Sort(kind) => format!("show in “{}”", words::kind(kind)),
        Change::ToAnswer(true) => "mark as needs reply".into(),
        Change::ToAnswer(false) => "never ask for a reply".into(),
        Change::Done(_) => "mark as done".into(),
        Change::NoToDo(_) => "remove the to-do".into(),
        Change::Label { label, on } => {
            let name = post.label(label).map_or("a label", |label| label.name.as_str());
            if on { format!("label “{name}”") } else { format!("remove “{name}”") }
        }
        Change::Mute(_) => "mute".into(),
        Change::Snooze(_) => "snooze".into(),
        Change::Remind(_) => "set a reminder".into(),
        Change::Vouch(_) => "mark as safe".into(),
    }
}

impl Render for Rules {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let new = Button::new("new-rule", "New rule")
            .icon(Icon::Add)
            .on_click(|_, window, cx| RuleForm::open(None, empty(), window, cx));
        let words = "Rules apply to every new email the moment it arrives. You can also ask your assistant to create \
                     one.";
        let head = div()
            .flex()
            .items_center()
            .gap(px(16.))
            .child(div().flex_1().text_body(&style).text_color(style.colors.text_secondary).child(words))
            .child(new);
        let list = match self.all.ready().cloned() {
            None => self.all.show(cx, |_| div().into_any_element()),
            Some(all) => {
                let (blocked, rules): (Vec<&Rule>, Vec<&Rule>) =
                    all.iter().partition(|rule| rule.details.blocks().is_some());
                let rows = rules.iter().enumerate().map(|(index, rule)| self.line(rule, index, cx));
                let rows: Vec<_> = rows.collect();
                let rows = (!rows.is_empty()).then(|| Card::new().flush().children(rows));
                let blocked = (!blocked.is_empty()).then(|| self.blocked(&blocked, cx));
                div().flex().flex_col().gap(px(12.)).children(rows).children(blocked).into_any_element()
            }
        };
        div().flex().flex_col().gap(px(16.)).child(head).child(list)
    }
}

fn empty() -> RuleDetails {
    RuleDetails { mailbox: None, fits: Fits::default(), changes: vec![], is_on: true }
}

/// Where the mail goes that fits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Goes {
    Stays,
    To(FolderRole),
    ToFolder(Uuid),
    Shown(Kind),
}

pub struct RuleForm {
    /// The one to change, or none for a new one.
    id: Option<Uuid>,
    before: RuleDetails,
    post: Entity<Post>,
    from: Entity<InputState>,
    to: Entity<InputState>,
    subject: Entity<InputState>,
    contains: Entity<InputState>,
    about: Entity<InputState>,
    has_files: bool,
    from_stranger: bool,
    /// Most rules are only about who it is from.
    shows_more: bool,
    goes: Goes,
    label: Option<Uuid>,
    marks_read: bool,
    flags: bool,
    also_old: bool,
    tried: Option<TriedRule>,
    tries: Option<Task<()>>,
    busy: bool,
    trouble: Option<SharedString>,
}

/// Several can be typed with commas between them.
fn list(text: &str) -> Vec<String> {
    text.split([',', ';', '\n']).map(str::trim).filter(|part| !part.is_empty()).map(str::to_owned).collect()
}

impl RuleForm {
    /// A new one that begins with this sender.
    pub fn begin(who: &Party, window: &mut Window, cx: &mut App) {
        let fits = Fits { from: vec![who.address.clone()], ..Fits::default() };
        Self::open(None, RuleDetails { fits, ..empty() }, window, cx);
    }

    pub fn change(rule: &Rule, window: &mut Window, cx: &mut App) {
        Self::open(Some(rule.id), rule.details.clone(), window, cx);
    }

    pub fn open(id: Option<Uuid>, details: RuleDetails, window: &mut Window, cx: &mut App) {
        let title = if id.is_some() { "Edit rule" } else { "New rule" };
        let make = move |window: &mut Window, cx: &mut App| {
            let form = cx.new(|cx| Self::new(id, details, window, cx));
            let focus = form.read(cx).from.focus_handle(cx);
            Asked::focused(form, focus)
        };
        open_dialog(title, px(560.), make, window, cx);
    }

    fn new(id: Option<Uuid>, details: RuleDetails, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let post = Post::of(cx);
        cx.observe(&post, |_, _, cx| cx.notify()).detach();
        let field = |example: &'static str, value: String, window: &mut Window, cx: &mut Context<Self>| {
            let state = cx.new(|cx| InputState::new(window, cx).placeholder(example));
            state.update(cx, |state, cx| state.set_value(value, window, cx));
            cx.subscribe(&state, |this, _, event: &InputEvent, cx| {
                if let InputEvent::Change = event {
                    this.try_soon(cx);
                }
            })
            .detach();
            state
        };
        let fits = &details.fits;
        let from = field("Name, address or @company.com", fits.from.join(", "), window, cx);
        let to = field("Name or address", fits.to.join(", "), window, cx);
        let subject = field("Words in the subject", fits.subject.join(", "), window, cx);
        let contains = field("Words anywhere in the email", fits.words.join(", "), window, cx);
        let about = field("Such as invitations for the kids", fits.about.clone(), window, cx);
        let goes = details.changes.iter().find_map(|change| match *change {
            Change::Move(FolderRole::Inbox) => Some(Goes::Stays),
            Change::Move(role) => Some(Goes::To(role)),
            Change::MoveTo(folder) => Some(Goes::ToFolder(folder)),
            Change::Sort(kind) => Some(Goes::Shown(kind)),
            _ => None,
        });
        let label = details.changes.iter().find_map(|change| match *change {
            Change::Label { label, on: true } => Some(label),
            _ => None,
        });
        let mut this = Self {
            id,
            post,
            from,
            to,
            subject,
            contains,
            about,
            has_files: fits.has_files == Some(true),
            from_stranger: fits.from_stranger == Some(true),
            shows_more: !(fits.to.is_empty() && fits.words.is_empty())
                || fits.has_files.is_some()
                || fits.from_stranger.is_some(),
            goes: goes.unwrap_or(Goes::Stays),
            label,
            marks_read: details.changes.contains(&Change::Read(true)),
            flags: details.changes.contains(&Change::Flag(true)),
            also_old: false,
            tried: None,
            tries: None,
            busy: false,
            trouble: None,
            before: details,
        };
        this.try_soon(cx);
        this
    }

    fn fits(&self, cx: &App) -> Fits {
        let typed = |state: &Entity<InputState>| list(&state.read(cx).value());
        Fits {
            from: typed(&self.from),
            to: typed(&self.to),
            subject: typed(&self.subject),
            words: typed(&self.contains),
            has_files: self.has_files.then_some(true),
            from_stranger: self.from_stranger.then_some(true),
            about: self.about.read(cx).value().trim().to_owned(),
        }
    }

    fn details(&self, cx: &App) -> RuleDetails {
        // What this form does not show stays as it is, such as what the assistant thought of.
        let is_shown = |change: &Change| match change {
            Change::Move(_) | Change::MoveTo(_) | Change::Sort(_) => true,
            Change::Read(on) | Change::Flag(on) | Change::Label { on, .. } => *on,
            _ => false,
        };
        let mut changes: Vec<Change> = self.before.changes.iter().filter(|change| !is_shown(change)).copied().collect();
        changes.extend(self.label.map(|label| Change::Label { label, on: true }));
        changes.extend(self.marks_read.then_some(Change::Read(true)));
        changes.extend(self.flags.then_some(Change::Flag(true)));
        changes.extend(match self.goes {
            Goes::Stays => None,
            Goes::To(role) => Some(Change::Move(role)),
            Goes::ToFolder(folder) => Some(Change::MoveTo(folder)),
            Goes::Shown(kind) => Some(Change::Sort(kind)),
        });
        // A folder is in one mailbox.
        let mailbox = match self.goes {
            Goes::ToFolder(folder) => {
                let post = self.post.read(cx);
                let all = post.mailboxes.ready().into_iter().flatten();
                let mut there = all.filter(|mailbox| mailbox.folders.iter().any(|one| one.id == folder));
                there.next().map(|mailbox| mailbox.id)
            }
            _ => self.before.mailbox,
        };
        RuleDetails { mailbox, fits: self.fits(cx), changes, is_on: self.before.is_on }
    }

    /// Looks for what fits as soon as somebody stops typing.
    fn try_soon(&mut self, cx: &mut Context<Self>) {
        self.trouble = None;
        cx.notify();
        if self.fits(cx).is_empty() {
            (self.tried, self.tries) = (None, None);
            return;
        }
        self.tries = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let Ok(answer) = this.update(cx, |this, cx| {
                let (session, details) = (Account::session(cx), this.details(cx));
                online(cx, async move { session.try_mail_rule(&details).await })
            }) else {
                return;
            };
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.tried = answer.ok();
                cx.notify();
            });
        }));
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let details = self.details(cx);
        if self.busy {
            return;
        }
        (self.busy, self.trouble) = (true, None);
        let (session, id, also_old) = (Account::session(cx), self.id, self.also_old);
        let answer = online(cx, async move {
            match id {
                Some(id) => session.change_mail_rule(id, &details).await,
                None => session.add_mail_rule(&NewRule { details, also_old, task: None }).await,
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(_) => close_dialog(window, cx),
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            })
        })
        .detach();
        cx.notify();
    }

    /// Where mail can go, with the folders and without those that are labels.
    fn ways(&self, cx: &App) -> (Vec<Picked>, Vec<Goes>) {
        let mut ways = vec![
            (Picked::from("Stay in the inbox").icon(crate::ENVELOPE), Goes::Stays),
            (Picked::from("Archive").icon(Icon::Archive), Goes::To(FolderRole::Archive)),
            (Picked::from("Move to trash").icon(Icon::Delete), Goes::To(FolderRole::Trash)),
            (Picked::from("Move to spam").icon(Icon::Named("not-allowed")), Goes::To(FolderRole::Spam)),
        ];
        for (index, kind) in words::KINDS.into_iter().enumerate() {
            let picked = Picked::from(words::kind(kind));
            let picked = if index == 0 { picked.divided().heading("Show in") } else { picked };
            ways.push((picked, Goes::Shown(kind)));
        }
        let post = self.post.read(cx);
        let folders = post.mailboxes.ready().into_iter().flatten().flat_map(|mailbox| &mailbox.folders);
        let folders = folders.filter(|folder| folder.role.is_none() && folder.label.is_none());
        for (index, folder) in folders.enumerate() {
            let picked = Picked::from(folder.name.clone()).icon(Icon::Folder);
            let picked = if index == 0 { picked.divided().heading("Move to") } else { picked };
            ways.push((picked, Goes::ToFolder(folder.id)));
        }
        ways.into_iter().unzip()
    }

    fn toggle(
        &self,
        id: &'static str,
        words: &'static str,
        on: bool,
        set: fn(&mut Self, bool),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let this = cx.weak_entity();
        let turn = move |on, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                set(this, on);
                this.try_soon(cx);
            });
        };
        switch(id, words, on, cx, turn).into_any_element()
    }

    fn found(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let style = cx.style();
        let c = &style.colors;
        let tried = self.tried.as_ref()?;
        let is_judged = !self.about.read(cx).value().trim().is_empty();
        let title = match (tried.in_inbox, is_judged) {
            (0, _) if tried.newest.is_empty() => "No emails match so far".to_owned(),
            (0, _) => "No emails in your inbox match, but older ones do".to_owned(),
            (count, false) => format!("{} in your inbox match", many(count as usize, "email", "emails")),
            (count, true) => format!("Your assistant checks up to {}", many(count as usize, "email", "emails")),
        };
        let title = if tried.in_inbox == 1 && !is_judged { "1 email in your inbox matches".into() } else { title };
        let newest = tried.newest.iter().take(3).map(|line| {
            let who = line.people.last().map(|party| party.called().to_owned()).unwrap_or_default();
            div()
                .flex()
                .gap(px(8.))
                .text_caption(&style)
                .child(div().flex_none().max_w(px(150.)).truncate().text_color(c.text).child(who))
                .child(div().flex_1().min_w_0().truncate().child(words::subject(&line.subject)))
        });
        let newest: Vec<_> = newest.collect();
        let this = cx.weak_entity();
        let also = (self.id.is_none() && tried.in_inbox > 0).then(|| {
            switch("also-old", "Also apply to emails in the inbox", self.also_old, cx, move |on, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.also_old = on;
                    cx.notify();
                });
            })
        });
        let found = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(14.))
            .rounded(style.metrics.card_radius)
            .bg(c.subtle_hover)
            .child(div().text_strong(&style).child(title))
            .children(newest)
            .children(also.map(|also| div().pt(px(4.)).child(also)));
        Some(found.into_any_element())
    }
}

impl Render for RuleForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let part = |words: &'static str| div().text_strong(&style).child(words);
        let more = match self.shows_more {
            true => div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(Field::new(&self.to, "To"))
                .child(Field::new(&self.contains, "Contains"))
                .child(self.toggle("has-files", "Has attachments", self.has_files, |this, on| this.has_files = on, cx))
                .child(self.toggle(
                    "from-stranger",
                    "From someone I've never written to",
                    self.from_stranger,
                    |this, on| this.from_stranger = on,
                    cx,
                ))
                .into_any_element(),
            false => {
                let show = Button::new("more-conditions", "More conditions")
                    .kind(hub_ui::Kind::Subtle)
                    .icon(Icon::ChevronDown)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.shows_more = true;
                        cx.notify();
                    }));
                div().flex().child(show).into_any_element()
            }
        };

        let (ways, goes) = self.ways(cx);
        let here = goes.iter().position(|way| *way == self.goes);
        let this = cx.weak_entity();
        let way = Choice::new("goes", ways, here).label("Move to").on_pick(move |index, _, cx| {
            let _ = this.update(cx, |this, cx| {
                this.goes = goes[index];
                cx.notify();
            });
        });
        let known = self.post.read(cx).labels.clone();
        let mut options = vec![Picked::from("None")];
        options.extend(
            known.iter().map(|label| {
                Picked::from(label.name.clone()).color(hub_app::tint::Tint::of(&label.color, &style).solid)
            }),
        );
        options.push(Picked::from("New label").icon(Icon::Add).divided());
        let here = self.label.and_then(|id| known.iter().position(|label| label.id == id)).map_or(0, |at| at + 1);
        let this = cx.weak_entity();
        let label = Choice::new("label", options, Some(here)).label("Label").on_pick(move |index, window, cx| {
            let set = |label: Option<Uuid>, cx: &mut App| {
                let _ = this.update(cx, |this, cx| {
                    this.label = label;
                    cx.notify();
                });
            };
            match index.checked_sub(1).map(|at| known.get(at)) {
                None => set(None, cx),
                Some(Some(label)) => set(Some(label.id), cx),
                Some(None) => {
                    let this = this.clone();
                    let take = move |label: hub_client::protocol::mail::Label, _: &mut Window, cx: &mut App| {
                        let _ = this.update(cx, |this, cx| {
                            this.label = Some(label.id);
                            cx.notify();
                        });
                    };
                    labels::make_label(take, window, cx);
                }
            }
        });

        let details = self.details(cx);
        let missing = match () {
            () if details.fits.is_empty() => Some("Enter which emails the rule is for"),
            () if details.changes.is_empty() => Some("Select what to do with them"),
            () => None,
        };
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Critical, words));
        let content = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(part("When an email arrives"))
            .child(Field::new(&self.from, "From"))
            .child(Field::new(&self.subject, "Subject contains"))
            .child(
                Field::new(&self.about, "Is about")
                    .hint("Describe it in your own words. Your assistant checks each email."),
            )
            .child(more)
            .child(smooth("found").in_gap(px(14.)).children(self.found(cx)))
            .child(div().pt(px(6.)).child(part("Do this")))
            .child(div().flex().gap(px(12.)).child(way).child(label))
            .child(self.toggle("marks-read", "Mark as read", self.marks_read, |this, on| this.marks_read = on, cx))
            .child(self.toggle("flags", "Flag", self.flags, |this, on| this.flags = on, cx))
            .child(smooth("trouble").in_gap(px(14.)).children(trouble));
        div().flex().flex_col().gap(px(20.)).child(dialog_content(content, window, cx)).child(dialog_buttons(
            Button::new("save-rule", if self.id.is_some() { "Save" } else { "Create" })
                .primary()
                .busy(self.busy)
                .needs(missing)
                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            Button::new("no-rule", "Cancel").on_click(|_, window, cx| close_dialog(window, cx)),
            None,
            cx,
        ))
    }
}
