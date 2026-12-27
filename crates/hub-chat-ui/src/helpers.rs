//! The helpers of a chat in one list: what each of them does right now, where, with which model, and what that took. It
//! stands above the field where people write for as long as one of them works.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Role, SharedString, Window, div, px};
use hub_app::{
    Account, Loaded, online, show,
    words::{dollars, many},
};
use hub_client::protocol::ai::{AiEvent, Conversation, ConversationKind, ConversationState, Helper};
use hub_tasks::Instant;
use hub_ui::{
    ActiveStyle, AssistantIcon, Button, Icon, Reachable, Scrolls, StyledText, dialog_content, high, open_one_beside,
    smooth,
};
use hub_views::{
    conversation::{acts::time, conversation_of},
    models::with_effort,
};
use uuid::Uuid;

use crate::{
    assistant::{Assistant, Trouble},
    composer::WIDEST,
    hands,
    page::{Page, thing_of},
};

pub const NAME: &str = "Helpers";

/// Several things mostly happen at once, and then it is enough to ask the hub about them once.
const PAUSE: Duration = Duration::from_millis(250);
/// More than this many lines scroll.
const MOST: f32 = 4.;
const LINE: f32 = 48.;

pub struct Helpers {
    of: Uuid,
    all: Loaded<Vec<Helper>>,
    /// When the hub said so. Those that work have done that for longer since then.
    at: Instant,
    is_folded: bool,
    is_asking: bool,
    /// Something has happened since the hub was asked.
    is_due: bool,
}

/// Whether this one works for that chat.
fn helps(one: &Conversation, chat: Uuid) -> bool {
    one.kind == ConversationKind::Helper && one.parent == Some(chat)
}

fn is_busy(helper: &Helper) -> bool {
    matches!(helper.conversation.state, ConversationState::Working | ConversationState::Waiting)
}

impl Helpers {
    fn new(of: Uuid, cx: &mut Context<Self>) -> Self {
        let assistant = Assistant::listening(cx);
        cx.subscribe(&assistant, |this, _, event: &AiEvent, cx| this.apply(event, cx)).detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let ticks = |this: &mut Self, cx: &mut Context<Self>| {
                    if this.is_working() {
                        cx.notify();
                    }
                };
                if this.update(cx, ticks).is_err() {
                    return;
                }
            }
        })
        .detach();
        let mut this =
            Self { of, all: Loaded::Loading, at: Instant::now(), is_folded: false, is_asking: false, is_due: false };
        // Most chats have none, and nobody has to ask the hub about those.
        if assistant.read(cx).conversations().iter().any(|one| helps(one, of)) {
            this.load(cx);
        }
        this
    }

    /// All of a chat, also those that are done, in a window beside it.
    pub(crate) fn open(chat: Uuid, window: &mut Window, cx: &mut App) {
        let make = move |_: &mut Window, cx: &mut App| cx.new(|cx| Whole::new(chat, cx));
        open_one_beside(format!("helpers-{chat}"), NAME, px(620.), make, window, cx);
    }

    fn all(&self) -> &[Helper] {
        self.all.ready().map(Vec::as_slice).unwrap_or_default()
    }

    pub(crate) fn is_working(&self) -> bool {
        self.all().iter().any(is_busy)
    }

    fn apply(&mut self, event: &AiEvent, cx: &mut Context<Self>) {
        let is_about_one = match event {
            AiEvent::Reload => true,
            AiEvent::Conversation { conversation } => helps(conversation, self.of),
            // Nothing in the list changes while one of them writes.
            AiEvent::Call { .. } | AiEvent::CallDone { .. } | AiEvent::Entry { .. } => {
                conversation_of(event).is_some_and(|id| self.all().iter().any(|one| one.conversation.id == id))
            }
            _ => false,
        };
        if is_about_one {
            self.load(cx);
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.is_due = true;
        if std::mem::replace(&mut self.is_asking, true) {
            return;
        }
        let of = self.of;
        cx.spawn(async move |this, cx| {
            loop {
                let asked = this.update(cx, |this, cx| {
                    this.is_due = false;
                    let ai = Account::session(cx).ai();
                    online(cx, async move { ai.helpers(of).await })
                });
                let Ok(answer) = asked else { return };
                let answer = answer.await;
                cx.background_executor().timer(PAUSE).await;
                let goes_on = this.update(cx, |this, cx| {
                    // What is there stays when the hub is away for a moment. It says so elsewhere.
                    if let Ok(all) = answer {
                        this.all = Loaded::Ready(all);
                        this.at = Instant::now();
                        cx.notify();
                    }
                    this.is_asking = this.is_due;
                    this.is_due
                });
                if !matches!(goes_on, Ok(true)) {
                    return;
                }
            }
        })
        .detach();
    }

    fn stop(&self, id: Uuid, cx: &mut Context<Self>) {
        let ai = Account::session(cx).ai();
        let answer = online(cx, async move { ai.stop(id).await });
        let assistant = Assistant::listening(cx);
        cx.spawn(async move |_, cx| {
            if let Err(error) = answer.await {
                assistant.update(cx, |_, cx| {
                    let words = hub_app::failure(&error, cx);
                    cx.emit(Trouble(words));
                });
            }
        })
        .detach();
    }

    fn line(&self, helper: &Helper, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let chat = &helper.conversation;
        let (id, number) = (chat.id, chat.id.as_u128() as u64);
        let front = match chat.state {
            ConversationState::Working => {
                AssistantIcon::new(("helper-works", number), px(16.)).working(true).into_any_element()
            }
            ConversationState::Waiting => Icon::Comment.size(px(16.)).text_color(c.waiting_text).into_any_element(),
            ConversationState::Failed => Icon::Warning.size(px(16.)).text_color(c.waiting_text).into_any_element(),
            ConversationState::Idle if helper.was_stopped => {
                Icon::Named("stop").size(px(16.)).text_color(c.text_tertiary).into_any_element()
            }
            ConversationState::Idle => Icon::Check.size(px(16.)).text_color(c.text_tertiary).into_any_element(),
        };
        let now = match chat.state {
            ConversationState::Working => helper.doing.clone().unwrap_or_else(|| "Thinking".into()),
            ConversationState::Waiting => {
                let why = chat.asks.clone().or(chat.problem.clone()).or(helper.doing.clone());
                why.unwrap_or_else(|| "Waiting for an answer".into())
            }
            ConversationState::Failed => chat.problem.clone().unwrap_or_else(|| "Failed".into()),
            ConversationState::Idle if helper.was_stopped => "Stopped".into(),
            ConversationState::Idle => "Done".into(),
        };
        let since = if chat.state == ConversationState::Working { self.at.elapsed().as_millis() as u64 } else { 0 };
        // In whole seconds, so that nothing flickers.
        let took = time((helper.milliseconds + since) / 1000 * 1000);
        let model = helper.by.as_ref().map(|by| with_effort(&by.name, helper.effort));
        let place = chat.computer.as_ref().map_or("Hub".into(), |computer| hands::name_of(computer, cx).to_string());
        let cost = (helper.dollars > 0.).then(|| dollars(helper.dollars));
        let facts: Vec<String> = [Some(place), model, Some(took), cost].into_iter().flatten().collect();
        let stop = is_busy(helper).then(|| {
            Button::icon_only(("stop-helper", number), Icon::Named("stop"), "Stop").on_click(cx.listener(
                move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.stop(id, cx);
                },
            ))
        });
        let title = SharedString::from(chat.title.clone());
        let opens = title.clone();
        div()
            .id(("helper", number))
            .role(Role::Button)
            .aria_label(title.clone())
            .flex()
            .items_center()
            .gap(px(12.))
            .w_full()
            .min_h(high(LINE))
            .pl(px(14.))
            .pr(px(4.))
            .rounded(px(12.))
            .hover(|this| this.bg(c.subtle_hover))
            .reachable(cx)
            .on_click(move |_, _, cx| show(thing_of(id, opens.clone()), cx))
            .child(div().flex_none().w(px(16.)).child(front))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(8.))
                            .min_w_0()
                            .child(div().flex_none().max_w(px(240.)).truncate().text_body(&style).child(title))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_caption(&style)
                                    .text_color(c.text_secondary)
                                    .child(SharedString::from(now)),
                            ),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_caption(&style)
                            .text_color(c.text_tertiary)
                            .child(SharedString::from(facts.join(" · "))),
                    ),
            )
            .children(stop)
            .into_any_element()
    }

    /// Those that work first, and then the last one first.
    fn lines(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (busy, done): (Vec<_>, Vec<_>) = self.all().iter().partition(|one| is_busy(one));
        let all: Vec<Helper> = busy.into_iter().chain(done.into_iter().rev()).cloned().collect();
        all.iter().map(|helper| self.line(helper, cx)).collect()
    }
}

impl Render for Helpers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let count = self.all().len();
        let busy = self.all().iter().filter(|one| is_busy(one)).count();
        let spent: f64 = self.all().iter().map(|one| one.dollars).sum();
        let head = (count > 1).then(|| {
            let is_folded = self.is_folded;
            let cost = (spent > 0.).then(|| dollars(spent));
            let words: Vec<String> = [Some(format!("{busy} of {count} working")), cost].into_iter().flatten().collect();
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
                    this.is_folded = !is_folded;
                    cx.notify();
                }))
                .child(div().text_strong(&style).child(NAME))
                .child(
                    div()
                        .flex_1()
                        .text_caption(&style)
                        .text_color(c.text_tertiary)
                        .child(SharedString::from(words.join(" · "))),
                )
                .child(
                    if is_folded { Icon::ChevronUp } else { Icon::ChevronDown }
                        .size(px(14.))
                        .text_color(c.text_tertiary),
                )
        });
        let is_open = count <= 1 || !self.is_folded;
        let lines = is_open.then(|| {
            div()
                .id("helpers")
                .w_full()
                .max_h(high(LINE * MOST + LINE / 2.))
                .scrolls()
                .child(div().w_full().flex().flex_col().children(self.lines(cx)))
        });
        div().w_full().flex().flex_col().children(head).child(smooth("helper-lines").children(lines))
    }
}

/// The list in a window of its own.
struct Whole(Entity<Helpers>);

impl Whole {
    fn new(chat: Uuid, cx: &mut Context<Self>) -> Self {
        let helpers = cx.new(|cx| Helpers::new(chat, cx));
        cx.observe(&helpers, |_, _, cx| cx.notify()).detach();
        Self(helpers)
    }
}

impl Render for Whole {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lines = self.0.update(cx, |helpers, cx| helpers.lines(cx));
        let spent: f64 = self.0.read(cx).all().iter().map(|one| one.dollars).sum();
        let style = cx.style();
        let words = [Some(many(lines.len(), "helper", "helpers")), (spent > 0.).then(|| dollars(spent))];
        let words = words.into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let head = div().px(px(14.)).text_caption(&style).text_color(style.colors.text_tertiary).child(words);
        let list = div().flex().flex_col().gap(px(2.)).pb(px(8.)).child(head).children(lines);
        dialog_content(list, window, cx)
    }
}

impl Page {
    /// The helpers of the open chat, for as long as one of them works.
    pub(crate) fn helpers_now(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let chat = self.open_id()?;
        if self.helpers.as_ref().is_none_or(|helpers| helpers.read(cx).of != chat) {
            let helpers = cx.new(|cx| Helpers::new(chat, cx));
            cx.observe(&helpers, |_, _, cx| cx.notify()).detach();
            self.helpers = Some(helpers);
        }
        let helpers = self.helpers.clone().filter(|helpers| helpers.read(cx).is_working())?;
        Some(div().w_full().max_w(px(WIDEST)).mx_auto().pb(px(8.)).child(helpers).into_any_element())
    }

    pub(crate) fn has_helpers(&self, chat: Uuid, cx: &App) -> bool {
        self.assistant.read(cx).conversations().iter().any(|one| helps(one, chat))
    }
}
