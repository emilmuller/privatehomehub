//! The dialog that makes a group or changes one, and what every other part of the app gets to know about the chats of
//! groups.
//!
//! A group is the same everywhere in the hub: the people in it, whatever they share with it, and one chat. People of other
//! homes can only be in the chat.

use std::{collections::HashMap, rc::Rc, sync::Arc};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, ClickEvent, Context, Entity, Focusable, SharedString, Subscription, Window, div,
    px,
};
use hub_app::{
    Account, AskHub, Circles, GroupPicture, GroupPictures, GroupWays, HomePeople, OnMade, add_group_with, failure,
    words::{ago, listed_in_short},
};
use hub_client::{
    messenger::{Address, ChatView, Emblem, MemberRole, View, Wish},
    protocol::{Circle, chats::Contact},
};
use hub_ui::{
    ActiveStyle, Asked, Button, CARD_EDGE, Card, Field, FormGroup, Icon, Notice, StyledText, Tile, Tone, close_dialog,
    dialog_buttons, dialog_content, open_dialog, smooth,
};
use hub_views::chat::{first_name, in_short};
use uuid::Uuid;

use crate::{
    chats::Chats,
    emblem::{EmblemChoice, choose_emblem, save_emblem},
    page::open_apart,
    start::{HowMany, NOT_YET, WhichAis, nobody_else, person, to_choose, toggle},
};

/// How every other part of the app asks for this.
pub const WAYS: GroupWays = GroupWays {
    add: |people, on_made, window, cx| GroupDialog::ask(None, people, Vec::new(), Some(on_made), window, cx),
    edit: |group, window, cx| GroupDialog::ask(Some(group), Vec::new(), Vec::new(), None, window, cx),
};

/// Makes a group with people who can be from other homes, and hears the id of its chat.
pub fn new_group(
    chosen: Vec<Address>,
    started: impl Fn(Uuid, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let on_made = move |group: Circle, window: &mut Window, cx: &mut App| {
        if let Some(chat) = chat_of(group.id, cx) {
            started(chat, window, cx);
        }
    };
    let chats = Chats::of(cx).read(cx);
    let home = chats.me().map(|me| me.home);
    let (here, guests): (Vec<_>, Vec<_>) = chosen.into_iter().partition(|who| Some(who.home) == home);
    let contacts = chats.view().contacts.iter();
    let people = contacts.filter(|contact| here.contains(&contact.address)).filter_map(|contact| contact.person);
    let people = people.collect();
    match guests.is_empty() {
        true => add_group_with(people, on_made, window, cx),
        false => GroupDialog::ask(None, people, guests, Some(Rc::new(on_made)), window, cx),
    }
}

// The chat of a group, for the other parts of the app

/// The id of the chat of a group, whether it has begun or not.
fn chat_of(group: Uuid, cx: &mut App) -> Option<Uuid> {
    let home = Chats::of(cx).read(cx).me()?.home;
    Some(Circle::chat(group, home))
}

/// Opens the chat of a group. If it has none, it begins now.
pub fn message_group(group: &Circle, cx: &mut App) {
    let chats = Chats::of(cx);
    if let Some(chat) = chats.update(cx, |chats, cx| chats.start_group(group, "", &[], true, cx)) {
        open_apart(chat, cx);
    }
}

/// What stands for each group, for the rest of the app.
pub fn show_pictures(view: &View, cx: &mut App) {
    let pictures = view.chats.iter().filter_map(|chat| {
        let picture = match &chat.emblem {
            Emblem::Members => return None,
            Emblem::Emoji(emoji) => GroupPicture::Emoji(emoji.clone().into()),
            Emblem::Photo(_) => GroupPicture::Photo(chat.id),
        };
        Some((chat.group.as_ref()?.id, picture))
    });
    GroupPictures::set(pictures.collect::<HashMap<_, _>>(), cx);
}

/// The chat of a group on the page of that group: what was said last, and who is not in it yet.
pub struct GroupTalk {
    group: Uuid,
    chats: Entity<Chats>,
    _changes: Subscription,
}

impl GroupTalk {
    pub fn new(group: Uuid, cx: &mut Context<Self>) -> Self {
        let chats = Chats::of(cx);
        let _changes = cx.observe(&chats, |_, _, cx| cx.notify());
        Self { group, chats, _changes }
    }

    /// The chat, if it has begun and whoever is signed in is in it.
    fn chat(&self, cx: &App) -> Option<Arc<ChatView>> {
        let chats = self.chats.read(cx);
        let id = Circle::chat(self.group, chats.me()?.home);
        chats.view().chat(id).filter(|chat| !chat.gone).cloned()
    }

    /// Whether nobody has written anything yet, and there is nothing else to know about the chat either.
    pub fn is_empty(&self, cx: &App) -> bool {
        match self.chat(cx) {
            Some(chat) => {
                let is_quiet = chat.messages.iter().all(|message| in_short(message).is_empty());
                is_quiet && guests(&chat).next().is_none()
            }
            None => Circles::get(self.group, cx).is_none_or(|group| self.waits_for(group, cx).is_none()),
        }
    }

    /// Why there is no chat yet, unless it only waits for the first message.
    fn waits_for(&self, group: &Circle, cx: &App) -> Option<String> {
        let me = cx.global::<Account>().me.person.id;
        let name = |person: Option<Uuid>| {
            let person = person.filter(|person| *person != me)?;
            HomePeople::name(person, cx).map(|name| first_name(name).to_owned())
        };
        Some(match (name(group.chat_by), name(group.changed_by)) {
            _ if self.chats.read(cx).is_catching_up() => "Loading the chat…".to_owned(),
            (Some(who), _) => format!("The chat starts when {who} opens the app."),
            (None, Some(who)) => format!(
                "You aren't in the chat yet. {who} added you, and you join as soon as {who} opens the app. Messages \
                 are end-to-end encrypted, so only someone in the chat can let you in."
            ),
            (None, None) => return None,
        })
    }

    /// Says why there is none, and what can be done about it.
    fn nothing(&self, words: String, group: &Circle, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let group = group.clone();
        let start = Button::new("start-chat", "Start chat").icon(Icon::Comment);
        let start = start.on_click(move |_, _, cx| message_group(&group, cx));
        div()
            .flex()
            .items_center()
            .gap(px(14.))
            .px(px(18.))
            .py(px(14.))
            .child(div().flex_1().min_w_0().text_note(&style).child(words))
            .child(start)
            .into_any_element()
    }
}

/// Those who are only in the chat, with the homes that they are from.
fn guests(chat: &ChatView) -> impl Iterator<Item = String> {
    let people = chat.members.iter().filter(|member| member.role != MemberRole::Ai);
    people.filter_map(|member| Some(format!("{} ({})", member.name, member.home.as_ref()?)))
}

impl Render for GroupTalk {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(group) = Circles::get(self.group, cx).cloned() else { return div() };
        let style = cx.style();
        let c = &style.colors;
        let Some(chat) = self.chat(cx) else {
            let words = self.waits_for(&group, cx);
            return div().children(words.map(|words| Card::new().flush().child(self.nothing(words, &group, cx))));
        };
        let said = chat.messages.iter().rev().map(|message| (message, in_short(message)));
        let last = said.into_iter().find(|(_, words)| !words.is_empty()).map(|(message, words)| {
            let by = chat.member(message.from).map(|by| if by.is_me { "You" } else { first_name(&by.name) });
            (format!("{}: {words}", by.unwrap_or("Someone")), ago(message.at))
        });
        let (words, at) = last.unwrap_or_else(|| ("No messages yet".into(), String::new()));
        let guests: Vec<_> = guests(&chat).collect();
        let guests = (!guests.is_empty()).then(|| {
            let words = format!("Only in the chat, from other homes: {}", guests.join(", "));
            div().pt(px(8.)).px(px(18.)).text_caption(&style).text_color(c.text_secondary).child(words)
        });
        let unread = (chat.unread > 0).then(|| {
            div()
                .flex_none()
                .px(px(8.))
                .rounded_full()
                .bg(c.accent_ground)
                .text_caption(&style)
                .text_color(c.on_accent)
                .child(chat.unread.to_string())
        });
        let id = chat.id;
        let line = div()
            .flex()
            .items_center()
            .gap(px(14.))
            .child(Icon::Comment.size(px(20.)).text_color(c.accent_text))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_body(&style).truncate().child(words))
                    .when(!at.is_empty(), |this| {
                        this.child(div().text_caption(&style).text_color(c.text_secondary).child(at))
                    }),
            )
            .children(unread)
            .child(Icon::ChevronRight.size(px(14.)).text_color(c.text_tertiary));
        let open = Tile::new("open-chat", "Open the chat", move |_, _, cx| open_apart(id, cx)).child(line);
        div()
            .child(Card::new().flush().child(div().p(px(6.)).child(open)))
            .children(guests)
            .children(not_there(&chat, cx).map(|words| div().pt(px(12.)).child(words)))
    }
}

/// Says who is in a group and not in its chat, with a way to let them in.
pub fn not_there(chat: &ChatView, cx: &App) -> Option<AnyElement> {
    let group = chat.group.as_ref().filter(|_| !chat.gone)?;
    let style = cx.style();
    let named = |people: &[Uuid]| {
        let names = people.iter().filter_map(|person| HomePeople::name(*person, cx));
        let names: Vec<String> = names.map(|name| first_name(name).to_owned()).collect();
        (!names.is_empty()).then(|| listed_in_short(&names))
    };
    let missing = named(&group.missing).map(|names| {
        let is = if group.missing.len() == 1 { "is" } else { "are" };
        let words = format!(
            "{names} {is} in the group, but not in its chat. Messages are end-to-end encrypted, so only someone in the \
             chat can add people to it."
        );
        let (id, people) = (chat.id, group.missing.clone());
        let add = Button::new("let-in", "Add to chat").icon(Icon::PersonAdd);
        let add = add.on_click(move |_, _, cx| Chats::of(cx).read(cx).change(id, Wish::Bring(people.clone())));
        Notice::new(Tone::Info, words).child(div().flex().pt(px(8.)).child(add))
    });
    let waiting = named(&group.waiting).map(|names| {
        let words = format!("{names} will join the chat after opening the app for the first time.");
        div().px(px(18.)).text_caption(&style).text_color(style.colors.text_secondary).child(words)
    });
    let is_there = missing.is_some() || waiting.is_some();
    is_there.then(|| div().flex().flex_col().gap(px(8.)).children(missing).children(waiting).into_any_element())
}

struct GroupDialog {
    chats: Entity<Chats>,
    /// The one that is there already.
    group: Option<Circle>,
    /// Those at home, without whoever is signed in.
    people: Vec<Uuid>,
    /// Those of other homes, who are only in the chat.
    guests: Vec<Address>,
    /// The guests that the chat had when this was opened.
    before: Vec<Address>,
    name: Entity<InputState>,
    /// What it is called if nobody types a name: after those in it.
    suggested: SharedString,
    emblem: Entity<EmblemChoice>,
    with_ai: WhichAis,
    is_saving: bool,
    trouble: Option<SharedString>,
    /// The window that asked, which hears of a new one.
    from: AnyWindowHandle,
    on_made: Option<OnMade>,
    _changes: [Subscription; 3],
}

impl GroupDialog {
    fn ask(
        group: Option<Circle>,
        people: Vec<Uuid>,
        guests: Vec<Address>,
        on_made: Option<OnMade>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let from = window.window_handle();
        let title = if group.is_some() { "Edit group" } else { "New group" };
        let make = move |window: &mut Window, cx: &mut App| {
            let view = cx.new(|cx| Self::new(group, people, guests, from, on_made, window, cx));
            let focus = view.read(cx).name.focus_handle(cx);
            Asked::focused(view, focus)
        };
        open_dialog(title, px(500.), make, window, cx);
    }

    fn new(
        group: Option<Circle>,
        people: Vec<Uuid>,
        guests: Vec<Address>,
        from: AnyWindowHandle,
        on_made: Option<OnMade>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let chats = Chats::of(cx);
        let me = cx.global::<Account>().me.person.id;
        let chat = group.as_ref().and_then(|group| chat_of(group.id, cx));
        let chat = chat.and_then(|id| chats.read(cx).view().chat(id).cloned());
        let (people, before) = match &group {
            Some(group) => {
                let people = group.people.iter().copied().filter(|person| *person != me).collect();
                let members = chat.iter().flat_map(|chat| &chat.members);
                let guests = members.filter(|member| member.home.is_some() && member.role != MemberRole::Ai);
                (people, guests.map(|member| member.address).collect())
            }
            None => (people, Vec::new()),
        };
        let named = group.as_ref().and_then(|group| group.name.clone()).unwrap_or_default();
        let name = cx.new(|cx| InputState::new(window, cx).default_value(named));
        let emblem = cx.new(|cx| {
            let mut emblem = chat.map_or_else(EmblemChoice::new, |chat| EmblemChoice::of(chat.id, &chat.emblem));
            emblem.set_name(name.read(cx).value().trim(), cx);
            emblem
        });
        let _changes = [
            cx.observe(&chats, |_, _, cx| cx.notify()),
            cx.subscribe_in(&name, window, |this: &mut Self, _, event, window, cx| {
                match event {
                    InputEvent::PressEnter { .. } => this.save(window, cx),
                    InputEvent::Change => {
                        let name = this.name.read(cx).value();
                        this.emblem.update(cx, |emblem, cx| emblem.set_name(name.trim(), cx));
                    }
                    _ => {}
                }
                this.trouble = None;
                cx.notify();
            }),
            cx.observe(&emblem, |_, _, cx| cx.notify()),
        ];
        let guests = if group.is_some() { before.clone() } else { guests };
        let mut this = Self {
            chats,
            group,
            people,
            guests,
            before,
            name,
            suggested: SharedString::default(),
            emblem,
            with_ai: WhichAis::of_a_group(),
            is_saving: false,
            trouble: None,
            from,
            on_made,
            _changes,
        };
        this.suggest(window, cx);
        this
    }

    /// Calls it after those in it, for as long as nobody has a better name.
    fn suggest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = &cx.global::<Account>().me.person.name;
        let mut names = vec![first_name(me).to_owned()];
        let here = HomePeople::with_account(cx).iter().filter(|(id, _)| self.people.contains(id));
        names.extend(here.map(|(_, name)| first_name(name).to_owned()));
        let contacts = &self.chats.read(cx).view().contacts;
        let guests = contacts.iter().filter(|contact| self.guests.contains(&contact.address));
        names.extend(guests.map(|contact| first_name(&contact.name).to_owned()));
        self.suggested = if names.len() > 1 { listed_in_short(&names).into() } else { SharedString::default() };
        let shown =
            if self.suggested.is_empty() { "Such as Parents or Football".into() } else { self.suggested.clone() };
        self.name.update(cx, |name, cx| name.set_placeholder(shown, window, cx));
        cx.notify();
    }

    fn called(&self, cx: &App) -> String {
        let typed = self.name.read(cx).value().trim().to_owned();
        if typed.is_empty() { self.suggested.to_string() } else { typed }
    }

    /// What somebody still has to do before it can be saved.
    fn missing(&self, cx: &App) -> Option<&'static str> {
        // Whoever is alone in a group that is there already goes on using it.
        let has_people = self.group.is_some() || !self.people.is_empty() || !self.guests.is_empty();
        match has_people {
            false => Some("Select someone"),
            true => self.called(cx).is_empty().then_some("Enter a name"),
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_saving || self.missing(cx).is_some() {
            return;
        }
        let (session, name) = (Account::session(cx), self.called(cx));
        let mut people = self.people.clone();
        let now = self.group.as_ref();
        if let Some(group) = now {
            // Somebody may have joined the home meanwhile, or lost their account.
            let me = cx.global::<Account>().me.person.id;
            people.push(me);
            let is_same = group.people.len() == people.len() && group.people.iter().all(|id| people.contains(id));
            if is_same && group.name.as_ref() == Some(&name) {
                return self.saved(group.clone(), window, cx);
            }
        }
        (self.is_saving, self.trouble) = (true, None);
        let id = now.map(|group| group.id);
        cx.ask_in(
            window,
            async move {
                match id {
                    Some(id) => session.change_circle(id, name, people).await,
                    None => session.add_group(name, people).await,
                }
            },
            |this, answer, window, cx| {
                this.is_saving = false;
                match answer {
                    Ok(group) => {
                        // The hub tells it too, but whoever asked sees it right away.
                        Circles::learn(group.clone(), cx);
                        this.saved(group, window, cx);
                    }
                    Err(error) => this.trouble = Some(failure(&error, cx)),
                }
                cx.notify();
            },
        )
        .detach();
        cx.notify();
    }

    /// The hub knows the group as it is now, and its chat has to hear of it from this device.
    fn saved(&mut self, group: Circle, window: &mut Window, cx: &mut Context<Self>) {
        let me = self.chats.read(cx).me();
        let emoji = self.emblem.read(cx).as_emoji().to_owned();
        let chat = me.and_then(|me| {
            self.chats.update(cx, |chats, cx| {
                let id = Circle::chat(group.id, me.home);
                let has_begun = chats.view().chat(id).is_some_and(|chat| !chat.gone);
                let with_ai = self.with_ai.is_wanted(me.home, me, &self.guests);
                let chat = chats.start_group(&group, &emoji, &self.guests, with_ai, cx)?;
                if !has_begun {
                    self.with_ai.ask_for_others(chat, me, &self.guests, chats);
                    return Some((chat, false));
                }
                let known = self.group.as_ref().map(|group| group.people.as_slice()).unwrap_or_default();
                let new: Vec<Uuid> = self.people.iter().copied().filter(|person| !known.contains(person)).collect();
                if !new.is_empty() {
                    chats.change(chat, Wish::Bring(new));
                }
                let new: Vec<_> = self.guests.iter().copied().filter(|who| !self.before.contains(who)).collect();
                if !new.is_empty() {
                    chats.change(chat, Wish::Add(new));
                }
                for who in self.before.iter().filter(|who| !self.guests.contains(who)) {
                    chats.change(chat, Wish::Remove(*who));
                }
                Some((chat, true))
            })
        });
        // A new chat has its emoji from the start.
        if let Some((chat, has_begun)) = chat
            && (has_begun || emoji.is_empty())
        {
            save_emblem(&self.emblem, chat, &self.chats, cx);
        }
        close_dialog(window, cx);
        if let Some(on_made) = self.on_made.take() {
            let from = self.from;
            cx.defer(move |cx| drop(from.update(cx, |_, window, cx| on_made(group, window, cx))));
        }
    }

    /// Those at home, and then those of other homes.
    fn people(&self, contacts: &[Contact], me: Option<Address>, cx: &mut Context<Self>) -> Vec<FormGroup> {
        let mine = cx.global::<Account>().me.person.id;
        let here: Vec<_> = HomePeople::with_account(cx).iter().filter(|(id, _)| *id != mine).cloned().collect();
        let mut rows: Vec<_> = Vec::new();
        for (id, name) in here {
            let known = contacts.iter().find(|contact| contact.person == Some(id));
            let note = known.is_some_and(|contact| contact.identity.is_none());
            let note = note.then(|| format!("{NOT_YET}. They join the chat when they do."));
            let row = person(id, &name, Some(id), note.as_deref(), self.people.contains(&id), HowMany::Several);
            let pick = cx.listener(move |this, _: &ClickEvent, window, cx| {
                toggle(&mut this.people, id);
                this.suggest(window, cx);
            });
            rows.push(row.on_click(pick));
        }
        let elsewhere = contacts.iter().filter(|contact| {
            !contact.is_ai() && contact.identity.is_some() && me.is_some_and(|me| me.home != contact.address.home)
        });
        let pick = |this: &mut Self, who, window: &mut Window, cx: &mut Context<Self>| {
            toggle(&mut this.guests, who);
            this.suggest(window, cx);
        };
        let elsewhere = to_choose(elsewhere, me, &self.guests, HowMany::Several, cx, pick);
        let here = match rows.is_empty() {
            true if elsewhere.is_empty() => Some(nobody_else(cx)),
            true => None,
            false if elsewhere.is_empty() => Some(FormGroup::new().children(rows)),
            // Those of other homes stand under the name of theirs.
            false => Some(FormGroup::new().title("At home").children(rows)),
        };
        here.into_iter().chain(elsewhere).collect()
    }
}

impl Render for GroupDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let me = self.chats.read(cx).me();
        let contacts = self.chats.read(cx).view().contacts.clone();
        let people = self.people(&contacts, me, cx);
        let shown = HomePeople::with_account(cx).iter().filter(|(id, _)| self.people.contains(id));
        let mut shown: Vec<_> = shown.map(|(id, name)| (name.clone(), Some(*id))).collect();
        let guests = contacts.iter().filter(|contact| self.guests.contains(&contact.address));
        shown.extend(guests.map(|contact| (contact.name.clone(), contact.person)));
        let name = Field::new(&self.name, "Group name");
        let emblem = choose_emblem(&self.emblem, &self.called(cx), shown, name, cx);
        let is_new = self.group.is_none();
        let words = match is_new {
            true => {
                "Everyone in the group sees its chat and everything shared with it: files, photos, events and wiki \
                 pages. The others at home can't see that the group exists."
            }
            false => {
                "Someone you add sees everything shared with the group, and new messages in its chat. Someone you \
                 remove can't see any of it any more."
            }
        };
        let of_others = (!self.guests.is_empty()).then_some(
            "People from other homes are only in the chat. To share an album, folder or calendar with them, share it \
             with their home.",
        );
        let quiet = |words: &'static str| div().px(CARD_EDGE).text_note(&style).child(words);
        let has_ai = contacts.iter().any(|contact| contact.is_ai() && contact.identity.is_some());
        let ais = me.filter(|_| is_new && has_ai);
        let ais = ais.map(|me| self.with_ai.draw(&contacts, me, &self.guests, |this: &mut Self| &mut this.with_ai, cx));
        let content = div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(emblem)
            .child(quiet(words))
            .children(people)
            .child(smooth("guests").in_gap(px(18.)).children(of_others.map(quiet)))
            .children(ais);
        let label = if is_new { "Create group" } else { "Save" };
        let save = Button::new("save", label)
            .primary()
            .needs(self.missing(cx))
            .busy(self.is_saving)
            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        let cancel = Button::cancel("cancel").on_click(|_, window, cx| close_dialog(window, cx));
        let trouble = self.trouble.clone().map(|words| Notice::new(Tone::Caution, words));
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(dialog_content(content, window, cx))
            .child(smooth("trouble").in_gap(px(18.)).children(trouble))
            .child(dialog_buttons(save, cancel, None, cx))
    }
}
