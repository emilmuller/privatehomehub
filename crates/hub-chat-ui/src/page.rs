//! The whole page: conversations on the left, the open one on the right.

use std::{collections::HashMap, path::PathBuf};

use gpui_kit::base::motion::transition;
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Context, Entity, EventEmitter, SharedString, Subscription, Window, div, linear_color_stop,
    linear_gradient, px,
};
use hub_app::{Account, Loaded, Thing, failure, follow, keep, keep_in, now_showing, online, show};
use hub_client::protocol::{
    Role,
    ai::{
        AiEvent, AiStatus, Answer, Computer, Content, Conversation, ConversationChange, ConversationKind,
        ConversationState, Notification,
    },
};
use hub_ui::{ActiveStyle, Button, Icon, Kind, Light, Picked, StyledText, Toolbar, horizon, menu};
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::{
    ASSISTANT,
    composer::{Composer, Said},
    hands,
    list::Finder,
    look,
    mind::Mind,
    motion::{quick, smooth},
    setup::{Chosen, Setup},
    timeline::Timeline,
    transcript::Transcript,
};

pub struct Assistant {
    /// Whether this is the one that hears from the hub and tells everybody else: the pages in the windows, the strip
    /// on the left, and whoever is busy with something else.
    pub(crate) listens: bool,
    /// The conversation this window is for. It shows nothing else then.
    only: Option<Uuid>,
    status: Loaded<AiStatus>,
    pub(crate) conversations: Loaded<Vec<Conversation>>,
    /// The open conversation. A new one when empty.
    pub(crate) open: Option<Entity<Transcript>>,
    /// Shows the open conversation.
    timeline: Option<Entity<Timeline>>,
    /// Those that were opened since the app started, so that going back to one is instant.
    known: HashMap<Uuid, Entity<Transcript>>,
    composer: Option<Entity<Composer>>,
    /// In view instead of a conversation.
    pub(crate) mind: Option<Entity<Mind>>,
    /// What the AI wanted to say and nobody has seen yet, newest first.
    pub(crate) news: Vec<Notification>,
    /// Open while the owner chooses the AI, or as long as there is none.
    setup: Option<Entity<Setup>>,
    /// For the next new conversation, when it is not the usual one.
    model: Option<String>,
    /// The folder the next new conversation works in.
    computer: Option<Computer>,
    pub(crate) shows_list: bool,
    pub(crate) finder: Finder,
    subscriptions: Vec<Subscription>,
}

impl EventEmitter<AiEvent> for Assistant {}

impl Assistant {
    /// The one that hears from the hub, for as long as somebody is signed in.
    pub fn listening(cx: &mut App) -> Entity<Self> {
        keep(cx, |cx| {
            let mut events = follow(cx, Account::session(cx).ai().events());
            cx.spawn(async move |this, cx| {
                while let Some(event) = events.recv().await {
                    let heard = this.update(cx, |this: &mut Self, cx| {
                        this.apply(event.clone(), cx);
                        cx.emit(event);
                    });
                    if heard.is_err() {
                        break;
                    }
                }
            })
            .detach();
            Self::new(true, None, cx)
        })
    }

    /// The page in this window.
    pub fn of(window: &mut Window, cx: &mut App) -> Entity<Self> {
        Self::shown(None, window, cx)
    }

    fn shown(only: Option<Uuid>, window: &mut Window, cx: &mut App) -> Entity<Self> {
        let listening = Self::listening(cx);
        keep_in(window, cx, |window, cx| {
            let mut this = Self::new(false, only, cx);
            this.subscriptions.push(cx.subscribe(&listening, |this, _, event, cx| this.apply(event.clone(), cx)));
            if let Some(only) = only {
                this.show(only, cx);
                // The AI names a conversation once it knows what it is about.
                cx.observe_in(&listening, window, move |_, listening, window, cx| {
                    if let Some(title) = listening.read(cx).title_of(only) {
                        now_showing(window_of(only), title, ASSISTANT.icon, window, cx);
                    }
                })
                .detach();
            }
            this
        })
    }

    fn new(listens: bool, only: Option<Uuid>, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            listens,
            only,
            status: Loaded::Loading,
            conversations: Loaded::Loading,
            open: None,
            timeline: None,
            known: HashMap::new(),
            composer: None,
            mind: None,
            news: Vec::new(),
            setup: None,
            model: None,
            computer: None,
            shows_list: only.is_none(),
            finder: Finder::default(),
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
        self.timeline = Some(cx.new(|cx| Timeline::of(transcript.clone(), cx)));
        self.open = Some(transcript);
        cx.notify();
    }

    /// Shows a conversation at the place that was found in it.
    pub(crate) fn show_place(&mut self, id: Uuid, entry: Uuid, cx: &mut Context<Self>) {
        self.show(id, cx);
        if let Some(open) = &self.open {
            open.update(cx, |open, cx| open.reveal(entry, cx));
        }
    }

    pub(crate) fn start_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.know(cx);
        self.mind = None;
        self.open = None;
        self.write(window, cx);
    }

    fn watch(&mut self, transcript: &Entity<Transcript>, cx: &mut Context<Self>) {
        self.subscriptions.push(cx.observe(transcript, |_, _, cx| cx.notify()));
    }

    pub(crate) fn write(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
                self.timeline = Some(cx.new(|cx| Timeline::of(transcript.clone(), cx)));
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

    /// Gives a conversation a window of its own.
    pub(crate) fn open_apart(&self, id: Uuid, cx: &mut Context<Self>) {
        show(thing_of(id, self.title_of(id).unwrap_or_default()), cx);
    }

    fn title_of(&self, id: Uuid) -> Option<SharedString> {
        let conversation = self.conversations.ready()?.iter().find(|one| one.id == id)?;
        Some(conversation.title.clone().into()).filter(|title: &SharedString| !title.is_empty())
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
    pub(crate) fn change(&self, id: Uuid, change: ConversationChange, cx: &mut Context<Self>) {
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
            (Icon::Table, "Make a packing list", "Make a packing list for the cabin"),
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
                .child(icon.size(px(16.)).text_color(c.accent_text))
                .child(name)
        }))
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
                return page
                    .flex_col()
                    .child(Toolbar::new(ASSISTANT.name).bare())
                    .child(div().p(px(40.)).child(waiting));
            }
        }
        if let Some(setup) = &self.setup {
            let setup = div().flex_1().min_h_0().child(setup.clone());
            return page.flex_col().bg(style.colors.pane).child(Toolbar::new(ASSISTANT.name).bare()).child(setup);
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

        let working = self.open.as_ref().and_then(|open| open.read(cx).id);

        // Before anything was said the field is in the middle. It glides down with the first words.
        let is_new = self.open.is_none();
        let rise = transition("rise", if is_new { 1.0_f32 } else { 0. }, smooth(), window, cx);
        let calm = transition("calm", if is_new { 1.0_f32 } else { 0. }, quick(), window, cx);
        let mut toolbar = Toolbar::new(title.unwrap_or_default()).bare();
        if self.only.is_none() {
            let list = if self.shows_list { "Hide the list" } else { "Show the list" };
            let toggle = Button::icon_only("list", Icon::Panel, list).on_click(cx.listener(|this, _, _, cx| {
                this.shows_list = !this.shows_list;
                cx.notify();
            }));
            toolbar = toolbar.lead(div().ml(px(-8.)).occlude().child(toggle));
        }
        if self.shows_list {
            toolbar = toolbar.inner();
        }
        if let Some(models) = self.model_menu(cx) {
            toolbar = toolbar.right(models);
        }
        if let Some(id) = working.filter(|_| self.only.is_none()) {
            toolbar = toolbar.right(
                Button::icon_only("apart", Icon::Apart, "Open in its own window")
                    .on_click(cx.listener(move |this, _, _, cx| this.open_apart(id, cx))),
            );
        }
        let middle = match &self.open {
            Some(_) => div().size_full().children(self.timeline.clone()).into_any_element(),
            None => self.greeting(cx).into_any_element(),
        };
        let talk = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .when(calm > 0., |this| this.child(div().absolute().inset_0().opacity(calm).children(horizon(cx))))
            .child(toolbar)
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
        let list = self.only.is_none().then(|| self.list(window, cx));
        let toolbar_of_mind = Toolbar::new("Behind the scenes");
        let main = match &self.mind {
            Some(mind) => div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .child(if self.shows_list { toolbar_of_mind.inner() } else { toolbar_of_mind })
                .child(div().flex_1().min_h_0().child(mind.clone())),
            None => talk,
        };
        page.bg(style.colors.pane).children(list).child(main)
    }
}

/// The key of the window that shows only this conversation.
pub(crate) fn window_of(conversation: Uuid) -> SharedString {
    format!("{}:{conversation}", ASSISTANT.id).into()
}

/// One conversation, for a window or a tab.
pub fn thing(conversation: &str, cx: &mut App) -> Option<Thing> {
    let id = conversation.parse().ok()?;
    let title = Assistant::listening(cx).read(cx).title_of(id);
    Some(thing_of(id, title.unwrap_or_default()))
}

pub(crate) fn thing_of(conversation: Uuid, title: SharedString) -> Thing {
    let title = if title.is_empty() { ASSISTANT.name.into() } else { title };
    Thing::new(window_of(conversation), title, ASSISTANT.icon, (680., 760.), move |window, cx| {
        Assistant::shown(Some(conversation), window, cx)
    })
}
