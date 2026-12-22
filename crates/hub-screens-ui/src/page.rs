//! One screen: what it shows, what it remembers, and what happens when somebody presses something.

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Anchor, AnyElement, App, Context, Entity, SharedString, Window, div, px};
use hub_app::{Account, Loaded, failure, go_to_screen, on_any_change, online};
use hub_client::Error;
use hub_client::protocol::ProblemCode;
use hub_client::protocol::screens::{Act, Doing, Look, Screen, Touch};
use hub_ui::{
    ActiveStyle, Button, Icon, Kind, Notice, PAGE_WIDTH, Picked, StyledText, Tone, close_dialog, dialog_buttons, menu,
    motion::Rise, open_dialog,
};
use serde_json::{Map, Value};

use crate::{Screens, draw::Draw, form::FormView, icon};

pub struct ScreenPage {
    pub screen: Screen,
    look: Loaded<Look>,
    pub state: Map<String, Value>,
    /// Answers can overtake each other. These say which one was asked for last and which one is shown.
    asked: u64,
    shown: u64,
    pub forms: HashMap<String, Entity<FormView>>,
    searches: HashMap<String, Entity<InputState>>,
    /// Boxes that were ticked a moment ago. They look ticked before the hub has said so.
    pub ticked: HashMap<String, bool>,
    /// What was there the last time, so that only what is new rises into view.
    pub known: HashSet<String>,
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

impl ScreenPage {
    pub fn new(screen: Screen, cx: &mut Context<Self>) -> Self {
        // A screen can show anything, so anything can change it. Asking again takes the hub a few milliseconds.
        on_any_change(cx, |this: &mut Self, cx| this.fetch(None, cx));
        let screens = Screens::all(cx);
        cx.observe(&screens, |this, screens, cx| {
            let screens = screens.read(cx);
            if let Some(screen) = screens.list().iter().find(|screen| screen.id == this.screen.id)
                && *screen != this.screen
            {
                this.screen = screen.clone();
                cx.notify();
            }
        })
        .detach();
        let mut this = Self {
            screen,
            look: Loaded::Loading,
            state: Map::new(),
            asked: 0,
            shown: 0,
            forms: HashMap::new(),
            searches: HashMap::new(),
            ticked: HashMap::new(),
            known: HashSet::new(),
            said: None,
            broken: None,
            sayings: 0,
        };
        this.fetch(None, cx);
        this
    }

    /// Asks the hub what the screen looks like, after doing something if there is something to do.
    fn fetch(&mut self, act: Option<Doing>, cx: &mut Context<Self>) {
        self.asked += 1;
        let (asked, acts) = (self.asked, act.is_some());
        let touch = Touch { state: self.state.clone(), act, time_zone: None };
        let (session, id) = (Account::session(cx), self.screen.id);
        let answer = online(cx, async move { session.screen(id, &touch).await });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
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
                            this.show(look);
                        }
                    }
                    Err(Error::Refused(problem)) if problem.code == ProblemCode::BadRequest => {
                        this.ticked.clear();
                        this.broken = Some(problem.title);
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
        .detach();
    }

    fn show(&mut self, look: Look) {
        // Only when nothing newer is on its way, or a box would jump back for a moment.
        if self.asked == self.shown {
            self.ticked.clear();
        }
        self.look = Loaded::Ready(look);
    }

    fn say(&mut self, words: SharedString, tone: Tone, cx: &mut Context<Self>) {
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
    pub fn press(&mut self, act: &Act, values: Map<String, Value>, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::Run { action, with, confirm } => {
                let doing = Doing { action: action.clone(), with: with.clone(), values };
                match confirm {
                    Some(question) => confirm_first(question.clone(), doing, window, cx),
                    None => self.fetch(Some(doing), cx),
                }
            }
            Act::Set(changes) => self.remember(changes.clone(), cx),
            Act::Form(form) => {
                let title = form.title.clone().or_else(|| form.button.clone()).unwrap_or_default();
                let page = cx.weak_entity();
                let view = cx.new(|cx| FormView::new((**form).clone(), true, page, window, cx));
                let focus = view.read(cx).focus(cx);
                open_dialog(title, px(440.), view, focus, window, cx);
            }
            Act::Ask(words) => hub_chat_ui::ask(words.clone(), cx),
            Act::Screen(name) => {
                let screens = Screens::all(cx);
                match screens.read(cx).called(name).map(|screen| screen.id) {
                    Some(id) => go_to_screen(id, cx),
                    None => self.say(format!("There is no screen called {name}").into(), Tone::Caution, cx),
                }
            }
        }
    }

    /// Changes what the screen remembers and shows it again.
    pub fn remember(&mut self, changes: Map<String, Value>, cx: &mut Context<Self>) {
        self.state.extend(changes);
        self.fetch(None, cx);
        cx.notify();
    }

    /// Something was ticked: it looks like it at once.
    pub fn tick(&mut self, key: String, on: bool, act: &Act, window: &mut Window, cx: &mut Context<Self>) {
        self.ticked.insert(key, on);
        self.press(act, Map::new(), window, cx);
        cx.notify();
    }

    /// The field of a search, which looks while somebody types.
    pub fn search(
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

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let options = vec![
            Picked::from("Change it with the AI").icon(Icon::Sparkle).note("Say what should be different"),
            Picked::from("Remove this screen").icon(Icon::Delete).note("What it shows stays").divided(),
        ];
        let page = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |page, cx| match index {
                0 => ask_for_change(page.screen.name.clone(), window, cx),
                _ => ask_to_remove(&page.screen, window, cx),
            });
        };
        let more = Button::icon_only("more", Icon::More, "What can be done with this screen");
        div()
            .flex()
            .items_center()
            .gap(px(16.))
            .pb(px(26.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(48.))
                    .rounded(px(16.))
                    .bg(c.glow)
                    .border_1()
                    .border_color(c.glow_border)
                    .child(icon(&self.screen.icon).size(px(23.)).text_color(c.accent_text)),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(12.))
                    .child(div().text_title(&style).truncate().child(self.screen.name.clone()))
                    .when(self.screen.private, |this| {
                        this.child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .gap(px(6.))
                                .pt(px(10.))
                                .text_caption(&style)
                                .child(Icon::Lock.size(px(13.)))
                                .child("Only you"),
                        )
                    }),
            )
            .child(menu("screen-menu", more, Anchor::TopRight, options, pick))
    }

    /// People do not have to know what is wrong, only that somebody can fix it.
    fn repair(&self) -> Option<impl IntoElement + use<>> {
        let problem = self.broken.clone()?;
        let name = self.screen.name.clone();
        let fix = move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
            hub_chat_ui::ask(format!("The screen “{name}” does not work. Please repair it. It says: {problem}"), cx);
        };
        let notice = Notice::new(Tone::Caution, "Something on this screen does not work")
            .text("The AI that made it can repair it.")
            .child(div().flex().pt(px(8.)).child(Button::new("repair", "Repair it").icon(Icon::Sparkle).on_click(fix)));
        Some(div().pb(px(18.)).child(notice).rise(("broken", self.sayings), 0))
    }

    fn saying(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        let style = cx.style();
        let c = &style.colors;
        let said = self.said.as_ref()?;
        let (icon, color) = match said.tone {
            Tone::Critical => (Icon::Error, c.critical),
            Tone::Caution => (Icon::Warning, c.caution),
            _ => (Icon::Success, c.success),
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
            .border_color(c.card_border)
            .shadow_lg()
            .text_body(&style)
            .child(icon.size(px(17.)).text_color(color))
            .child(div().min_w_0().child(said.words.clone()))
            .rise_for(Duration::from_millis(260), 18., ("said", self.sayings), 0);
        Some(div().absolute().left_0().right_0().bottom(px(24.)).flex().justify_center().child(pill))
    }
}

impl Render for ScreenPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let parts: Option<AnyElement> = match &self.look {
            Loaded::Ready(look) => {
                let parts = look.parts.clone();
                Some(Draw::new(self, window, cx).page(&parts))
            }
            _ => None,
        };
        let rest = |this: &Self, cx: &App| this.look.show(cx, |_| div().into_any_element());
        let nothing_to_wait_for = self.broken.is_some() && self.look.ready().is_none();
        let inside =
            parts.unwrap_or_else(|| if nothing_to_wait_for { div().into_any_element() } else { rest(self, cx) });
        div()
            .relative()
            .size_full()
            .child(
                div().id(("screen", self.screen.id.as_u64_pair().1)).size_full().overflow_y_scroll().child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .max_w(PAGE_WIDTH + px(64.))
                        .px(px(32.))
                        .pt(px(20.))
                        .pb(px(80.))
                        .child(self.header(cx))
                        .children(self.repair())
                        .child(inside),
                ),
            )
            .children(self.saying(cx))
    }
}

/// Asks before something that cannot be undone.
struct Sure {
    question: SharedString,
    yes: SharedString,
    then: Box<dyn Fn(&mut Window, &mut App)>,
}

impl Render for Sure {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let yes = cx.listener(|this, _, window, cx| {
            close_dialog(window, cx);
            (this.then)(window, cx);
        });
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(div().text_body(&style).text_color(style.colors.text_secondary).child(self.question.clone()))
            .child(dialog_buttons(
                Button::new("yes", self.yes.clone()).kind(Kind::Danger).on_click(yes),
                Button::new("no", "Cancel").on_click(|_, window, cx| close_dialog(window, cx)),
                None,
                cx,
            ))
    }
}

fn confirm_first(question: String, doing: Doing, window: &mut Window, cx: &mut Context<ScreenPage>) {
    let page = cx.weak_entity();
    let then = Box::new(move |_: &mut Window, cx: &mut App| {
        let _ = page.update(cx, |page, cx| page.fetch(Some(doing.clone()), cx));
    });
    let view = cx.new(|_| Sure { question: question.into(), yes: "Yes".into(), then });
    open_dialog("Are you sure?", px(400.), view, None, window, cx);
}

fn ask_to_remove(screen: &Screen, window: &mut Window, cx: &mut Context<ScreenPage>) {
    let id = screen.id;
    let who = if screen.private { "your app" } else { "everybody's app" };
    let question = format!("It goes away from {who}. What it shows stays, and the AI can bring the screen back.");
    let page = cx.weak_entity();
    let then = Box::new(move |_: &mut Window, cx: &mut App| {
        let session = Account::session(cx);
        let answer = online(cx, async move { session.remove_screen(id).await });
        let page = page.clone();
        cx.spawn(async move |cx| {
            if let Err(error) = answer.await {
                let _ = page.update(cx, |page, cx| {
                    let words = failure(&error, cx);
                    page.say(words, Tone::Critical, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    });
    let view = cx.new(|_| Sure { question: question.into(), yes: "Remove".into(), then });
    open_dialog(format!("Remove {}?", screen.name), px(420.), view, None, window, cx);
}

/// Where people say what should be different. The AI does it in a conversation.
struct Wish {
    name: String,
    text: Entity<InputState>,
}

impl Wish {
    fn send(&self, window: &mut Window, cx: &mut Context<Self>) {
        let wish = self.text.read(cx).value().trim().to_owned();
        if wish.is_empty() {
            return;
        }
        close_dialog(window, cx);
        hub_chat_ui::ask(format!("Change the screen “{}”: {wish}", self.name), cx);
    }
}

impl Render for Wish {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let send = cx.listener(|this, _, window, cx| this.send(window, cx));
        div().flex().flex_col().gap(px(16.)).child(hub_ui::Field::new(&self.text, "What should be different?")).child(
            dialog_buttons(
                Button::new("ask", "Ask the AI").icon(Icon::Sparkle).primary().on_click(send),
                Button::new("no", "Cancel").on_click(|_, window, cx| close_dialog(window, cx)),
                None,
                cx,
            ),
        )
    }
}

fn ask_for_change(name: String, window: &mut Window, cx: &mut Context<ScreenPage>) {
    use gpui_kit::Focusable;

    let title = format!("Change {name}");
    let view = cx.new(|cx| {
        let hint = "Such as: sort it by shop, or add a column for who buys it";
        let text = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        cx.subscribe_in(&text, window, |this: &mut Wish, _, event, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.send(window, cx);
            }
        })
        .detach();
        Wish { name, text }
    });
    let focus = view.read(cx).text.focus_handle(cx);
    open_dialog(title, px(480.), view, Some(focus), window, cx);
}

/// For a part that a newer hub made and this app cannot draw.
pub fn too_new() -> AnyElement {
    Notice::new(Tone::Info, "Update the app to see this part").into_any_element()
}
