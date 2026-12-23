//! The whole page: conversations on the left, the open one on the right.

use std::{collections::HashMap, path::PathBuf};

use gpui_kit::base::motion::transition;
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, Context, Entity, SharedString, Subscription, Window, div, linear_color_stop, linear_gradient,
    px,
};
use hub_app::{Account, Loaded, failure, follow, online};
use hub_client::protocol::{
    Role,
    ai::{
        AiEvent, AiStatus, Answer, Computer, Content, Conversation, ConversationChange, ConversationKind,
        ConversationState, Notification,
    },
};
use hub_ui::{ActiveStyle, Button, Icon, Kind, Light, Picked, StyledText, glass, glow, menu, shine};
use jiff::{ToSpan, ZonedDateTime, tz::TimeZone};
use uuid::Uuid;

use crate::{
    composer::{Composer, Said},
    hands, look,
    mind::{Mind, Wish},
    motion::{quick, smooth},
    setup::{Chosen, Setup},
    transcript::Transcript,
};

const LIST_WIDTH: f32 = 264.;

pub struct Assistant {
    status: Loaded<AiStatus>,
    conversations: Loaded<Vec<Conversation>>,
    /// The open conversation. A new one when empty.
    open: Option<Entity<Transcript>>,
    /// Those that were opened since the app started, so that going back to one is instant.
    known: HashMap<Uuid, Entity<Transcript>>,
    composer: Option<Entity<Composer>>,
    /// In view instead of a conversation.
    mind: Option<Entity<Mind>>,
    /// What the AI wanted to say and nobody has seen yet, newest first.
    pub(crate) news: Vec<Notification>,
    /// Open while the owner chooses the AI, or as long as there is none.
    setup: Option<Entity<Setup>>,
    /// For the next new conversation, when it is not the usual one.
    model: Option<String>,
    /// The folder the next new conversation works in.
    computer: Option<Computer>,
    shows_list: bool,
    subscriptions: Vec<Subscription>,
}

impl Assistant {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut events = follow(cx, Account::session(cx).ai().events());
        cx.spawn(async move |this, cx| {
            while let Some(event) = events.recv().await {
                if this.update(cx, |this, cx| this.apply(event, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut this = Self {
            status: Loaded::Loading,
            conversations: Loaded::Loading,
            open: None,
            known: HashMap::new(),
            composer: None,
            mind: None,
            news: Vec::new(),
            setup: None,
            model: None,
            computer: None,
            shows_list: true,
            subscriptions: Vec::new(),
        };
        this.load(cx);
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.load_news(cx);
        let ai = Account::session(cx).ai();
        let status = ai.clone();
        Loaded::fetch(cx, |this: &mut Self| &mut this.status, async move { status.status().await });
        Loaded::fetch(cx, |this: &mut Self| &mut this.conversations, async move { ai.conversations().await });
    }

    fn apply(&mut self, event: AiEvent, cx: &mut Context<Self>) {
        let about = match &event {
            AiEvent::Reload => {
                self.load(cx);
                if let Some(mind) = &self.mind {
                    mind.update(cx, Mind::load);
                }
                for transcript in self.known.values() {
                    transcript.update(cx, Transcript::load);
                }
                return;
            }
            AiEvent::Notification { notification } => {
                self.hear(notification.clone(), cx);
                return;
            }
            AiEvent::NotificationsRead { ids } => {
                self.news_read(ids, cx);
                return;
            }
            AiEvent::SchedulesChanged | AiEvent::MemoriesChanged | AiEvent::PagesChanged => {
                if let Some(mind) = &self.mind {
                    mind.update(cx, |mind, cx| match event {
                        AiEvent::SchedulesChanged => mind.load_schedules(cx),
                        AiEvent::MemoriesChanged => mind.load_memories(cx),
                        _ => mind.load_pages(cx),
                    });
                }
                return;
            }
            AiEvent::Conversation { conversation } => {
                if let Loaded::Ready(all) = &mut self.conversations {
                    all.retain(|other| other.id != conversation.id);
                    let place = all.partition_point(|other| other.updated_at > conversation.updated_at);
                    all.insert(place, conversation.clone());
                }
                cx.notify();
                conversation.id
            }
            AiEvent::ConversationDeleted { conversation } => {
                if let Loaded::Ready(all) = &mut self.conversations {
                    all.retain(|other| other.id != *conversation);
                }
                let gone = self.known.remove(conversation);
                if gone.is_some() && gone == self.open {
                    self.open = None;
                }
                cx.notify();
                return;
            }
            AiEvent::Queued { conversation, .. }
            | AiEvent::Entry { conversation, .. }
            | AiEvent::Thinking { conversation, .. }
            | AiEvent::Text { conversation, .. }
            | AiEvent::DraftDropped { conversation }
            | AiEvent::CallDone { conversation, .. } => *conversation,
            AiEvent::Call { call } => call.conversation,
            _ => return,
        };
        self.know(cx);
        if let Some(transcript) = self.known.get(&about) {
            transcript.update(cx, |transcript, cx| transcript.apply(event, cx));
        }
    }

    /// A new conversation gets its id a moment after it was opened.
    fn know(&mut self, cx: &Context<Self>) {
        if let Some(open) = &self.open
            && let Some(id) = open.read(cx).id
        {
            self.known.entry(id).or_insert_with(|| open.clone());
        }
    }

    pub(crate) fn show(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.know(cx);
        self.mind = None;
        self.read_about(id, cx);
        let transcript = match self.known.get(&id) {
            Some(transcript) => transcript.clone(),
            None => {
                let transcript = cx.new(|cx| Transcript::open(id, cx));
                self.known.insert(id, transcript.clone());
                self.watch(&transcript, cx);
                transcript
            }
        };
        self.open = Some(transcript);
        cx.notify();
    }

    fn start_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.know(cx);
        self.mind = None;
        self.open = None;
        self.write(window, cx);
    }

    fn watch(&mut self, transcript: &Entity<Transcript>, cx: &mut Context<Self>) {
        self.subscriptions.push(cx.observe(transcript, |_, _, cx| cx.notify()));
    }

    fn write(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(composer) = &self.composer {
            composer.update(cx, |composer, cx| composer.focus(window, cx));
        }
        cx.notify();
    }

    fn say(&mut self, content: Vec<Content>, cx: &mut Context<Self>) {
        if let Some(id) = self.open.as_ref().and_then(|open| open.read(cx).id) {
            self.read_about(id, cx);
        }
        let words = content.iter().find_map(|c| if let Content::Text { text } = c { Some(text.clone()) } else { None });
        match &self.open {
            Some(open) => open.update(cx, |open, cx| match (open.question(), words) {
                (Some(call), Some(text)) => open.answer(call, Answer::Text { text }, cx),
                _ => open.send(content, cx),
            }),
            None => {
                let transcript = cx.new(|cx| Transcript::begin(content, self.model.take(), self.computer.take(), cx));
                self.watch(&transcript, cx);
                self.open = Some(transcript);
            }
        }
        cx.notify();
    }

    fn set_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let setup = cx.new(|cx| Setup::new(window, cx));
        cx.subscribe(&setup, |this, _, chosen, cx| {
            let was_ready = this.status.ready().is_some_and(|status| status.ready);
            if matches!(chosen, Chosen::Done) || !was_ready {
                this.setup = None;
            }
            this.load(cx);
            cx.notify();
        })
        .detach();
        self.setup = Some(setup);
        cx.notify();
    }

    /// Which AI answers here.
    fn model_menu(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let models = &self.status.ready()?.models;
        let own = match &self.open {
            Some(open) => open.read(cx).conversation().and_then(|conversation| conversation.model.as_ref()),
            None => self.model.as_ref(),
        };
        let now = own.or(models.first())?.clone();
        let is_owner = cx.global::<Account>().me.role == Role::Owner;
        let mut options: Vec<Picked> = models
            .iter()
            .map(|name| if *name == now { Picked::from(name).icon(Icon::Check) } else { Picked::from(name) })
            .collect();
        if is_owner {
            options.push(Picked::from("Choose others").icon(Icon::Chip).divided());
        } else if models.len() < 2 {
            return None;
        }
        let (this, names) = (cx.weak_entity(), models.clone());
        let trigger = Button::new("model", now).kind(Kind::Subtle);
        let menu = menu("models", trigger, Anchor::TopRight, options, move |index, window, cx| {
            let _ = this.update(cx, |this, cx| match names.get(index) {
                Some(name) => this.use_model(name.clone(), cx),
                None => this.set_up(window, cx),
            });
        });
        Some(menu.into_any_element())
    }

    fn use_model(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(id) = self.open.as_ref().and_then(|open| open.read(cx).id) else {
            self.model = Some(name);
            cx.notify();
            return;
        };
        self.change(id, ConversationChange { model: Some(name), ..Default::default() }, cx);
    }

    /// Where the open conversation works, or the next one.
    fn computer<'a>(&'a self, cx: &'a Context<Self>) -> Option<&'a Computer> {
        match &self.open {
            Some(open) => open.read(cx).conversation().and_then(|conversation| conversation.computer.as_ref()),
            None => self.computer.as_ref(),
        }
    }

    /// Lets the AI work in a folder on this computer, or no longer.
    fn work_in(&mut self, folder: Option<PathBuf>, cx: &mut Context<Self>) {
        let chosen = folder.map(|folder| hands::choose(&folder, cx));
        let Some(open) = self.open.clone() else {
            self.computer = chosen;
            cx.notify();
            return;
        };
        let (id, now) = (open.read(cx).id, self.computer(cx).cloned());
        let nowhere = now.map(|computer| Computer { folder: String::new(), ..computer });
        let (Some(id), Some(computer)) = (id, chosen.or(nowhere)) else { return };
        self.change(id, ConversationChange { computer: Some(computer), ..Default::default() }, cx);
    }

    /// The hub tells every app about it, this one included.
    fn change(&self, id: Uuid, change: ConversationChange, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.change(id, &change).await });
        cx.spawn(async move |this, cx| {
            let Err(error) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                let words = failure(&error, cx);
                if let Some(open) = this.known.get(&id).or(this.open.as_ref()).cloned() {
                    open.update(cx, |open, cx| open.show_trouble(words, cx));
                }
            });
        })
        .detach();
    }

    /// Starts a conversation with these words, from somewhere else in the app.
    pub fn ask(&mut self, words: String, cx: &mut Context<Self>) {
        self.know(cx);
        self.mind = None;
        self.open = None;
        self.say(vec![Content::Text { text: words }], cx);
    }

    /// The conversation that most deserves a look: one with a question, or else one the AI is working on.
    pub fn at_hand(&self) -> Option<&Conversation> {
        let all = self.conversations.ready()?;
        let first = |state| {
            let mut shown = all.iter().filter(|other| !other.archived && other.kind != ConversationKind::Helper);
            shown.find(|conversation| conversation.state == state)
        };
        first(ConversationState::Waiting).or_else(|| first(ConversationState::Working))
    }

    pub fn is_ready(&self) -> bool {
        self.status.ready().is_none_or(|status| status.ready)
    }

    fn put_away(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        let change = ConversationChange { archived: Some(true), ..Default::default() };
        if self.open.as_ref().is_some_and(|open| open.read(cx).id == Some(id)) {
            self.open = None;
        }
        if let Loaded::Ready(all) = &mut self.conversations
            && let Some(conversation) = all.iter_mut().find(|conversation| conversation.id == id)
        {
            conversation.archived = true;
        }
        let answer = online(cx, async move { ai.change(id, &change).await });
        cx.spawn(async move |this, cx| {
            if let Err(error) = answer.await {
                let _ = this.update(cx, |this, cx| {
                    failure(&error, cx);
                    this.load(cx);
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn list(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let selected = self.open.as_ref().filter(|_| self.mind.is_none()).and_then(|open| open.read(cx).id);
        let lines = self.conversations.show(cx, |all| {
            let visible = |conversation: &&Conversation| !conversation.archived;
            let of = |kind| move |conversation: &&Conversation| conversation.kind == kind;
            let mut lines: Vec<AnyElement> = Vec::new();
            let mut heading = None;
            for conversation in all.iter().filter(visible).filter(of(ConversationKind::Task)).take(6) {
                if heading.replace("On its own").is_none() {
                    lines.push(self.heading("On its own", cx).into_any_element());
                }
                lines.push(self.line(conversation, selected, cx));
            }
            let now = ZonedDateTime::now();
            for conversation in all.iter().filter(visible).filter(of(ConversationKind::Chat)) {
                let group = age(&conversation.updated_at.to_zoned_datetime(TimeZone::system()), &now);
                if heading.replace(group) != Some(group) {
                    lines.push(self.heading(group, cx).into_any_element());
                }
                lines.push(self.line(conversation, selected, cx));
            }
            div().flex().flex_col().gap(px(2.)).children(lines).into_any_element()
        });
        let width = transition("list", if self.shows_list { LIST_WIDTH } else { 0. }, smooth(), window, cx);
        div()
            .flex_none()
            .w(px(width))
            .h_full()
            .pt(px(12.))
            .pb(px(16.))
            .overflow_hidden()
            .child(
                div()
                    .relative()
                    .w(px(LIST_WIDTH - 12.))
                    .h_full()
                    .flex()
                    .flex_col()
                    .rounded(style.metrics.card_radius)
                    .child(glass(style.metrics.card_radius))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_none()
                            .h(px(56.))
                            .pl(px(20.))
                            .pr(px(10.))
                            .child(div().flex_1().text_strong(&style).child("Conversations"))
                            .child(
                                Button::icon_only("new", Icon::Compose, "New conversation")
                                    .on_click(cx.listener(|this, _, window, cx| this.start_new(window, cx))),
                            ),
                    )
                    .child(
                        div()
                            .id("conversations")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px(px(8.))
                            .pb(px(12.))
                            .children(self.news_list(cx))
                            .child(lines),
                    )
                    .child(self.behind(cx)),
            )
            .into_any_element()
    }

    /// The way to everything about the AI itself.
    fn behind(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        div().flex_none().p(px(8.)).border_t_1().border_color(c.divider).child(
            div()
                .id("behind")
                .role(gpui_kit::Role::Button)
                .aria_label("Behind the scenes")
                .flex()
                .items_center()
                .gap(px(10.))
                .h(px(40.))
                .px(px(12.))
                .rounded(style.metrics.control_radius + px(2.))
                .cursor_pointer()
                .text_body(&style)
                .map(|this| match self.mind.is_some() {
                    true => this.bg(c.glow_along()).text_color(c.text),
                    false => this.text_color(c.text_secondary).hover(|this| this.bg(c.subtle_hover)),
                })
                .on_click(cx.listener(|this, _, window, cx| this.look_behind(window, cx)))
                .child(Icon::Idea.size(px(16.)).text_color(c.accent_text))
                .child("Behind the scenes"),
        )
    }

    fn look_behind(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mind = cx.new(|cx| Mind::new(window, cx));
        cx.subscribe(&mind, |this, _, wish, cx| match wish {
            Wish::Conversation(id) => this.show(*id, cx),
        })
        .detach();
        self.mind = Some(mind);
        cx.notify();
    }

    fn heading(&self, words: &'static str, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        div()
            .px(px(12.))
            .pt(px(14.))
            .pb(px(4.))
            .text_caption(&style)
            .text_color(style.colors.text_tertiary)
            .child(words)
    }

    fn line(&self, conversation: &Conversation, selected: Option<Uuid>, cx: &Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let id = conversation.id;
        let is_selected = selected == Some(id);
        let title = match conversation.title.trim() {
            "" => "New conversation".to_owned(),
            title => title.to_owned(),
        };
        let mark = match conversation.state {
            ConversationState::Working => {
                Some(Light::new(("light", id.as_u128() as u64), px(12.)).working(true).into_any_element())
            }
            ConversationState::Waiting => Some(div().size(px(8.)).rounded_full().bg(c.accent_text).into_any_element()),
            ConversationState::Failed => Some(Icon::Warning.size(px(12.)).text_color(c.caution).into_any_element()),
            ConversationState::Idle if self.has_news(id) => {
                Some(div().size(px(8.)).rounded_full().bg(c.accent_text).into_any_element())
            }
            ConversationState::Idle => None,
        };
        let group = SharedString::from(format!("line-{id}"));
        div()
            .id(("conversation", id.as_u128() as u64))
            .group(group.clone())
            .relative()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(36.))
            .pl(px(12.))
            .pr(px(6.))
            .rounded(style.metrics.control_radius + px(2.))
            .cursor_pointer()
            .map(|this| match is_selected {
                true => this.bg(c.glow_along()),
                false => this.hover(|this| this.bg(c.subtle_hover)).active(|this| this.bg(c.subtle_pressed)),
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.show(id, cx);
                this.write(window, cx);
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_body(&style)
                    .text_color(if is_selected { c.text } else { c.text_secondary })
                    .child(title),
            )
            .children(mark)
            .child(div().absolute().right(px(4.)).opacity(0.).group_hover(group, |this| this.opacity(1.)).child(
                div().rounded(px(6.)).bg(c.flyout).child(
                    Button::icon_only(("put-away", id.as_u128() as u64), Icon::Archive, "Put away").on_click(
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.put_away(id, cx);
                        }),
                    ),
                ),
            ))
            .into_any_element()
    }

    /// What is there before anything was said.
    fn greeting(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let name = &cx.global::<Account>().me.person.name;
        let name = name.split_whitespace().next().unwrap_or(name).to_owned();
        let greeting = match ZonedDateTime::now().hour() {
            5..=11 => "Good morning",
            12..=17 => "Good afternoon",
            _ => "Good evening",
        };
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_end()
            .pb(px(32.))
            .gap(px(22.))
            .child(Light::new("greeting", px(56.)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(4.))
                    .child(div().text_title(&style).child(format!("{greeting}, {name}")))
                    .child(
                        div()
                            .text_size(look::text_size(&style))
                            .line_height(look::line_height(&style))
                            .text_color(style.colors.text_secondary)
                            .child("What can I do for you?"),
                    ),
            )
    }

    fn ideas(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        const IDEAS: [(Icon, &str, &str); 4] = [
            (Icon::Table, "Make a shopping list", "Make a shopping list for the family"),
            (Icon::Calendar, "Plan the weekend", "What should we do this weekend?"),
            (Icon::Bell, "Remind me of something", "I want you to remind me of something"),
            (Icon::Idea, "What can you do?", "What can you do for us?"),
        ];
        let style = cx.style();
        let c = &style.colors;
        div().flex().flex_wrap().justify_center().gap(px(8.)).children(IDEAS.into_iter().map(|(icon, name, words)| {
            div()
                .id(name)
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(36.))
                .px(px(14.))
                .rounded_full()
                .border_1()
                .border_color(c.control_border)
                .bg(c.control)
                .text_body(&style)
                .text_color(c.text_secondary)
                .cursor_pointer()
                .hover(|this| this.bg(c.control_hover).text_color(c.text))
                .active(|this| this.bg(c.control_pressed))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.say(vec![Content::Text { text: words.into() }], cx);
                    this.write(window, cx);
                }))
                .child(icon.size(px(15.)).text_color(c.accent_text))
                .child(name)
        }))
    }
}

/// The heading a conversation of this age stands under.
fn age(then: &ZonedDateTime, now: &ZonedDateTime) -> &'static str {
    let (then, today) = (then.date(), now.date());
    if then >= today {
        "Today"
    } else if then >= today.saturating_sub(1.day()) {
        "Yesterday"
    } else if then >= today.saturating_sub(7.days()) {
        "The last week"
    } else if then >= today.saturating_sub(31.days()) {
        "The last month"
    } else {
        "Earlier"
    }
}

impl Render for Assistant {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let page = div().size_full().flex();
        match &self.status {
            Loaded::Ready(status) if !status.ready && self.setup.is_none() => self.set_up(window, cx),
            Loaded::Ready(_) => {}
            other => {
                let waiting = other.show(cx, |_| div().into_any_element());
                return page.flex_col().p(px(40.)).child(waiting);
            }
        }
        if let Some(setup) = &self.setup {
            return page.child(setup.clone());
        }
        let composer = match &self.composer {
            Some(composer) => composer.clone(),
            None => {
                let composer = cx.new(|cx| Composer::new(window, cx));
                let said = cx.subscribe(&composer, |this, _, said, cx| match said {
                    Said::Send(content) => this.say(content.clone(), cx),
                    Said::WorkIn(folder) => this.work_in(folder.clone(), cx),
                    Said::Stop => {
                        if let Some(open) = &this.open {
                            open.update(cx, Transcript::stop);
                        }
                    }
                });
                self.subscriptions.push(said);
                self.composer = Some(composer.clone());
                composer.update(cx, |composer, cx| composer.focus(window, cx));
                composer
            }
        };
        let (is_working, is_answering, title) = self.open.as_ref().map_or((false, false, None), |open| {
            let open = open.read(cx);
            let title = open.conversation().map(|conversation| SharedString::from(conversation.title.clone()));
            (open.is_working(), open.question().is_some(), title)
        });
        let computer = self.computer(cx).cloned();
        composer.update(cx, |composer, cx| {
            if composer.computer != computer {
                composer.computer = computer;
                cx.notify();
            }
            if (composer.is_working, composer.is_answering) != (is_working, is_answering) {
                (composer.is_working, composer.is_answering) = (is_working, is_answering);
                cx.notify();
            }
        });

        // Before anything was said the field is in the middle. It glides down with the first words.
        let is_new = self.open.is_none();
        let rise = transition("rise", if is_new { 1.0_f32 } else { 0. }, smooth(), window, cx);
        let calm = transition("calm", if is_new { 1.0_f32 } else { 0. }, quick(), window, cx);
        let header = div()
            .flex()
            .items_center()
            .flex_none()
            .gap(px(8.))
            .h(px(56.))
            .px(px(12.))
            .child(
                Button::icon_only("list", Icon::Panel, if self.shows_list { "Hide the list" } else { "Show the list" })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.shows_list = !this.shows_list;
                        cx.notify();
                    })),
            )
            .child(div().flex_1().min_w_0().truncate().text_strong(&style).children(title))
            .children(self.model_menu(cx));
        let middle = match &self.open {
            Some(open) => div().size_full().child(open.clone()).into_any_element(),
            None => self.greeting(cx).into_any_element(),
        };
        let talk = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .when(calm > 0., |this| {
                this.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .opacity(calm)
                        .child(shine(glow::amber(), px(460.), if style.dark { 0.10 } else { 0.16 }))
                        .child(shine(glow::violet(), px(420.), 0.12)),
                )
            })
            .child(header)
            // Words that scroll away end at a line that fades out to both sides, not in the middle of nowhere.
            .child(div().flex().flex_none().h(px(1.)).px(px(28.)).opacity(1. - calm).children([90., 270.].map(|to| {
                div().flex_1().h_full().bg(linear_gradient(
                    to,
                    linear_color_stop(style.colors.divider.opacity(0.), 0.),
                    linear_color_stop(style.colors.divider, 1.),
                ))
            })))
            .child(div().flex_1().min_h_0().child(middle))
            .child(div().flex().flex_none().justify_center().px(px(24.)).child(composer))
            .child(
                div()
                    .flex_none()
                    .h(px(20. + 236. * rise))
                    .pt(px(20.))
                    .px(px(24.))
                    .overflow_hidden()
                    .when(calm > 0., |this| this.child(div().opacity(calm).child(self.ideas(cx)))),
            );
        let Some(mind) = &self.mind else { return page.child(self.list(window, cx)).child(talk) };
        let mind = div().flex_1().min_w_0().h_full().pt(px(20.)).child(mind.clone());
        page.child(self.list(window, cx)).child(mind)
    }
}
