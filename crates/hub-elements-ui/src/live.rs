//! One program that runs on the hub: what it shows, what it remembers, and what happens when somebody presses something.

use std::{collections::HashMap, rc::Rc, time::Duration};

use futures::future::BoxFuture;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyView, App, Context, Entity, Pixels, Point, ScrollHandle, SharedString, Task, Window, div, px};
use hub_app::{Account, Loaded, ToShare, failure, go_to_screen_called, on_any_change, online, share};
use hub_client::{
    Error, Session,
    protocol::{
        ProblemCode,
        homes::THINGS,
        screens::{Act, Doing, Look, Part, Subject, Touch},
    },
};
use hub_ui::{ActiveStyle, Asked, Button, Icon, Notice, PAGE_WIDTH, StyledText, Tone, motion::Rise, open_dialog};
use serde_json::{Map, Value};

use crate::{design, draw::Draw, drawing::Drawing, form::FormView, links::is_safe, make_sure, own};

type Answer = BoxFuture<'static, Result<Look, Error>>;

/// Where a program is and how to talk to it.
pub struct Program {
    /// What people and the AI call it, such as `The screen “Shopping”`.
    pub name: SharedString,
    pub room: Room,
    /// What it adds something to, if it does not show its own page.
    pub on: Option<Subject>,
    /// Whether what it shows can change without anybody touching it.
    pub is_live: bool,
    /// Runs it on the hub.
    pub touch: Rc<dyn Fn(Session, Touch) -> Answer>,
    /// Says something to the AI.
    pub ask: Rc<dyn Fn(String, &mut App)>,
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
}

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
    /// Somebody moves a slider. The hub is asked again once it has answered.
    slides: bool,
    /// What somebody said after it, when the conversation went on.
    answer: Option<SharedString>,
    /// What it shows did not come from the hub just now.
    is_picture: bool,
    /// Boxes that were ticked a moment ago. They look ticked before the hub has said so.
    pub(crate) ticked: HashMap<String, bool>,
    said: Option<Said>,
    /// What is wrong with the program, for the AI that repairs it.
    broken: Option<String>,
    /// Counts what was said, so that a new one stays for its full time.
    sayings: usize,
}

struct Said {
    words: SharedString,
    tone: Tone,
}

/// The hub does not have it, or has it but not for this person.
fn is_out_of_reach(error: &Error) -> bool {
    matches!(error, Error::Refused(problem) if matches!(problem.code, ProblemCode::NotFound | ProblemCode::NotAllowed))
}

impl Live {
    pub fn new(program: Program, cx: &mut Context<Self>) -> Self {
        if program.is_live {
            // It can show anything, so anything can change it. Asking again takes the hub a few milliseconds.
            on_any_change(cx, |this: &mut Self, cx| this.fetch(None, cx));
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
            slides: false,
            answer: None,
            is_picture: false,
            ticked: HashMap::new(),
            said: None,
            broken: None,
            sayings: 0,
        };
        this.fetch(None, cx).detach();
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

    /// Asks the hub what the screen looks like, after doing something if there is something to do.
    fn fetch(&mut self, act: Option<Doing>, cx: &mut Context<Self>) -> Task<()> {
        self.asked += 1;
        let (asked, acts) = (self.asked, act.is_some());
        let touch = Touch { state: self.state.clone(), act, on: self.program.on.clone(), time_zone: None };
        let answer = online(cx, (self.program.touch)(Account::session(cx), touch));
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = &answer {
                    tracing::debug!(%error, program = %this.program.name, "a program cannot be shown");
                }
                match answer {
                    Ok(mut look) => {
                        this.broken = None;
                        if let Some(words) = look.say.take() {
                            this.say(words.into(), Tone::Success, cx);
                        }
                        if acts {
                            this.state = std::mem::take(&mut look.state);
                        }
                        if asked > this.shown {
                            this.shown = asked;
                            this.is_picture = false;
                            this.show(look);
                        }
                    }
                    Err(Error::Refused(problem)) if problem.code == ProblemCode::BadRequest => {
                        this.ticked.clear();
                        if this.program.room != Room::Added {
                            this.broken = Some(problem.title);
                        } else if acts {
                            this.say("Couldn't save the change".into(), Tone::Critical, cx);
                        }
                    }
                    Err(error) if this.is_picture && is_out_of_reach(&error) => {
                        this.ticked.clear();
                        if acts {
                            this.say("This is an old version and is read-only.".into(), Tone::Caution, cx);
                        }
                    }
                    Err(error) => {
                        let words = failure(&error, cx);
                        this.ticked.clear();
                        if acts || this.look.ready().is_some() {
                            this.say(words, Tone::Critical, cx);
                        } else {
                            this.look = Loaded::Failed(words);
                        }
                    }
                }
                cx.notify();
            });
        })
    }

    fn show(&mut self, look: Look) {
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

    pub fn say(&mut self, words: SharedString, tone: Tone, cx: &mut Context<Self>) {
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
        match act {
            Act::Run { action, with, confirm } => {
                let doing = Doing { action: action.clone(), with: with.clone(), values };
                match confirm {
                    Some(question) => {
                        let this = cx.weak_entity();
                        let then = move |_: &mut Window, cx: &mut App| {
                            let _ = this.update(cx, |this, cx| this.fetch(Some(doing.clone()), cx).detach());
                        };
                        make_sure("Are you sure?", question.clone(), "Yes", then, window, cx);
                    }
                    None => self.fetch(Some(doing), cx).detach(),
                }
            }
            Act::Set(changes) => self.remember(changes.clone(), cx),
            Act::Form(form) => {
                let title = form.title.clone().or_else(|| form.button.clone()).unwrap_or_default();
                let page = cx.weak_entity();
                let form = (**form).clone();
                let make = move |window: &mut Window, cx: &mut App| {
                    let view = cx.new(|cx| FormView::new(form, true, page, window, cx));
                    match view.read(cx).focus(cx) {
                        Some(focus) => Asked::focused(view, focus),
                        None => view.into(),
                    }
                };
                open_dialog(title, px(440.), make, window, cx);
            }
            Act::Ask(words) => (self.program.ask)(with_answers(words, &values), cx),
            Act::Screen(name) => go_to_screen_called(name.clone().into(), cx),
            Act::Link(address) => {
                if is_safe(address) {
                    cx.open_url(address);
                }
            }
            Act::Share { id, name } => share(ToShare::new(THINGS, id, name.clone()), window, cx),
        }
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

    /// Changes what the screen remembers and shows it again.
    pub(crate) fn remember(&mut self, changes: Map<String, Value>, cx: &mut Context<Self>) {
        self.state.extend(changes);
        self.fetch(None, cx).detach();
        cx.notify();
    }

    /// What it remembers under this name.
    pub(crate) fn remembered(&self, name: &str) -> Option<&Value> {
        self.state.get(name)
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
        let (told, answer) = (self.state.clone(), self.fetch(None, cx));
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

    /// Something was ticked: it looks like it at once.
    pub(crate) fn tick(&mut self, key: String, on: bool, act: &Act, window: &mut Window, cx: &mut Context<Self>) {
        self.ticked.insert(key, on);
        self.press(act, Map::new(), window, cx);
        cx.notify();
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

    /// People do not have to know what is wrong, only that somebody can fix it.
    fn repair(&self) -> Option<impl IntoElement + use<>> {
        let problem = self.broken.clone()?;
        let (name, ask) = (self.program.name.clone(), self.program.ask.clone());
        let fix = move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
            ask(format!("{name} has an error. Please fix it. The error is: {problem}"), cx);
        };
        let what = match self.program.room {
            Room::Page => "Part of this screen has an error",
            Room::Between | Room::Added => "This has an error",
        };
        let notice = Notice::new(Tone::Caution, what)
            .text("The assistant can fix it.")
            .child(div().flex().pt(px(8.)).child(Button::new("repair", "Fix it").icon(Icon::Assistant).on_click(fix)));
        Some(div().pb(px(18.)).child(notice).rise(("broken", self.sayings), 0))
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
            .bg(c.flyout)
            .border_1()
            .border_color(c.flyout_border)
            .shadow_lg()
            .text_body(&style)
            .child(icon.size(px(16.)).text_color(color))
            .child(div().min_w_0().child(said.words.clone()))
            .rise_for(Duration::from_millis(260), 18., ("said", self.sayings), 0);
        let line = div().flex().justify_center();
        Some(match self.program.room {
            Room::Page => line.absolute().left_0().right_0().bottom(px(24.)).child(pill),
            Room::Between | Room::Added => line.pt(px(10.)).child(pill),
        })
    }
}

impl Render for Live {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let inside = match &self.look {
            Loaded::Ready(look) => {
                let parts = look.parts.clone();
                Draw::new(self, window, cx).all(&parts)
            }
            _ if self.broken.is_some() || self.program.room == Room::Added => div().into_any_element(),
            look => look.show(cx, |_| div().into_any_element()),
        };
        let (repair, saying) = (self.repair(), self.saying(cx));
        match self.program.room {
            Room::Page => div()
                .relative()
                .size_full()
                .child(
                    div().id("page").size_full().overflow_y_scroll().track_scroll(&self.scroll).child(
                        div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .max_w(PAGE_WIDTH + px(64.))
                            .px(px(24.))
                            .pt(px(18.))
                            .pb(px(80.))
                            .children(repair)
                            .child(inside),
                    ),
                )
                .children(saying),
            Room::Between | Room::Added => {
                div().flex().flex_col().w_full().children(repair).child(inside).children(saying)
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
