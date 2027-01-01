//! The helpers of a chat: what each of them does and did, and their own chats, where people can write to them.
//!
//! While one of them works, they stand in short above the field where people write. All there is about them opens beside
//! the chat, and the page "In progress" has the same for everything that the assistant does right now.

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

use gpui_kit::component::Selectable;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, EventEmitter, Pixels, Role, SharedString, Window, canvas, div, px, relative,
};
use hub_app::{
    Loaded, show as show_thing,
    words::{dollars, many},
};
use hub_client::protocol::ai::{
    ConversationKind, ConversationState,
    team::{Member, Team},
};
use hub_ui::{
    ActiveStyle, Beside, Button, Icon, Notice, PAGE_EDGE, Reachable, Scrolls, StyledText, Tone, empty_page, high,
    smooth,
};
use hub_views::{conversation::acts, models::with_effort, team};
use uuid::Uuid;

use crate::{
    assistant::{Assistant, Trouble},
    composer::WIDEST as FIELD,
    crew::{About, Crew, helps},
    hands,
    lanes::{Choose, Kind, Lanes, legend, sign},
    page::{self, LEAST, Page, Place, thing_of},
};

pub const NAME: &str = "Helpers";
/// The page with everything that goes on.
pub const EVERYTHING: &str = "In progress";
pub const ICON: Icon = Icon::Named("lanes");

/// More than this many lines scroll.
const MOST: usize = 4;
const LINE: f32 = 34.;
const HEAD: f32 = 48.;

/// How wide it can be beside a chat.
const NARROWEST: f32 = 400.;
const WIDEST: f32 = 760.;
/// The same for a chat beside everything that goes on, and what the lanes need there.
const CHAT: (f32, f32) = (400., 640.);
const LANES: f32 = 480.;
/// Wider lanes are of no use to anybody.
const LANES_WIDEST: f32 = 1180.;

/// How wide they are beside a chat, which keeps what it needs.
fn beside_chat(room: Pixels) -> f32 {
    (room.as_f32() - LEAST).clamp(NARROWEST, WIDEST)
}

/// What a page knows about them.
#[derive(Default)]
pub(crate) struct Helpers {
    /// Of the chat that is open.
    crew: Option<Entity<Crew>>,
    /// Beside the chat, as long as there is something of it to see.
    beside: Option<Entity<Together>>,
    everything: Option<Entity<Together>>,
    /// The chats where the person has them open.
    shown: HashSet<Uuid>,
    /// One of them to look at, and the place there.
    wanted: Option<(Uuid, Option<Uuid>)>,
    is_folded: bool,
    /// How wide they are above the field, which also depends on what is beside the chat.
    width: Pixels,
}

/// What somebody did there that is for the page around it.
pub(crate) enum Told {
    Close,
    /// The chat beside it, at this place if there is one.
    Chat(Option<Uuid>),
}

/// Everybody who works on something together on one line of time, with the chat of the one who was chosen.
pub(crate) struct Together {
    crew: Entity<Crew>,
    /// How wide it is.
    room: Pixels,
    chosen: Option<Uuid>,
    /// The chats that were opened here, so that going back to one is instant.
    pages: HashMap<Uuid, Entity<Page>>,
    /// The place to show there with the next picture.
    wanted: Option<Uuid>,
    /// Somebody wants to write there.
    writes: bool,
    shows_earlier: bool,
    trouble: Option<SharedString>,
}

impl EventEmitter<Told> for Together {}

/// Only what belongs to the latest question. In a long chat there was mostly other work before.
fn latest(team: &Team) -> Team {
    team::latest(team).map_or_else(|| team.clone(), |begins| team::since(team, begins))
}

/// How many of those who help work, how long that took and what it cost.
fn summary(team: &Team) -> String {
    let helpers = || team.members.iter().skip(1);
    let is = |state| helpers().filter(|member| member.is.conversation.state == state).count();
    let (all, busy, waiting) = (helpers().count(), is(ConversationState::Working), is(ConversationState::Waiting));
    let spent: f64 = helpers().map(|member| member.is.dollars).sum();
    let count = match busy {
        0 => many(all, "helper", "helpers"),
        busy => format!("{busy} of {all} working"),
    };
    let waiting = (waiting > 0).then(|| format!("{waiting} waiting for you"));
    let cost = (spent > 0.).then(|| dollars(spent));
    [Some(count), waiting, cost].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

impl Together {
    fn new(crew: Entity<Crew>, cx: &mut Context<Self>) -> Self {
        cx.observe(&crew, |_, _, cx| cx.notify()).detach();
        // On the page of a chat, the chat itself says it.
        if crew.read(cx).about == About::Everything {
            let assistant = Assistant::listening(cx);
            cx.subscribe(&assistant, |this, _, Trouble(words), cx| {
                this.trouble = Some(words.clone());
                cx.notify();
            })
            .detach();
        }
        Self {
            crew,
            room: px(0.),
            chosen: None,
            pages: HashMap::new(),
            wanted: None,
            writes: false,
            shows_earlier: false,
            trouble: None,
        }
    }

    fn about(&self, cx: &App) -> About {
        self.crew.read(cx).about
    }

    fn fit(&mut self, room: Pixels, cx: &mut Context<Self>) {
        if self.room != room {
            self.room = room;
            cx.notify();
        }
    }

    /// Shows the chat of this one, at the place with this entry if there is one.
    fn choose(&mut self, id: Uuid, entry: Option<Uuid>, cx: &mut Context<Self>) {
        if self.about(cx) == About::Chat(id) {
            return cx.emit(Told::Chat(entry));
        }
        (self.chosen, self.wanted, self.writes) = (Some(id), entry, true);
        self.trouble = None;
        cx.notify();
    }

    fn chooses(cx: &mut Context<Self>) -> Choose {
        let this = cx.weak_entity();
        Rc::new(move |id, entry, _, cx| {
            let _ = this.update(cx, |this, cx| this.choose(id, entry, cx));
        })
    }

    /// The one whose chat is in view. Somebody who hasn't chosen anyone sees the one that most likely matters, and
    /// stays with them.
    fn member(&mut self, cx: &App) -> Option<Member> {
        let crew = self.crew.read(cx);
        if let Some(known) = self.chosen.and_then(|id| crew.member(id)) {
            return Some(known.clone());
        }
        let is_chat = matches!(crew.about, About::Chat(_));
        let foremost = crew.team().filter(|_| is_chat).and_then(|team| team::foremost(&latest(team)))?;
        // A helper that has just begun can be chosen before the hub has said anything about it.
        self.chosen.get_or_insert(foremost);
        crew.member(foremost).cloned()
    }

    fn lanes(&self, teams: &[Team], chosen: Option<Uuid>, room: Pixels, cx: &mut Context<Self>) -> Div {
        let crew = self.crew.read(cx);
        let here = match crew.about {
            About::Chat(chat) => Some(chat),
            About::Everything => None,
        };
        let now = crew.now();
        let c = &cx.style().colors;
        let ground = if here.is_some() { c.window } else { c.pane };
        let choose = Self::chooses(cx);
        let lanes = Lanes { teams, now, room, kind: Kind::Whole, chosen, here, ground, choose, stop: None };
        let (lanes, pace) = lanes.draw(cx);
        self.crew.update(cx, |crew, _| crew.keep_pace(pace));
        lanes
    }

    /// The chat of one of them, with who it is above it.
    fn chat(&mut self, member: &Member, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let id = member.is.conversation.id;
        let page =
            self.pages.entry(id).or_insert_with(|| cx.new(|cx| Page::new(Place::Beside(id), window, cx))).clone();
        for (other, page) in &self.pages {
            page.update(cx, |page, cx| page.set_hidden(*other != id, cx));
        }
        if self.chosen == Some(id) {
            if let Some(entry) = self.wanted.take() {
                page.update(cx, |page, cx| page.show_place(id, entry, cx));
            }
            if std::mem::take(&mut self.writes) {
                page.update(cx, |page, cx| page.write(window, cx));
            }
        }
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(self.chat_head(member, cx))
            .child(div().flex_1().min_h_0().child(page))
    }

    fn chat_head(&self, member: &Member, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let c = &style.colors;
        let chat = &member.is.conversation;
        let id = chat.id;
        let is_everything = self.about(cx) == About::Everything;
        let title: SharedString = match chat.title.trim() {
            "" => "New chat".into(),
            title => SharedString::new(title),
        };
        let took = acts::time(self.crew.read(cx).worked(member) / 1000 * 1000);
        let place = chat.computer.as_ref().map_or("Hub".into(), |computer| hands::name_of(computer, cx).to_string());
        let model = member.is.by.as_ref().map(|by| with_effort(&by.name, member.is.effort));
        let cost = (member.is.dollars > 0.).then(|| dollars(member.is.dollars));
        let facts: Vec<String> = [Some(place), model, Some(took), cost].into_iter().flatten().collect();
        let stop = member.is.is_busy().then(|| {
            let crew = self.crew.clone();
            Button::icon_only("stop-it", Icon::Named("stop"), "Stop")
                .on_click(move |_, _, cx| crew.update(cx, |crew, cx| crew.stop(id, cx)))
        });
        let opens = title.clone();
        let elsewhere = match is_everything {
            true => Button::icon_only("open-chat", Icon::Comment, "Open chat").on_click(move |_, _, cx| {
                // The page that shows it is the one with this button.
                cx.defer(move |cx| page::show(id, cx));
            }),
            false => Button::icon_only("apart", Icon::Apart, "Open in new window")
                .on_click(move |_, _, cx| show_thing(thing_of(id, opens.clone()), cx)),
        };
        let close = is_everything.then(|| {
            Button::icon_only("close-chat", Icon::Close, "Close").on_click(cx.listener(|this, _, _, cx| {
                this.chosen = None;
                cx.notify();
            }))
        });
        let words =
            div().flex_1().min_w_0().flex().flex_col().child(div().truncate().text_strong(&style).child(title)).child(
                div()
                    .truncate()
                    .text_caption(&style)
                    .text_color(c.text_secondary)
                    .child(SharedString::from(facts.join(" · "))),
            );
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .min_h(high(HEAD + 4.))
            .pl(px(20.))
            .pr(px(8.))
            .border_b_1()
            .border_color(c.divider)
            .child(div().flex_none().w(px(16.)).mr(px(8.)).child(sign(member, px(16.), cx)))
            .child(words)
            .children(stop)
            .child(elsewhere)
            .children(close)
    }

    /// The helpers of one chat, beside it.
    fn of_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let member = self.member(cx);
        let team = self.crew.read(cx).team().cloned();
        let style = cx.style();
        let c = &style.colors;
        let words = team.as_ref().map(summary).unwrap_or_default();
        let head = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(high(HEAD))
            .pl(px(20.))
            .pr(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap(px(8.))
                    .child(div().flex_none().text_strong(&style).child(NAME))
                    .child(div().min_w_0().truncate().text_caption(&style).text_color(c.text_secondary).child(words)),
            )
            .child(
                Button::icon_only("close", Icon::Close, "Close")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Told::Close))),
            );
        let whole =
            div().size_full().flex().flex_col().occlude().bg(c.window).border_l_1().border_color(c.divider).child(head);
        let Some(team) = team else {
            let words = "When the assistant splits up a job, its helpers show up here.";
            let is_known = self.crew.read(cx).teams().ready().is_some();
            return whole.children(is_known.then(|| empty_page(ICON, "No helpers", words, cx)));
        };
        let has_earlier = team::latest(&team).is_some();
        let shown = if self.shows_earlier { team } else { latest(&team) };
        let earlier = has_earlier.then(|| {
            let words = if self.shows_earlier { "Hide earlier work" } else { "Show earlier work" };
            let button = Button::new("earlier", words).kind(hub_ui::Kind::Subtle).small();
            button.on_click(cx.listener(|this, _, _, cx| {
                this.shows_earlier = !this.shows_earlier;
                cx.notify();
            }))
        });
        let teams = [shown];
        let around = px(10.);
        let shown = member.as_ref().map(|member| member.is.conversation.id);
        let lanes = self.lanes(&teams, shown, self.room - around * 2., cx);
        let below = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .px(px(20.))
            .pt(px(6.))
            .pb(px(10.))
            .child(legend(&teams, cx).flex_1())
            .children(earlier);
        let lanes = div().id("lanes").flex_1().min_h_0().scrolls().px(around).child(lanes);
        whole
            .child(div().flex().flex_col().flex_none().max_h(relative(0.5)).child(lanes).child(below))
            .child(div().flex_none().h(px(1.)).bg(c.divider))
            .children(member.map(|member| div().flex_1().min_h_0().child(self.chat(&member, window, cx))))
    }

    /// Everything that goes on, with the chat of the one that somebody has chosen beside it.
    fn of_everything(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let member = self.member(cx);
        let usual = (self.room.as_f32() * 0.42).clamp(CHAT.0, CHAT.1);
        let beside = Beside::new("chat-in-progress", member.is_some(), usual, LANES, self.room, window, cx);
        let around = PAGE_EDGE.as_f32();
        let room = px((self.room.as_f32() - beside.takes() - around * 2.).clamp(LANES / 2., LANES_WIDEST));
        let crew = self.crew.clone();
        let main = match crew.read(cx).teams() {
            Loaded::Ready(teams) => {
                let (busy, done): (Vec<Team>, Vec<Team>) = teams.iter().map(latest).partition(team::is_busy);
                self.lists(&busy, &done, room, cx).into_any_element()
            }
            other => other.show(cx, |_| div().into_any_element()),
        };
        let trouble = self.trouble.clone().map(|words| {
            div().w_full().pb(px(16.)).child(Notice::new(Tone::Critical, "Something went wrong").text(words))
        });
        let main = div()
            .id("everything")
            .size_full()
            .scrolls()
            .px(PAGE_EDGE)
            .pt(px(8.))
            .pb(px(48.))
            .child(smooth("trouble").children(trouble))
            .child(main);
        let c = cx.style().colors.clone();
        let chat = member.map(|member| {
            let chat = self.chat(&member, window, cx);
            div().size_full().occlude().bg(c.window).border_l_1().border_color(c.divider).child(chat)
        });
        beside.lay(main, chat)
    }

    /// What goes on, and under it what has just ended. Each has its own line of time, so that the first one is as wide as
    /// it can be.
    fn lists(&self, busy: &[Team], done: &[Team], room: Pixels, cx: &mut Context<Self>) -> Div {
        if busy.is_empty() && done.is_empty() {
            let words = "When the assistant is working, you can watch it and its helpers here.";
            return empty_page(ICON, "Nothing in progress", words, cx);
        }
        let style = cx.style();
        let quiet = style.colors.text_secondary;
        let heading = |words: &'static str| div().px(px(10.)).pb(px(4.)).text_strong(&style).child(words);
        let nothing = busy
            .is_empty()
            .then(|| div().px(px(10.)).pb(px(20.)).text_note(&style).text_color(quiet).child("Nothing in progress"));
        let busy = (!busy.is_empty()).then(|| {
            let legend = legend(busy, cx).px(px(10.)).pt(px(12.));
            div().pb(px(28.)).child(self.lanes(busy, self.chosen, room, cx)).child(legend)
        });
        let done = (!done.is_empty())
            .then(|| div().child(heading("Finished in the last hour")).child(self.lanes(done, self.chosen, room, cx)));
        div().w(room).flex().flex_col().children(nothing).children(busy).children(done)
    }
}

impl Render for Together {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.about(cx) {
            About::Chat(_) => self.of_chat(window, cx),
            About::Everything => self.of_everything(window, cx),
        }
    }
}

impl Page {
    /// Those of the chat that is open. A helper has none, and beside another chat that one has them.
    fn crew(&mut self, cx: &mut Context<Self>) -> Option<Entity<Crew>> {
        let chat = self.open_id().filter(|_| matches!(self.place, Place::Window | Place::Alone(_)))?;
        if self.assistant.read(cx).conversation(chat).is_some_and(|chat| chat.kind == ConversationKind::Helper) {
            return None;
        }
        if let Some(crew) = self.helpers.crew.as_ref().filter(|crew| crew.read(cx).about == About::Chat(chat)) {
            return Some(crew.clone());
        }
        let crew = cx.new(|cx| Crew::new(About::Chat(chat), cx));
        cx.observe(&crew, |_, _, cx| cx.notify()).detach();
        self.helpers.crew = Some(crew.clone());
        Some(crew)
    }

    pub(crate) fn shows_helpers(&self) -> bool {
        self.open_id().is_some_and(|chat| self.helpers.shown.contains(&chat))
    }

    pub(crate) fn has_helpers(&self, chat: Uuid, cx: &App) -> bool {
        self.assistant.read(cx).conversations().iter().any(|one| helps(one, chat))
    }

    /// Opens them beside the chat that is in view, with this one of them if there is one.
    pub(crate) fn show_helpers(&mut self, helper: Option<(Uuid, Option<Uuid>)>, cx: &mut Context<Self>) {
        let Some(chat) = self.open_id() else { return };
        self.helpers.shown.insert(chat);
        self.helpers.wanted = helper;
        cx.notify();
    }

    pub(crate) fn hide_helpers(&mut self, cx: &mut Context<Self>) {
        if let Some(chat) = self.open_id() {
            self.helpers.shown.remove(&chat);
            cx.notify();
        }
    }

    pub(crate) fn helpers_button(&mut self, cx: &mut Context<Self>) -> Option<Button> {
        let is_shown = self.shows_helpers();
        let has_some = self.crew(cx)?.read(cx).team().is_some();
        let name = if is_shown { "Hide helpers" } else { "Show helpers" };
        (has_some || is_shown).then(|| {
            Button::icon_only("helpers", ICON, name).selected(is_shown).on_click(cx.listener(
                move |this, _, window, cx| {
                    if is_shown {
                        this.hide_helpers(cx);
                        return this.write(window, cx);
                    }
                    this.show_helpers(None, cx);
                },
            ))
        })
    }

    /// Puts them beside the chat.
    pub(crate) fn with_helpers(
        &mut self,
        talk: AnyElement,
        room: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let crew = self.crew(cx).filter(|_| self.shows_helpers());
        let usual = beside_chat(room);
        let beside = Beside::new("helpers", crew.is_some(), usual, LEAST, room, window, cx);
        if let Some(crew) = crew {
            let known = self.helpers.beside.clone().filter(|known| known.read(cx).crew == crew);
            let pane = known.unwrap_or_else(|| {
                let pane = cx.new(|cx| Together::new(crew, cx));
                cx.subscribe_in(&pane, window, Self::hear_from_helpers).detach();
                pane
            });
            let width = if beside.is_alone() { room } else { px(usual) };
            let wanted = self.helpers.wanted.take();
            pane.update(cx, |pane, cx| {
                pane.fit(width, cx);
                if let Some((helper, entry)) = wanted {
                    pane.choose(helper, entry, cx);
                }
            });
            self.helpers.beside = Some(pane);
        } else if !beside.is_there() {
            self.helpers.beside = None;
        }
        beside.lay(talk, self.helpers.beside.clone())
    }

    fn hear_from_helpers(&mut self, _: &Entity<Together>, told: &Told, window: &mut Window, cx: &mut Context<Self>) {
        if let (Told::Chat(Some(entry)), Some(chat)) = (told, self.open_id()) {
            self.show_place(chat, *entry, cx);
        }
        // Without room for both of them, the chat is behind it.
        let room = self.room(window, cx);
        if matches!(told, Told::Close) || room < px(beside_chat(room) + LEAST) {
            self.hide_helpers(cx);
        }
        self.write(window, cx);
    }

    /// Everything that the assistant does right now, as a page of its own.
    pub(crate) fn everything(&mut self, room: Pixels, cx: &mut Context<Self>) -> Entity<Together> {
        let make = |cx: &mut Context<Self>| {
            let crew = cx.new(|cx| Crew::new(About::Everything, cx));
            cx.new(|cx| Together::new(crew, cx))
        };
        let everything = self.helpers.everything.get_or_insert_with(|| make(cx)).clone();
        everything.update(cx, |everything, cx| everything.fit(room, cx));
        everything
    }

    /// Nobody looks at it any more, so it doesn't have to follow what goes on.
    pub(crate) fn forget_everything(&mut self) {
        self.helpers.everything = None;
    }

    /// In short above the field, for as long as one of them works and they aren't open beside the chat.
    pub(crate) fn helpers_now(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let crew = self.crew(cx).filter(|_| !self.shows_helpers())?;
        let mut team = latest(crew.read(cx).team()?);
        let is_at_work = |member: &Member| member.is.is_busy();
        if !team.members.iter().skip(1).any(is_at_work) {
            return None;
        }
        let words = summary(&team);
        // The chat itself is right above. Those that work come first, because only a few are in view.
        team.members.remove(0);
        team.members.sort_by_key(|member| !is_at_work(member));
        let count = team.members.len();
        let guess = (self.room(window, cx) - px(48.)).min(px(FIELD));
        let room = if self.helpers.width > px(0.) { self.helpers.width } else { guess };
        let this = cx.weak_entity();
        let measured = this.clone();
        let measure = canvas(
            move |bounds, _, cx| {
                let _ = measured.update(cx, |this, cx| {
                    if this.helpers.width != bounds.size.width {
                        this.helpers.width = bounds.size.width;
                        cx.notify();
                    }
                });
            },
            |_, (), _, _| {},
        );
        let choose: Choose = Rc::new(move |id, entry, _, cx| {
            let _ = this.update(cx, |this, cx| this.show_helpers(Some((id, entry)), cx));
        });
        let stops = crew.clone();
        let stop = move |id: Uuid, cx: &mut App| stops.update(cx, |crew, cx| crew.stop(id, cx));
        let lanes = Lanes {
            teams: std::slice::from_ref(&team),
            now: crew.read(cx).now(),
            room,
            kind: Kind::Strip,
            chosen: None,
            here: None,
            ground: cx.style().colors.pane,
            choose,
            stop: Some(Rc::new(stop)),
        };
        let (lanes, pace) = lanes.draw(cx);
        crew.update(cx, |crew, _| crew.keep_pace(pace));
        let head = (count > 1).then(|| self.helpers_head(words, cx));
        let is_open = count <= 1 || !self.helpers.is_folded;
        // Half of another one says that there are more.
        let most = high(LINE * MOST as f32 + LINE / 2.);
        let lanes = is_open.then(|| div().id("helpers").w_full().max_h(most).scrolls().child(lanes));
        let strip = div().w_full().max_w(px(FIELD)).mx_auto().pb(px(8.)).flex().flex_col();
        let strip = strip.relative().child(measure.absolute().inset_0());
        Some(strip.children(head).child(smooth("helper-lines").children(lanes)).into_any_element())
    }

    fn helpers_head(&self, words: String, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        let is_folded = self.helpers.is_folded;
        let more =
            Button::icon_only("show-helpers", ICON, "Show helpers").small().on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.show_helpers(None, cx);
            }));
        div()
            .id("fold-helpers")
            .role(Role::Button)
            .aria_label(NAME)
            .aria_expanded(!is_folded)
            .flex()
            .items_center()
            .gap(px(8.))
            .w_full()
            .h(high(32.))
            .px(px(14.))
            .rounded(px(12.))
            .hover(|this| this.bg(c.subtle_hover))
            .reachable(cx)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.helpers.is_folded = !is_folded;
                cx.notify();
            }))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_baseline()
                    .gap(px(8.))
                    .child(div().text_strong(&style).child(NAME))
                    .child(div().text_caption(&style).text_color(c.text_tertiary).child(SharedString::from(words))),
            )
            .child(more)
            .child(
                if is_folded { Icon::ChevronUp } else { Icon::ChevronDown }.size(px(14.)).text_color(c.text_tertiary),
            )
    }
}
