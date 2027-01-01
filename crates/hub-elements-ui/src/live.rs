//! One program that runs on the hub: what it shows, what it remembers, and what happens when somebody presses something.

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use futures::{channel::oneshot, future::BoxFuture};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyView, AnyWindowHandle, App, AsyncApp, ClipboardItem, Context, Entity, Pixels, Point, ScrollHandle, SharedString,
    Size, Task, Window, div, px,
};
use hub_app::{
    Account, Loaded, ToShare, failure, go_to_screen_called, gone, on_any_change, on_fetch_again, online, open_address,
    open_thing, say_here, share,
};
use hub_client::{
    Error, Session,
    protocol::{
        Problem, ProblemCode,
        homes::THINGS,
        screens::{Act, Agreed, Button as ButtonPart, Doing, FieldKind, Look, Part, Question, Shares, Subject, Touch},
    },
};
use hub_runner_ui::Runner;
use hub_ui::{
    ActiveStyle, Asked, Button, Icon, InView, Kind, Notice, OnGlass, PAGE_EDGE, PAGE_WIDTH, Scrolls, StyledText, Sure,
    Tone, glass, motion::Appears, open_dialog, page_column, wide,
};
use hub_words::shortened;
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::{
    design,
    draw::Draw,
    drawing::Drawing,
    form::{FormView, Place},
    links::is_safe,
    on_device::Told,
    own,
    own::Pressed,
};

type Answer = BoxFuture<'static, Result<Look, Error>>;

/// Where a program is and how to talk to it.
pub struct Program {
    /// What people and the AI call it, such as `The screen “Shopping”`.
    pub name: SharedString,
    pub room: Room,
    /// What it adds something to, if it does not show its own page.
    pub on: Option<Subject>,
    /// Which widget it shows instead.
    pub widget: Option<OnWidget>,
    /// Whether what it shows can change without anybody touching it.
    pub is_live: bool,
    /// Runs it on the hub.
    pub touch: Rc<dyn Fn(Session, Touch) -> Answer>,
    /// Says something to the AI.
    pub ask: Rc<dyn Fn(Pressed, &mut App)>,
}

/// A widget of a program.
pub struct OnWidget {
    /// Its [`Widget::id`](hub_client::protocol::screens::Widget::id).
    pub id: String,
    pub room: Size<Pixels>,
    /// Opens the page, for what needs more room than there is, such as a dialog.
    pub open: Rc<dyn Fn(&mut App)>,
}

impl OnWidget {
    /// Whether there is only room for titles.
    pub(crate) fn is_narrow(&self) -> bool {
        self.room.width < wide(200.)
    }
}

/// How much of the window it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Room {
    /// All of it.
    Page,
    /// Its place between other things, such as the words of an answer.
    Between,
    /// The same on a page of ours, see [`crate::additions`]. Nobody has come for it, so there is nothing to see until it
    /// has something to show.
    Added,
    /// A widget on the desktop, see [`ProgramWidget`](crate::ProgramWidget).
    Widget,
}

/// So many letters of what was copied are enough to know that it is the right thing.
const MOST_COPIED: usize = 60;

/// How long everything on a widget stays where it is after somebody has ticked something. They may want to tick the next
/// one as well, or take it back.
const STAYS: Duration = Duration::from_millis(2600);

pub struct Live {
    program: Program,
    look: Loaded<Look>,
    state: Map<String, Value>,
    /// Answers can overtake each other. These say which one was asked for last and which one is shown.
    asked: u64,
    shown: u64,
    scroll: ScrollHandle,
    /// What it remembered when the hub made what is shown now.
    seen: Map<String, Value>,
    /// How far down people were in what they have left, such as a list of lists. Back there, they go on where they were.
    left: HashMap<String, Point<Pixels>>,
    pub(crate) forms: HashMap<String, Entity<FormView>>,
    searches: HashMap<String, Entity<InputState>>,
    /// Things of the home that other crates draw, by where they are.
    own: HashMap<String, (Part, Option<AnyView>)>,
    pub(crate) drawings: HashMap<String, (String, Entity<Drawing>)>,
    /// How the designs in it look right now, by where they are.
    pub(crate) designs: HashMap<String, design::State>,
    /// Programs that run on this device, by their names, and in which round each was drawn last.
    pub(crate) runners: HashMap<String, (Entity<Runner>, u64)>,
    /// Counts how often this was drawn, to forget what is not there any more.
    pub(crate) round: u64,
    /// What doesn't work in those programs, for the AI.
    pub(crate) problems: Vec<String>,
    /// Somebody moves a slider. The hub is asked again once it has answered.
    slides: bool,
    /// How many looks are on their way that follow what somebody has just picked or written.
    follows: usize,
    /// A button that was pressed before what it does could follow that. It is pressed once it does.
    held: Option<String>,
    /// What somebody said after it, when the conversation went on.
    answer: Option<SharedString>,
    /// What it shows did not come from the hub just now.
    is_picture: bool,
    /// Boxes that were ticked a moment ago. They look ticked before the hub has said so.
    pub(crate) ticked: HashMap<String, bool>,
    /// Set while nothing may move, see [`STAYS`].
    stays: Option<Task<()>>,
    /// What there is to see after that.
    waits: Option<Look>,
    /// The rows that are to be seen on a widget.
    rows: HashSet<String>,
    /// Those that were when somebody added one, and the ones that came since then.
    before: Option<HashSet<String>>,
    came: HashMap<String, InView>,
    said: Option<Said>,
    /// What is wrong with the program, for the AI that repairs it.
    broken: Option<String>,
    /// Whether people read what is wrong.
    shows_problem: bool,
    /// Counts what was said, so that a new one stays for its full time.
    sayings: usize,
}

struct Said {
    words: SharedString,
    tone: Tone,
}

/// What came of doing something: what the program says about it, or why it was not done.
pub(crate) type Outcome = Result<Option<SharedString>, Trouble>;

pub(crate) struct Trouble {
    pub words: SharedString,
    tone: Tone,
    /// They have said no themselves, so nobody has to tell them.
    is_known: bool,
}

impl Trouble {
    fn new(words: impl Into<SharedString>, tone: Tone) -> Self {
        Self { words: words.into(), tone, is_known: false }
    }

    pub fn of(error: &Error, cx: &mut App) -> Self {
        Self::new(failure(error, cx), Tone::Critical)
    }

    pub fn canceled() -> Self {
        Self { is_known: true, ..Self::new("Canceled", Tone::Caution) }
    }

    /// The words, if there is something that they don't know.
    pub fn is_news(&self) -> Option<SharedString> {
        (!self.is_known).then(|| self.words.clone())
    }
}

/// Something to press, and all that belongs to one press on it.
#[derive(Default)]
pub(crate) struct Press<'a> {
    /// What stands on it.
    pub label: Option<SharedString>,
    /// The way back.
    pub undo: Option<&'a Act>,
    /// They go to the action on top of what the program said to pass on.
    pub values: Map<String, Value>,
    /// Who wants to know what came of it.
    pub told: Told,
    /// A program did it by itself. Then nobody expects a question.
    pub is_by_itself: bool,
}

/// What an action goes with on its way to the hub.
#[derive(Clone)]
struct Going {
    undo: Option<Doing>,
    /// The element that they don't want to be asked about again.
    always: Option<Uuid>,
    told: Told,
    asks_in: Option<AnyWindowHandle>,
}

/// What a program hears that did something by itself.
pub(crate) const ONLY_BY_HAND: &str = "This only works right after a click or a key press";

/// It can be undone, but not without a question.
fn no_way_back() -> Error {
    let title = "This needs your permission, so undo it on the page".into();
    Error::Refused(Problem { status: 409, code: ProblemCode::Refused, title })
}

/// Asks them what the hub wants to know, and waits for the answer. Nothing if they don't want it.
async fn agrees(question: Question, window: AnyWindowHandle, cx: &mut AsyncApp) -> Option<Agreed> {
    let Question { mark, title, what, yes, can_always } = question;
    let (sender, answer) = oneshot::channel();
    // It is dropped with the question, so nobody waits for an answer that never comes.
    let sender = Cell::new(Some(sender));
    let says = move |always: bool, _: &mut App| {
        if let Some(sender) = sender.take() {
            let _ = sender.send(always);
        }
    };
    let asked = window.update(cx, |_, window, cx| match can_always {
        true => Sure::ask_until_told(title, what, yes, says, window, cx),
        false => Sure::ask(title, what, yes, "Cancel", move |cx| says(false, cx), window, cx),
    });
    asked.ok()?;
    answer.await.ok().map(|always| Agreed { mark, always })
}

/// The hub does not have it, or has it but not for this person.
fn is_out_of_reach(error: &Error) -> bool {
    matches!(error, Error::Refused(problem) if matches!(problem.code, ProblemCode::NotFound | ProblemCode::NotAllowed))
}

impl Live {
    pub fn new(program: Program, cx: &mut Context<Self>) -> Self {
        if program.is_live {
            // It can show anything, so anything can change it. Asking again takes the hub a few milliseconds.
            on_any_change(cx, |this: &mut Self, cx| this.look_again(cx));
        } else {
            on_fetch_again(cx, |this: &mut Self, cx| {
                if this.look.ready().is_none() {
                    this.look_again(cx).detach();
                }
            });
        }
        let mut this = Self {
            program,
            look: Loaded::Loading,
            state: Map::new(),
            asked: 0,
            shown: 0,
            scroll: ScrollHandle::new(),
            seen: Map::new(),
            left: HashMap::new(),
            forms: HashMap::new(),
            searches: HashMap::new(),
            own: HashMap::new(),
            drawings: HashMap::new(),
            designs: HashMap::new(),
            runners: HashMap::new(),
            round: 0,
            problems: Vec::new(),
            slides: false,
            follows: 0,
            held: None,
            answer: None,
            is_picture: false,
            ticked: HashMap::new(),
            stays: None,
            waits: None,
            rows: HashSet::new(),
            before: None,
            came: HashMap::new(),
            said: None,
            broken: None,
            shows_problem: false,
            sayings: 0,
        };
        this.look_again(cx).detach();
        this
    }

    /// Shows this until the hub says what it is like now. It stays if the hub does not let this person have more, for
    /// example because it is a hub of somebody else.
    pub fn from_picture(program: Program, look: Look, cx: &mut Context<Self>) -> Self {
        let mut this = Self::new(program, cx);
        this.look = Loaded::Ready(look);
        this.is_picture = true;
        this
    }

    pub fn rename(&mut self, name: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.program.name = name.into();
        cx.notify();
    }

    /// The conversation went on with these words, so this is not what anybody is asked right now. It is for the one who
    /// draws the conversation, just before drawing this.
    pub fn answered_with(&mut self, words: Option<SharedString>) {
        self.answer = words;
    }

    pub(crate) fn answer(&self) -> Option<&SharedString> {
        self.answer.as_ref()
    }

    /// Whether its program doesn't work. That can pass, because the hub takes such a program back.
    pub fn is_broken(&self) -> bool {
        self.broken.is_some()
    }

    /// Whether there is nothing to see of it.
    pub fn is_empty(&self) -> bool {
        self.said.is_none() && self.look.ready().is_none_or(|look| look.parts.is_empty())
    }

    pub(crate) fn room(&self) -> Room {
        self.program.room
    }

    /// Asks the hub what the screen looks like now.
    fn look_again(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let resumes = self.shown == 0 && self.state.is_empty();
        self.fetch_look(Touch { resumes, ..Touch::default() }, cx)
    }

    /// Shows it with what somebody has just picked or set.
    fn look_with_this(&mut self, cx: &mut Context<Self>) -> Task<()> {
        self.follows += 1;
        let look = self.fetch_look(Touch { picks: true, ..Touch::default() }, cx);
        cx.spawn(async move |this, cx| {
            look.await;
            let _ = this.update(cx, |this, cx| {
                this.follows -= 1;
                if this.follows > 0 || this.held.is_none() {
                    return;
                }
                cx.notify();
                // What it would do is not what they see.
                if this.seen != this.state {
                    this.held = None;
                    this.say("Couldn't apply your changes".into(), Tone::Critical, cx);
                }
            });
        })
    }

    fn fetch_look(&mut self, touch: Touch, cx: &mut Context<Self>) -> Task<()> {
        let answer = self.fetch(touch, None, cx);
        // Nobody has asked for anything there. What it showed before stays to be seen.
        if self.program.room == Room::Widget {
            return cx.spawn(async move |_, _| drop(answer.await));
        }
        cx.spawn(async move |this, cx| {
            let said = match answer.await {
                Ok(None) => return,
                Ok(Some(words)) => (words, Tone::Success),
                Err(trouble) => (trouble.words, trouble.tone),
            };
            let _ = this.update(cx, |this, cx| this.say(said.0, said.1, cx));
        })
    }

    /// Does something and shows what the screen looks like after it.
    pub(crate) fn run(&mut self, doing: Doing, window: &Window, cx: &mut Context<Self>) -> Task<Outcome> {
        self.go_on();
        self.fetch(Touch { act: Some(doing), ..Touch::default() }, Some(window.window_handle()), cx)
    }

    /// Whether somebody has to say yes to this first.
    pub(crate) fn asks(&self, shares: &Shares) -> bool {
        !self.look.ready().is_some_and(|look| look.may_share.contains(&shares.element))
    }

    pub(crate) fn send(&self, touch: Touch, cx: &App) -> Task<Result<Look, Error>> {
        let widget = self.program.widget.as_ref().map(|widget| widget.id.clone());
        let touch = Touch { on: self.program.on.clone(), widget, ..touch };
        online(cx, (self.program.touch)(Account::session(cx), touch))
    }

    /// Sends what is remembered with it, and says which answer is the one to this.
    fn send_on(&mut self, touch: Touch, cx: &App) -> (u64, Task<Result<Look, Error>>) {
        self.asked += 1;
        (self.asked, self.send(Touch { state: self.state.clone(), ..touch }, cx))
    }

    /// If somebody has to say yes first, they are asked in this window, and nothing has happened before they do.
    fn fetch(&mut self, touch: Touch, asks_in: Option<AnyWindowHandle>, cx: &mut Context<Self>) -> Task<Outcome> {
        let (acts, resumes) = (touch.act.is_some(), touch.resumes);
        let (mut asked, mut answer) = self.send_on(touch.clone(), cx);
        cx.spawn(async move |this, cx| {
            loop {
                let answered = answer.await;
                if let Err(error) = &answered {
                    tracing::debug!(%error, "a program cannot be shown");
                }
                let question = answered.as_ref().ok().and_then(|look| look.asks.clone());
                let Some(question) = question else {
                    let taken = this.update(cx, |this, cx| {
                        if let Ok(look) = &answered
                            && resumes
                            && this.state.is_empty()
                        {
                            this.state = look.state.clone();
                        }
                        this.take(asked, acts, answered, cx)
                    });
                    return taken.unwrap_or(Ok(None));
                };
                // A widget has no room for a question. It is asked on the page, where they press it again.
                let has_no_room = this.update(cx, |this, cx| {
                    let open = this.program.widget.as_ref().map(|widget| widget.open.clone());
                    open.is_some_and(|open| {
                        this.go_on();
                        this.ticked.clear();
                        cx.notify();
                        cx.defer(move |cx| open(cx));
                        true
                    })
                });
                if has_no_room.unwrap_or(true) {
                    return Err(Trouble::canceled());
                }
                let agreed = match asks_in {
                    Some(window) => agrees(question, window, cx).await,
                    None => return Err(Trouble::new(ONLY_BY_HAND, Tone::Caution)),
                };
                let again = this.update(cx, |this, cx| {
                    if agreed.is_none() {
                        this.ticked.clear();
                        cx.notify();
                    }
                    agreed.map(|agreed| this.send_on(Touch { agreed: Some(agreed), ..touch.clone() }, cx))
                });
                let Ok(Some(again)) = again else { return Err(Trouble::canceled()) };
                (asked, answer) = again;
            }
        })
    }

    /// Shows what the hub said, unless it has said something newer.
    fn take(&mut self, asked: u64, acts: bool, answer: Result<Look, Error>, cx: &mut Context<Self>) -> Outcome {
        cx.notify();
        let error = match answer {
            Ok(mut look) => {
                self.broken = None;
                let said = look.say.take();
                if acts {
                    self.state = std::mem::take(&mut look.state);
                }
                if asked > self.shown {
                    self.shown = asked;
                    self.is_picture = false;
                    self.show(look);
                }
                return Ok(said.map(SharedString::from));
            }
            Err(error) => error,
        };
        self.go_on();
        self.ticked.clear();
        let trouble = match error {
            Error::Refused(problem) if problem.code == ProblemCode::BadRequest => {
                if self.program.room == Room::Added {
                    Trouble::new("Couldn't save the change", Tone::Critical)
                } else {
                    // The screen says so itself, and offers to have it fixed.
                    self.broken = Some(problem.title);
                    Trouble::new("This page has an error", Tone::Critical)
                }
            }
            error if self.is_picture && is_out_of_reach(&error) => {
                Trouble::new("This is an old version and is read-only.", Tone::Caution)
            }
            error => {
                let words = failure(&error, cx);
                if acts || self.look.ready().is_some() {
                    return Err(Trouble::new(words, Tone::Critical));
                }
                self.look = Loaded::Failed(words);
                return Ok(None);
            }
        };
        if acts { Err(trouble) } else { Ok(None) }
    }

    fn show(&mut self, look: Look) {
        if self.stays.is_some() {
            self.waits = Some(look);
            return;
        }
        // Only when nothing newer is on its way, or a box would jump back for a moment.
        if self.asked == self.shown {
            self.ticked.clear();
        }
        // What begins in another way is another page, and people read a page from the top.
        let before = self.look.ready().map(|look| look.parts.first());
        if before.is_some_and(|before| before != look.parts.first()) && self.seen != self.state {
            self.left.insert(place(&self.seen), self.scroll.offset());
            self.scroll.set_offset(self.left.remove(&place(&self.state)).unwrap_or_default());
        }
        self.seen = self.state.clone();
        self.look = Loaded::Ready(look);
    }

    /// Nothing moves for a moment.
    fn stay(&mut self, cx: &mut Context<Self>) {
        self.stays = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(STAYS).await;
            let _ = this.update(cx, |this, cx| {
                this.go_on();
                cx.notify();
            });
        }));
    }

    fn go_on(&mut self) {
        if self.stays.take().is_some()
            && let Some(look) = self.waits.take()
        {
            self.show(look);
        }
    }

    /// What it remembers now, such as which list somebody looks at.
    pub fn state(&self) -> &Map<String, Value> {
        &self.state
    }

    /// The page opens with this in mind, such as which list somebody wants to see.
    pub fn go_to(&mut self, state: Map<String, Value>, cx: &mut Context<Self>) {
        self.state = state;
        self.look_again(cx).detach();
        cx.notify();
    }

    pub fn say(&mut self, words: SharedString, tone: Tone, cx: &mut Context<Self>) {
        if self.program.room == Room::Widget {
            return say_here(words, cx);
        }
        self.sayings += 1;
        self.said = Some(Said { words, tone });
        let saying = self.sayings;
        let stay = Duration::from_millis(if tone == Tone::Critical { 7000 } else { 2600 });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(stay).await;
            let _ = this.update(cx, |this, cx| {
                if this.sayings == saying {
                    this.said = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Does what a press is for. `values` go to the action on top of what the screen said to pass on.
    pub(crate) fn press(&mut self, act: &Act, values: Map<String, Value>, window: &mut Window, cx: &mut Context<Self>) {
        self.press_with(act, Press { values, ..Press::default() }, window, cx);
    }

    /// The same for a button, which says what it does and may have a way back.
    /// Presses the button at this place, once it says what follows from everything that somebody has just written, also in
    /// the field that they come from.
    pub(crate) fn press_button(
        &mut self,
        place: &str,
        button: &ButtonPart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (page, forms) = (cx.weak_entity(), self.forms.values().cloned().collect::<Vec<_>>());
        let (place, button) = (place.to_owned(), button.clone());
        window.defer(cx, move |window, cx| {
            forms.iter().for_each(|form| form.update(cx, |form, cx| form.changed(window, cx)));
            let _ = page.update(cx, |page, cx| match page.follows {
                0 => page.press_now(&button, window, cx),
                _ => page.held = Some(place),
            });
        });
    }

    /// Whether this button was pressed a moment ago and can do now what it should.
    pub(crate) fn is_held(&mut self, place: &str) -> bool {
        self.follows == 0 && self.held.take_if(|held| held == place).is_some()
    }

    pub(crate) fn press_now(&mut self, button: &ButtonPart, window: &mut Window, cx: &mut Context<Self>) {
        let label = Some(SharedString::from(button.label.clone()));
        self.press_with(&button.press, Press { label, undo: button.undo.as_ref(), ..Press::default() }, window, cx);
    }

    pub(crate) fn press_with(&mut self, act: &Act, press: Press<'_>, window: &mut Window, cx: &mut Context<Self>) {
        let Press { label, undo, values, told, is_by_itself } = press;
        if !matches!(act, Act::Run { .. }) {
            told.tell(true, None);
        }
        if let Some(widget) = &self.program.widget
            && self.needs_room(act)
        {
            return (widget.open.clone())(cx);
        }
        match act {
            Act::Run { action, with, confirm, of, shares, at } => {
                let doing = Doing { action: action.clone(), with: with.clone(), values, of: of.clone(), at: *at };
                let shares = shares.as_ref().filter(|shares| self.asks(shares));
                let undo = match undo {
                    // The way back cannot tell anybody more than what they agree to.
                    Some(Act::Run { shares: Some(more), .. })
                        if self.asks(more) && shares.is_none_or(|shares| shares.what != more.what) =>
                    {
                        None
                    }
                    Some(Act::Run { action, with, of, at, .. }) => Some(Doing {
                        action: action.clone(),
                        with: with.clone(),
                        values: Map::new(),
                        of: of.clone(),
                        at: *at,
                    }),
                    _ => None,
                };
                let asks_in = (!is_by_itself).then(|| window.window_handle());
                let going = Going { undo, always: None, told, asks_in };
                let this = cx.weak_entity();
                match (confirm, shares) {
                    (question, Some(shares)) => {
                        let element = shares.element;
                        let then = move |always: bool, cx: &mut App| {
                            let going = Going { always: always.then_some(element), ..going.clone() };
                            let _ = this.update(cx, |this, cx| this.do_it(doing.clone(), going, cx));
                        };
                        let words = question.iter().chain([&shares.what]).cloned().collect::<Vec<_>>().join("\n\n");
                        Sure::ask_until_told(shares.title.clone(), words, shares.yes.clone(), then, window, cx);
                    }
                    (Some(question), None) => {
                        let then = move |cx: &mut App| {
                            let _ = this.update(cx, |this, cx| this.do_it(doing.clone(), going.clone(), cx));
                        };
                        let label = label.unwrap_or_else(|| "Continue".into());
                        Sure::ask(label.clone(), question.clone(), label, "Cancel", then, window, cx);
                    }
                    (None, None) => self.do_it(doing, going, cx),
                }
            }
            Act::Set { to, forget } => {
                self.state.retain(|name, _| !forget.contains(name));
                // What was filled in goes along, like with every other act.
                self.remember(to.clone().into_iter().chain(values).collect(), cx);
            }
            Act::Form(form) => {
                let title = form.title.clone().or_else(|| form.button.clone()).unwrap_or_default();
                let page = cx.weak_entity();
                let form = (**form).clone();
                // The days to repeat something on lie beside each other.
                let repeats = form.fields.iter().any(|field| field.kind == FieldKind::Repeat);
                let width = if repeats { 490. } else { 440. };
                let make = move |window: &mut Window, cx: &mut App| {
                    let view = cx.new(|cx| FormView::new(form, Place::Dialog, page, window, cx));
                    match view.read(cx).focus(cx) {
                        Some(focus) => Asked::focused(view, focus),
                        None => view.into(),
                    }
                };
                open_dialog(title, px(width), make, window, cx);
            }
            Act::Ask(words) => {
                let on = label.map(String::from).unwrap_or_default();
                (self.program.ask)(Pressed { words: with_answers(words, &values), on }, cx);
            }
            Act::Screen(name) => go_to_screen_called(name.clone().into(), cx),
            Act::Link(address) => {
                if is_safe(address) {
                    open_address(address, cx);
                }
            }
            Act::Share { id, name } => share(ToShare::new(THINGS, id, name.clone()), window, cx),
            Act::Open(thing) => open_thing(thing, window, cx),
            Act::Copy(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                // The label can say anything, so they see what it is.
                self.say(format!("Copied “{}”", shortened(text, MOST_COPIED)).into(), Tone::Success, cx);
            }
        }
    }

    fn do_it(&mut self, doing: Doing, going: Going, cx: &mut Context<Self>) {
        let Going { undo, always, told, asks_in } = going;
        let answer = self.fetch(Touch { act: Some(doing), always, ..Touch::default() }, asks_in, cx);
        cx.spawn(async move |this, cx| {
            let outcome = answer.await;
            match &outcome {
                Ok(words) => told.tell(true, words.as_ref()),
                Err(trouble) => told.tell(false, Some(&trouble.words)),
            }
            let _ = this.update(cx, |this, cx| match (outcome, undo) {
                (Ok(words), Some(undo)) => {
                    let (touch, on) = (this.program.touch.clone(), this.program.on.clone());
                    let widget = this.program.widget.as_ref().map(|widget| widget.id.clone());
                    let back = move |session: Session| {
                        let answer = touch(session, Touch { act: Some(undo), on, widget, ..Touch::default() });
                        async move {
                            // The question belongs to the page, and they may be anywhere by now.
                            let asks = answer.await?.asks.is_some();
                            if asks { Err(no_way_back()) } else { Ok(()) }
                        }
                    };
                    gone(words.unwrap_or_else(|| "Done".into()), back, cx);
                }
                (Ok(Some(words)), None) => this.say(words, Tone::Success, cx),
                (Ok(None), None) => {}
                (Err(trouble), _) => {
                    if let Some(words) = trouble.is_news() {
                        this.say(words, trouble.tone, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// Makes the view of a part that another crate draws, see [`crate::draws`]. When it changes, it may need more room.
    pub fn with<V: Render>(cx: &mut Context<Self>, make: impl FnOnce(&mut Context<V>) -> V) -> AnyView {
        let view = cx.new(make);
        cx.observe(&view, |_, _, cx| cx.notify()).detach();
        view.into()
    }

    /// Something of the home, drawn by the crate it belongs to.
    pub(crate) fn own(
        &mut self,
        path: &str,
        part: &Part,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyView> {
        if let Some((same, view)) = self.own.get(path)
            && same == part
        {
            return view.clone();
        }
        let view = own::view(part, window, cx);
        self.own.insert(path.to_owned(), (part.clone(), view.clone()));
        view
    }

    /// What was picked, typed or set under this name.
    pub(crate) fn remembered(&self, name: &str) -> Option<&Value> {
        self.state.get(name)
    }

    /// Changes what the screen remembers and shows it again.
    pub(crate) fn remember(&mut self, changes: Map<String, Value>, cx: &mut Context<Self>) {
        self.state.extend(changes);
        self.look_with_this(cx).detach();
        cx.notify();
    }

    /// Somebody moves a slider. The hub hears of it as often as it can answer, and always of where it stops.
    pub(crate) fn slide(&mut self, name: String, value: f64, cx: &mut Context<Self>) {
        self.state.insert(name, value.into());
        cx.notify();
        if !std::mem::replace(&mut self.slides, true) {
            self.follow_slide(cx);
        }
    }

    fn follow_slide(&mut self, cx: &mut Context<Self>) {
        let (told, answer) = (self.state.clone(), self.look_with_this(cx));
        cx.spawn(async move |this, cx| {
            answer.await;
            let _ = this.update(cx, |this, cx| {
                if this.state == told {
                    this.slides = false;
                } else {
                    this.follow_slide(cx);
                }
            });
        })
        .detach();
    }

    /// Whether something is said or asked first that takes more room than a widget has.
    fn needs_room(&self, act: &Act) -> bool {
        matches!(act, Act::Form(_) | Act::Share { .. }) || self.is_asked(act)
    }

    /// Whether they still have to say yes to it.
    fn is_asked(&self, act: &Act) -> bool {
        match act {
            Act::Run { confirm, shares, .. } => {
                confirm.is_some() || shares.as_ref().is_some_and(|shares| self.asks(shares))
            }
            _ => false,
        }
    }

    /// Something was ticked: it looks like it at once, unless they still have to say yes to it.
    pub(crate) fn tick(&mut self, key: String, on: bool, act: &Act, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_asked(act) {
            self.ticked.insert(key, on);
            if self.program.room == Room::Widget {
                self.stay(cx);
            }
        }
        self.press(act, Map::new(), window, cx);
        cx.notify();
    }

    pub(crate) fn widget(&self) -> Option<&OnWidget> {
        self.program.widget.as_ref()
    }

    pub(crate) fn set_widget(&mut self, widget: OnWidget, cx: &mut Context<Self>) {
        self.program.widget = Some(widget);
        cx.notify();
    }

    pub(crate) fn parts(&self) -> &[Part] {
        self.look.ready().map_or(&[], |look| &look.parts)
    }

    /// Whether it is a widget that only says that there is nothing, in the middle of it.
    pub(crate) fn is_empty_widget(&self) -> bool {
        self.program.room == Room::Widget && matches!(self.parts(), [Part::Empty { .. }, ..])
    }

    /// Whether something could not be fetched, and there is nothing from before.
    pub(crate) fn has_failed(&self) -> bool {
        self.broken.is_some() || matches!(self.look, Loaded::Failed(_))
    }

    /// Somebody adds something to a widget, and wants to see it there.
    pub(crate) fn adds(&mut self) {
        self.before = Some(self.rows.clone());
        self.came.clear();
    }

    pub(crate) fn scroll_to_end(&self) {
        self.scroll.scroll_to_bottom();
    }

    /// These rows are to be seen on the widget now. Gives back what scrolls to a new one.
    pub(crate) fn shows_row(&mut self, key: &str) -> Option<impl IntoElement + use<>> {
        if let Some(before) = &self.before
            && !before.contains(key)
        {
            self.came.entry(key.to_owned()).or_default();
        }
        self.rows.insert(key.to_owned());
        self.came.get(key).map(|came| came.mark(&self.scroll))
    }

    /// The field of a search, which looks while somebody types.
    pub(crate) fn search(
        &mut self,
        name: &str,
        placeholder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(input) = self.searches.get(name) {
            return input.clone();
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder.to_owned()));
        let key = name.to_owned();
        cx.subscribe(&input, move |this, input, event, cx| {
            if let InputEvent::Change = event {
                let text = input.read(cx).value().to_string();
                this.remember([(key.clone(), text.into())].into_iter().collect(), cx);
            }
        })
        .detach();
        self.searches.insert(name.to_owned(), input.clone());
        input
    }

    /// Somebody can fix it without knowing what is wrong, and can read what it is.
    fn repair(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let on_device = (!self.problems.is_empty()).then(|| self.problems.join("\n"));
        let problem = self.broken.clone().or(on_device)?;
        let style = cx.style();
        let details = self.shows_problem.then(|| {
            div()
                .id("problem")
                .pt(px(12.))
                // For its bar.
                .pr(px(12.))
                .max_h(px(180.))
                .scrolls()
                .text_code(&style)
                .text_color(style.colors.text_secondary)
                .child(SharedString::from(&problem))
        });
        let (name, ask) = (self.program.name.clone(), self.program.ask.clone());
        let fix = move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
            let words = format!("{name} has an error. Please fix it. The error is: {problem}");
            ask(Pressed { words, on: "Fix it".into() }, cx);
        };
        let unfold = cx.listener(|this, _, _, cx| {
            this.shows_problem = !this.shows_problem;
            cx.notify();
        });
        let what = match self.program.room {
            Room::Page => "Part of this page has an error",
            Room::Between | Room::Added | Room::Widget => "This has an error",
        };
        let fix = Button::new("repair", "Fix it").icon(Icon::Assistant).on_click(fix);
        let unfold = Button::new("details", "Details").unfolds(self.shows_problem).kind(Kind::Subtle).on_click(unfold);
        let buttons = div().flex().flex_wrap().gap(px(8.)).pt(px(8.)).child(fix).child(unfold);
        let notice =
            Notice::new(Tone::Caution, what).text("The assistant can fix it.").child(buttons).children(details);
        // What somebody just pressed stays where it is, so it comes below, unless nobody would see it there.
        let line = match self.program.room {
            Room::Page => div().pb(px(18.)),
            Room::Between | Room::Added | Room::Widget => {
                div().when(matches!(self.look, Loaded::Ready(_)), |this| this.pt(px(10.)))
            }
        };
        Some(line.child(notice).appears(("broken", self.sayings)))
    }

    /// What it has to say, for a moment.
    fn saying(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        let style = cx.style();
        let c = &style.colors;
        let said = self.said.as_ref()?;
        let (icon, color) = match said.tone {
            Tone::Critical => (Icon::Error, c.critical),
            Tone::Caution => (Icon::Warning, c.waiting_text),
            _ => (Icon::Success, c.text_secondary),
        };
        let pill = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .max_w(px(520.))
            .px(px(18.))
            .py(px(11.))
            .rounded(px(22.))
            .on_glass(glass(px(22.)).thick(0.6))
            .text_body(&style)
            .child(icon.size(px(16.)).text_color(color))
            .child(div().min_w_0().child(said.words.clone()))
            .alerts(("said", self.sayings));
        let line = div().flex().justify_center();
        Some(match self.program.room {
            Room::Page => line.absolute().left_0().right_0().bottom(px(24.)).child(pill),
            Room::Between | Room::Added | Room::Widget => line.pt(px(10.)).child(pill),
        })
    }
}

impl Render for Live {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.round += 1;
        self.rows.clear();
        let inside = match &self.look {
            Loaded::Ready(look) => {
                let parts = look.parts.clone();
                Draw::new(self, window, cx).all(&parts)
            }
            _ if self.broken.is_some() || matches!(self.program.room, Room::Added | Room::Widget) => {
                div().into_any_element()
            }
            look => look.show(cx, |_| div().into_any_element()),
        };
        self.sweep();
        let (repair, saying) = (self.repair(cx), self.saying(cx));
        match self.program.room {
            // The page says what is wrong, and what somebody can do about it. Here, what comes next follows the last row.
            Room::Widget => {
                let is_empty = self.is_empty_widget();
                let page = div().id("page").w_full().min_h_0().when(is_empty, |this| this.h_full());
                let page = page.scrolls().track_scroll(&self.scroll).child(inside);
                div().flex().flex_col().w_full().min_h_0().when(is_empty, |this| this.flex_1()).child(page)
            }
            Room::Page => div()
                .relative()
                .size_full()
                .child(
                    div().id("page").size_full().scrolls().track_scroll(&self.scroll).child(
                        page_column()
                            .max_w(PAGE_WIDTH + PAGE_EDGE * 2.)
                            .px(PAGE_EDGE)
                            .pt(px(18.))
                            .pb(px(80.))
                            .children(repair)
                            .child(inside),
                    ),
                )
                .children(saying),
            Room::Between | Room::Added => {
                div().flex().flex_col().w_full().child(inside).children(repair).children(saying)
            }
        }
    }
}

/// Where somebody is in a program, by what it remembers. What it has forgotten makes no difference.
fn place(state: &Map<String, Value>) -> String {
    let known: Map<_, _> =
        state.iter().filter(|(_, value)| !value.is_null()).map(|(k, v)| (k.clone(), v.clone())).collect();
    Value::Object(known).to_string()
}

/// What was typed into a form, one line for each field.
fn with_answers(words: &str, values: &Map<String, Value>) -> String {
    let answers = values.iter().filter_map(|(name, value)| {
        let value = match value {
            Value::Null => return None,
            Value::Bool(is) => if *is { "yes" } else { "no" }.to_owned(),
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        Some(format!("{name}: {value}"))
    });
    std::iter::once(words.trim().to_owned())
        .filter(|words| !words.is_empty())
        .chain(answers)
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_told_the_way_people_write_them() {
        let values = serde_json::json!({ "Children": 2, "Dog": true, "Food": "", "When": null, "Where": "Bergen" });
        let Value::Object(values) = values else { unreachable!() };
        let told = with_answers("The trip:", &values);
        assert!(told.starts_with("The trip:\n") && told.contains("Children: 2") && told.contains("Dog: yes"));
        assert!(!told.contains("When"));
        assert_eq!(with_answers("Friday", &Map::new()), "Friday");
    }
}
