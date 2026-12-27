//! What somebody does with conversations, from the buttons, the menus and the keys. It shows at once, and can be undone.

use hub_app::{add_to_do, did_not_work, moments};
use hub_client::protocol::{
    Audience,
    mail::{Erase, ToDo},
    notices::{Thing, ThingKind},
    to_dos::Source,
};
use hub_ui::{Sure, region};
use hub_views::{
    mail,
    moments::{to_come_back, to_hear_back},
};
use jiff::Timestamp;

use super::*;
use crate::labels;

/// What a menu offers.
#[derive(Debug, Clone)]
pub(super) enum Deed {
    Change(Change),
    /// Asks until when.
    Snooze,
    /// Asks when to hear of it if nobody has answered.
    Remind,
    /// Asks which labels.
    Label,
    /// Asks which folder.
    MoveTo,
    Block(Party),
    /// Deletes them permanently.
    Erase,
    /// Asks what they have to do because of it.
    AddToDo(ThreadLine),
    /// Makes a rule that begins with this sender.
    Rule(Party),
    /// Shows what happened to it.
    Activity,
}

impl MailPage {
    /// The conversations that a key or a button is about. Among the drafts, that is never the one that a draft answers.
    pub(super) fn meant(&self, cx: &App) -> Vec<Uuid> {
        match self.chosen.is_empty() {
            _ if self.lists_drafts(cx) => Vec::new(),
            true => self.open.iter().map(|open| open.read(cx).id).collect(),
            false => self.chosen.iter().copied().collect(),
        }
    }

    pub(super) fn line(&self, id: Uuid) -> Option<&ThreadLine> {
        self.list.ready()?.iter().find(|line| line.id == id)
    }

    pub(super) fn change(&mut self, threads: Vec<Uuid>, change: Change, window: &mut Window, cx: &mut Context<Self>) {
        if threads.is_empty() {
            return;
        }
        self.trouble = None;
        if change == Change::Read(false) && self.opened(cx).is_some_and(|open| threads.contains(&open)) {
            self.keep_unread(cx);
        }
        let place = self.place(cx);
        let session = Account::session(cx);
        // What takes it back has to be known before anything changes.
        let before = online_aside(cx, {
            let (session, threads, known) = (session.clone(), threads.clone(), self.known(&threads, cx));
            async move { session.mail_before(&threads, change, place, &known).await }
        });
        let next = self.next_after(&threads, place, change, cx);
        let is_open = |to_do: &ToDo| to_do.task.is_some() && !to_do.is_done;
        let tasks = self.known(&threads, cx).iter().filter(|line| line.to_do.as_ref().is_some_and(is_open)).count();
        self.apply(&threads, change, cx);
        if let Some(next) = next {
            match next {
                Some(next) => self.show(next, window, cx),
                None => self.close(cx),
            }
        }
        let is_done = match change {
            Change::Label { label, on } => {
                let name = self.post.read(cx).label(label).map(|label| label.name.clone()).unwrap_or_default();
                Some(mail::labeled(&name, on, threads.len()))
            }
            change => mail::done(change, threads.len(), &ZonedDateTime::now(), region())
                .map(|done| mail::and_tasks(done, change, tasks)),
        };
        cx.spawn(async move |this, cx| {
            // Nobody should wait for that, but it has to come first.
            let before = before.await.unwrap_or_default();
            let answer =
                this.update(cx, |_, cx| online_aside(cx, async move { session.change_mail(threads, change).await }));
            let Ok(answer) = answer else { return };
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(()) if before.is_empty() => {}
                    Ok(()) => {
                        let undo = async move |session: Session| session.undo_mail(before).await;
                        match is_done {
                            Some(words) => gone(words, undo, cx),
                            None => can_undo(undo, cx),
                        }
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                // Also if it did not work: then everything is where it was.
                this.load(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// Marks a conversation without anything to undo, because the app does it by itself.
    pub(super) fn tell(&self, thread: Uuid, change: Change, cx: &mut Context<Self>) {
        let session = Account::session(cx);
        let answer = online_aside(cx, async move { session.change_mail(vec![thread], change).await });
        cx.spawn(async move |this, cx| {
            if let Err(error) = answer.await {
                let _ = this.update(cx, |this, cx| {
                    this.trouble = Some(failure(&error, cx));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// What to show once these are gone from the list: the one behind them, or the one before. Nothing changes if they
    /// stay, or if something else is open.
    fn next_after(&self, threads: &[Uuid], place: Place, change: Change, cx: &App) -> Option<Option<Uuid>> {
        let open = self.open.as_ref()?.read(cx).id;
        if !mail::leaves(place, change) || !(threads.contains(&open) || !self.chosen.is_empty()) {
            return None;
        }
        // Where there is no list next to it, somebody goes back to it.
        self.list
            .ready()?
            .iter()
            .any(|line| threads.contains(&line.id))
            .then(|| mail::next_of(&self.listed(cx), threads))
    }

    /// What the key for that means here. What is in the trash already can only go permanently.
    pub(super) fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.place(cx) {
            _ if self.lists_drafts(cx) => self.delete_drafts(self.meant_drafts(cx), window, cx),
            Place::Trash | Place::Spam => self.ask_to_erase(self.meant(cx), window, cx),
            _ => self.change(self.meant(cx), Change::Move(FolderRole::Trash), window, cx),
        }
    }

    /// Asks first, because nobody can take this back.
    pub(super) fn ask_to_erase(&mut self, threads: Vec<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        let mailboxes: BTreeSet<Uuid> = self.known(&threads, cx).iter().map(|line| line.mailbox).collect();
        let (title, what) = match threads.len() {
            0 => return,
            1 => ("Permanently delete this conversation?".to_owned(), "It's"),
            count => (format!("Permanently delete {count} conversations?"), "They're"),
        };
        let from = self.services(|mailbox| mailboxes.contains(&mailbox.id), cx);
        let erase = self.erases(Erase::Threads(threads), window, cx);
        Sure::lose(title, mail::erases(what, &from), "Delete permanently", erase, window, cx);
    }

    /// The same for everything in the trash or among the spam, also what the list has not loaded yet.
    pub(super) fn ask_to_empty(&mut self, role: FolderRole, window: &mut Window, cx: &mut Context<Self>) {
        let mailbox = self.mailbox;
        let (title, yes) = match role {
            FolderRole::Spam => ("Permanently delete all spam?", "Delete all spam"),
            _ => ("Empty the trash?", "Empty trash"),
        };
        let from = self.services(|one| mailbox.is_none_or(|id| id == one.id), cx);
        let erase = self.erases(Erase::All { role, mailbox }, window, cx);
        Sure::lose(title, mail::erases("All emails in there are", &from), yes, erase, window, cx);
    }

    /// Does it once somebody has said yes, which they do in the middle of an event of the same window.
    fn erases(&self, erase: Erase, window: &Window, cx: &Context<Self>) -> impl Fn(&mut App) + use<> {
        let (this, window) = (cx.weak_entity(), window.window_handle());
        move |cx| {
            let (this, erase) = (this.clone(), erase.clone());
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |this, cx| this.erase(erase, window, cx));
                });
            });
        }
    }

    /// Where else mail is, by the names that people know.
    fn services(&self, is_meant: impl Fn(&Mailbox) -> bool, cx: &App) -> Vec<String> {
        let mailboxes = self.post.read(cx).mailboxes.ready().into_iter().flatten();
        let names: BTreeSet<String> =
            mailboxes.filter(|mailbox| is_meant(mailbox)).map(mail::service).map(str::to_owned).collect();
        names.into_iter().collect()
    }

    fn erase(&mut self, erase: Erase, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.place(cx);
        let gone = match &erase {
            Erase::Threads(threads) => threads.clone(),
            Erase::All { .. } => self.listed(cx),
        };
        let opened = self.opened(cx).filter(|id| gone.contains(id));
        let next = opened.map(|_| mail::next_of(&self.listed(cx), &gone));
        self.chosen.clear();
        self.asked += 1;
        self.is_loading_more = false;
        if let Loaded::Ready(lines) = &mut self.list {
            lines.retain(|line| !gone.contains(&line.id));
        }
        let session = Account::session(cx);
        let answer = online_aside(cx, async move {
            // Only what is in the trash can go. From elsewhere it takes the same way, in one step for the person.
            if let (Erase::Threads(threads), false) = (&erase, matches!(place, Place::Trash | Place::Spam)) {
                session.change_mail(threads.clone(), Change::Move(FolderRole::Trash)).await?;
            }
            session.erase_mail(&erase).await
        });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = answer {
                    did_not_work("Couldn't delete the emails permanently.", &error, cx);
                }
                this.load(cx);
            });
        })
        .detach();
        match next {
            Some(Some(next)) => self.show(next, window, cx),
            Some(None) => self.close(cx),
            None => cx.notify(),
        }
    }

    /// Shows it at once. The hub says the same a moment later.
    pub(super) fn apply(&mut self, threads: &[Uuid], change: Change, cx: &mut Context<Self>) {
        let place = self.place(cx);
        self.chosen.clear();
        // An answer that is on its way knows nothing of this yet.
        self.asked += 1;
        self.is_loading_more = false;
        let alter = |line: &mut ThreadLine| mail::change_line(line, change);
        if let Loaded::Ready(lines) = &mut self.list {
            lines.iter_mut().filter(|line| threads.contains(&line.id)).for_each(alter);
            if mail::leaves(place, change) {
                lines.retain(|line| !threads.contains(&line.id));
            }
        }
        if let Some(open) = self.open.clone().filter(|open| threads.contains(&open.read(cx).id)) {
            open.update(cx, |open, cx| {
                if let Loaded::Ready(thread) = &mut open.thread {
                    alter(&mut thread.line);
                }
                cx.notify();
            });
        }
        cx.notify();
    }

    pub(super) fn toggle(
        &mut self,
        what: fn(&ThreadLine) -> bool,
        to: fn(bool) -> Change,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let meant = self.meant(cx);
        let all = meant.iter().all(|id| self.line(*id).is_some_and(what));
        self.change(meant, to(!all), window, cx);
    }

    /// Those that somebody means, as they are now.
    fn known(&self, threads: &[Uuid], cx: &App) -> Vec<ThreadLine> {
        let known: Vec<ThreadLine> = threads.iter().filter_map(|id| self.line(*id)).cloned().collect();
        if !known.is_empty() {
            return known;
        }
        let open = self.open.as_ref().and_then(|open| open.read(cx).thread.ready()).map(|thread| thread.line.clone());
        open.into_iter().collect()
    }

    /// Everything that can be done with these, for a menu.
    pub(super) fn deeds(&self, threads: &[Uuid], cx: &App) -> (Vec<Picked>, Vec<Deed>) {
        let known = self.known(threads, cx);
        let all = |is_so: fn(&ThreadLine) -> bool| known.iter().all(is_so);
        let place = self.place(cx);
        let mut deeds: Vec<(Picked, Deed)> = Vec::new();
        let mut add = |picked: Picked, deed: Deed| deeds.push((picked, deed));

        let (is_new, is_flagged, waits) =
            (all(|line| line.unread), all(|line| line.flagged), all(|line| line.to_answer));
        let words = if is_new { "Mark as read" } else { "Mark as unread" };
        let read = Picked::from(words).icon(if is_new { ENVELOPE_OPEN } else { ENVELOPE }).keys("U");
        add(read, Deed::Change(Change::Read(is_new)));
        let words = if is_flagged { "Remove flag" } else { "Flag" };
        add(Picked::from(words).icon(Icon::Named("flag-it")).keys("S"), Deed::Change(Change::Flag(!is_flagged)));
        let words = if waits { "Doesn't need a reply" } else { "Needs a reply" };
        add(Picked::from(words).icon(Icon::Reply), Deed::Change(Change::ToAnswer(!waits)));

        let is_gone = matches!(place, Place::Spam | Place::Trash);
        if !is_gone {
            let snooze = match place {
                Place::Snoozed => "Change time",
                _ => "Snooze",
            };
            add(Picked::from(snooze).icon(Icon::Clock).keys("B").divided(), Deed::Snooze);
            if all(|line| line.snoozed_until.is_some()) {
                add(Picked::from("Unsnooze").icon(ENVELOPE), Deed::Change(Change::Snooze(None)));
            }
            // Only where the last word is their own.
            let has_reminder = all(|line| line.reminder.is_some());
            if has_reminder || all(|line| line.is_answered) {
                let words = if has_reminder { "Change reminder" } else { "Remind me if no one replies" };
                add(Picked::from(words).icon(Icon::Bell), Deed::Remind);
            }
            if has_reminder {
                add(Picked::from("Remove reminder").icon(Icon::Close), Deed::Change(Change::Remind(None)));
            }
            if let [line] = &known[..] {
                add(Picked::from("Add to To-do").icon(Icon::Named("chores")), Deed::AddToDo(line.clone()));
            }
            add(Picked::from("Label").icon(Icon::Named("tag")).keys("L"), Deed::Label);
        }
        if !self.folders(&known, cx).is_empty() {
            let picked = Picked::from("Move to").icon(Icon::Folder).keys("V");
            add(if is_gone { picked.divided() } else { picked }, Deed::MoveTo);
        }

        let moves = [
            (FolderRole::Inbox, "Move to inbox", INBOX, None),
            (FolderRole::Archive, "Archive", Icon::Archive, Some("E")),
            (FolderRole::Trash, "Move to trash", Icon::Delete, Some("Del")),
            (FolderRole::Spam, "Report spam", Icon::Named("not-allowed"), Some("!")),
        ];
        let mut is_first = true;
        for (role, words, icon, keys) in moves {
            if is_gone && role == FolderRole::Trash {
                add(Picked::from("Delete permanently").icon(ERASE).keys("Del"), Deed::Erase);
                continue;
            }
            // Only where that changes something. In the inbox and its like, nothing has to go back.
            let is_there = !mail::leaves(place, Change::Move(role));
            let is_odd = role == FolderRole::Inbox && !matches!(place, Place::Archive | Place::Spam | Place::Trash);
            if is_odd || (is_there && matches!(place, Place::Archive | Place::Spam | Place::Trash)) {
                continue;
            }
            let words = if role == FolderRole::Inbox && place == Place::Spam { "Not spam" } else { words };
            let mut picked = Picked::from(words).icon(icon);
            if let Some(keys) = keys {
                picked = picked.keys(keys);
            }
            add(
                if std::mem::take(&mut is_first) { picked.divided() } else { picked },
                Deed::Change(Change::Move(role)),
            );
        }
        if !is_gone {
            let is_muted = all(|line| line.muted);
            let picked = Picked::from(if is_muted { "Unmute" } else { "Mute" }).keys("M");
            let icon = Icon::Named(if is_muted { "volume" } else { "mute" });
            add(picked.icon(icon), Deed::Change(Change::Mute(!is_muted)));
        }

        if let Place::Inbox(_) = place {
            let others = mail::KINDS.into_iter().filter(|kind| !known.iter().all(|line| line.kind == *kind));
            for (index, kind) in others.enumerate() {
                let picked = Picked::from(kind.name());
                let picked =
                    if index == 0 { picked.heading("Show mail from this sender in").divided() } else { picked };
                add(picked, Deed::Change(Change::Sort(kind)));
            }
        }
        if let [line] = &known[..]
            && let Some(sender) = self.sender(line, cx)
        {
            let rule = Picked::from("Create rule").icon(Icon::Named("filter")).divided();
            add(rule, Deed::Rule(sender.clone()));
            let block = Picked::from(format!("Block {}", sender.called())).icon(Icon::Shield);
            add(block, Deed::Block(sender));
        }
        if known.len() == 1 {
            add(Picked::from("Activity").icon(Icon::History).divided(), Deed::Activity);
        }
        deeds.into_iter().unzip()
    }

    /// Whoever wrote last in it, except for the person.
    fn sender(&self, line: &ThreadLine, cx: &App) -> Option<Party> {
        let mine = self.post.read(cx).addresses();
        line.people.iter().rfind(|party| !mail::is_mine(party, &mine)).cloned()
    }

    /// The folders they can go to. Folders are in one mailbox, and at some services they are labels instead.
    fn folders(&self, known: &[ThreadLine], cx: &App) -> Vec<Folder> {
        let first = known.first().map(|line| line.mailbox);
        let is_one = known.iter().all(|line| Some(line.mailbox) == first);
        let place = self.place(cx);
        let mailbox = first.filter(|_| is_one).and_then(|id| self.post.read(cx).mailbox(id));
        let folders = mailbox.into_iter().flat_map(|mailbox| &mailbox.folders);
        let others =
            |folder: &&Folder| folder.role.is_none() && folder.label.is_none() && place != Place::Folder(folder.id);
        folders.filter(others).cloned().collect()
    }

    /// `spot` is where a next menu opens, if there is more to ask.
    pub(super) fn act(
        &mut self,
        threads: Vec<Uuid>,
        deed: Deed,
        spot: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match deed {
            Deed::Change(change) => self.change(threads, change, window, cx),
            Deed::Snooze => self.ask_until(threads, spot, window, cx),
            Deed::Remind => self.ask_reminder(threads, spot, window, cx),
            Deed::Label => self.ask_label(threads, spot, window, cx),
            Deed::MoveTo => self.ask_folder(threads, spot, window, cx),
            Deed::Block(who) => self.block(threads, who, window, cx),
            Deed::Erase => self.ask_to_erase(threads, window, cx),
            Deed::AddToDo(line) => {
                let title = self.sender(&line, cx).map(|sender| sender.called().to_string());
                let source = Source {
                    thing: Thing::new(ThingKind::Mail, line.id),
                    title: title.unwrap_or_else(|| line.subject.clone()),
                    audience: Audience::Private,
                };
                add_to_do(source, line.subject, window, cx);
            }
            Deed::Rule(who) => RuleForm::begin(&who, window, cx),
            Deed::Activity => {
                if let Some(thread) = threads.first() {
                    self.show_activity(*thread, window, cx);
                }
            }
        }
    }

    pub(super) fn ask_until(
        &mut self,
        threads: Vec<Uuid>,
        spot: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let asks = Asks {
            title: "Snooze until",
            button: "Snooze",
            moments: to_come_back(moments::now()),
            change: Change::Snooze,
        };
        self.ask_when(threads, asks, spot, window, cx);
    }

    pub(super) fn ask_reminder(
        &mut self,
        threads: Vec<Uuid>,
        spot: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let asks = Asks {
            title: "Remind me if no one replies",
            button: "Set reminder",
            moments: to_hear_back(moments::now()),
            change: Change::Remind,
        };
        self.ask_when(threads, asks, spot, window, cx);
    }

    fn ask_when(
        &mut self,
        threads: Vec<Uuid>,
        asks: Asks,
        spot: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if threads.is_empty() {
            return;
        }
        let Asks { title, button, moments, change } = asks;
        let options = moments::options(title, &moments, moments::now());
        let this = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let (this, threads) = (this.clone(), threads.clone());
            let then = move |at, window: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.change(threads.clone(), change(Some(at)), window, cx));
            };
            moments::picked(&moments, index, title, button, then, window, cx);
        };
        open_menu(spot, options, pick, window, cx);
    }

    pub(super) fn ask_label(
        &mut self,
        threads: Vec<Uuid>,
        spot: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if threads.is_empty() {
            return;
        }
        let known = self.known(&threads, cx);
        let all = self.post.read(cx).labels.clone();
        let has = |label: &Label| known.iter().all(|line| line.labels.contains(&label.id));
        let ons: Vec<(Uuid, bool)> = all.iter().map(|label| (label.id, has(label))).collect();
        let style = cx.style();
        let options = all.iter().zip(&ons).map(|(label, (_, on))| {
            Picked::from(label.name.clone()).color(Tint::of(&label.color, &style).plain).chosen(*on)
        });
        let new = Picked::from("New label").icon(Icon::Add);
        let options = options.chain([if all.is_empty() { new } else { new.divided() }]).collect();
        let this = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let (this, threads) = (this.clone(), threads.clone());
            let put = move |label, on, window: &mut Window, cx: &mut App| {
                let change = Change::Label { label, on };
                let _ = this.update(cx, |this, cx| this.change(threads.clone(), change, window, cx));
            };
            match ons.get(index) {
                Some((label, is_on)) => put(*label, !is_on, window, cx),
                None => labels::make_label(move |label, window, cx| put(label.id, true, window, cx), window, cx),
            }
        };
        open_menu(spot, options, pick, window, cx);
    }

    pub(super) fn ask_folder(
        &mut self,
        threads: Vec<Uuid>,
        spot: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folders = self.folders(&self.known(&threads, cx), cx);
        let options = folders.iter().map(|folder| Picked::from(folder.name.clone()).icon(Icon::Folder)).collect();
        let this = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let change = Change::MoveTo(folders[index].id);
            let _ = this.update(cx, |this, cx| this.change(threads.clone(), change, window, cx));
        };
        open_menu(spot, options, pick, window, cx);
    }

    /// What they send from now on goes to spam, and so does this.
    pub(super) fn block(&mut self, threads: Vec<Uuid>, who: Party, window: &mut Window, cx: &mut Context<Self>) {
        let place = self.place(cx);
        let next = self.next_after(&threads, place, Change::Move(FolderRole::Spam), cx);
        self.apply(&threads, Change::Move(FolderRole::Spam), cx);
        match next {
            Some(Some(next)) => self.show(next, window, cx),
            Some(None) => self.close(cx),
            None => {}
        }
        let session = Account::session(cx);
        let rule = NewRule { details: RuleDetails::block(&who.address), also_old: false, task: None };
        let answer = online_aside(cx, async move {
            let before = session.mail_before(&threads, Change::Move(FolderRole::Spam), place, &[]).await?;
            let rule = session.add_mail_rule(&rule).await?;
            session.change_mail(threads, Change::Move(FolderRole::Spam)).await?;
            Ok((rule.id, before))
        });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok((rule, before)) => {
                        let undo = async move |session: Session| {
                            session.remove_mail_rule(rule).await?;
                            session.undo_mail(before).await
                        };
                        gone(format!("Blocked {}. New emails from them go to spam", who.called()), undo, cx);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                this.load(cx);
            });
        })
        .detach();
    }
}

/// A question about a moment, and what happens then.
struct Asks {
    title: &'static str,
    button: &'static str,
    moments: Vec<moments::Moment>,
    change: fn(Option<Timestamp>) -> Change,
}
