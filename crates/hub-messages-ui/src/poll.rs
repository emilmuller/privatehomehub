//! Polls: asking everybody in a chat to choose something, and how that looks in the chat.

use gpui_kit::component::{
    input::{InputEvent, InputState},
    tooltip::Tooltip,
};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Focusable, SharedString, Subscription, Window, div, px, relative};
use hub_client::messenger::{
    Address, ChatKind, ChatView, Content, LONGEST_OPTION, MOST_OPTIONS, Message, Poll, PollView, Text,
};
use hub_ui::{
    ActiveStyle, Asked, Button, Choice, Field, FormGroup, FormOption, Picked, StyledText, close_dialog, dialog_buttons,
    dialog_content, form_row, on_off, open_dialog, pt,
};
use hub_views::chat::first_name;
use uuid::Uuid;

use crate::{chats::Chats, faces::member_face, page::show_chat, sent::number};

/// So many faces stand beside an option, and the number says the rest.
const FACES: usize = 3;

struct PollDialog {
    chats: Entity<Chats>,
    chat: Option<Uuid>,
    /// The chats to choose from, if somebody wants a poll before they have opened one.
    among: Vec<(Uuid, SharedString)>,
    question: Entity<InputState>,
    /// There is always an empty one at the end, as long as there is room for more.
    options: Vec<Entity<InputState>>,
    several: bool,
    on_sent: Box<dyn Fn(&mut Window, &mut App)>,
    _changes: Vec<Subscription>,
}

/// Asks for the question and the options, and sends them to this chat. `question` is what somebody has written already.
pub fn ask_poll(
    chat: Uuid,
    question: SharedString,
    on_sent: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    open(Some(chat), Vec::new(), question, on_sent, window, cx);
}

/// The same for somebody who has not opened a chat yet. It asks which one, with the newest first.
pub fn new_poll(window: &mut Window, cx: &mut App) {
    let chats = Chats::of(cx);
    let is_there = |chat: &ChatView| !chat.gone && (chat.kind != ChatKind::Direct || !chat.messages.is_empty());
    let all = chats.read(cx).view().chats.iter().filter(|chat| is_there(chat));
    let among: Vec<(Uuid, SharedString)> = all.map(|chat| (chat.id, chat.title.clone().into())).collect();
    open(among.first().map(|(chat, _)| *chat), among, SharedString::default(), |_, _| {}, window, cx);
}

fn open(
    chat: Option<Uuid>,
    among: Vec<(Uuid, SharedString)>,
    question: SharedString,
    on_sent: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let here = window.window_handle();
    let on_sent = Box::new(move |_: &mut Window, cx: &mut App| {
        let _ = here.update(cx, |_, window, cx| on_sent(window, cx));
    });
    let make = move |window: &mut Window, cx: &mut App| {
        let view = cx.new(|cx| PollDialog::new(chat, among, question, on_sent, window, cx));
        let focus = view.read(cx).question.focus_handle(cx);
        Asked::focused(view, focus)
    };
    open_dialog("New poll", px(440.), make, window, cx);
}

impl PollDialog {
    fn new(
        chat: Option<Uuid>,
        among: Vec<(Uuid, SharedString)>,
        question: SharedString,
        on_sent: Box<dyn Fn(&mut Window, &mut App)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let question = cx.new(|cx| {
            let field = InputState::new(window, cx).placeholder("Such as “Pizza or tacos on Friday?”");
            field.default_value(question)
        });
        let changes = vec![cx.subscribe_in(&question, window, Self::on_change)];
        let chats = Chats::of(cx);
        let mut this =
            Self { chats, chat, among, question, options: vec![], several: false, on_sent, _changes: changes };
        this.make_room(window, cx);
        this
    }

    fn on_change(&mut self, _: &Entity<InputState>, event: &InputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            InputEvent::PressEnter { .. } => self.go_on(window, cx),
            InputEvent::Change => {
                self.make_room(window, cx);
                cx.notify();
            }
            _ => {}
        }
    }

    /// Two to begin with, and another one as soon as the last one is used.
    fn make_room(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while self.options.len() < MOST_OPTIONS
            && (self.options.len() < 2 || self.options.last().is_some_and(|last| !is_empty(last, cx)))
        {
            let words = format!("Option {}", self.options.len() + 1);
            let option = cx.new(|cx| InputState::new(window, cx).placeholder(words));
            self._changes.push(cx.subscribe_in(&option, window, Self::on_change));
            self.options.push(option);
        }
    }

    /// Enter leads to the next field that is empty, and sends the poll from the last one.
    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let all = || std::iter::once(&self.question).chain(&self.options);
        let here = all().position(|field| field.focus_handle(cx).is_focused(window)).unwrap_or(0);
        let next = all().skip(here + 1).find(|field| is_empty(field, cx)).cloned();
        match next {
            Some(next) if !is_empty(all().nth(here).unwrap_or(&self.question), cx) => {
                next.update(cx, |next, cx| next.focus(window, cx));
            }
            _ => self.send(window, cx),
        }
    }

    /// What it asks, once there is enough of it.
    fn poll(&self, cx: &App) -> Option<(String, Poll)> {
        let question = self.question.read(cx).value().trim().to_owned();
        let mut options: Vec<String> = Vec::new();
        for option in &self.options {
            let option: String = option.read(cx).value().trim().chars().take(LONGEST_OPTION).collect();
            if !option.is_empty() && !options.contains(&option) {
                options.push(option);
            }
        }
        (!question.is_empty() && options.len() > 1).then_some((question, Poll { options, several: self.several }))
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some((question, poll)), Some(chat)) = (self.poll(cx), self.chat) else { return };
        self.chats.read(cx).say(chat, Content::Text(Text::poll(question, &poll)));
        (self.on_sent)(window, cx);
        close_dialog(window, cx);
        if !self.among.is_empty() {
            cx.defer(move |cx| show_chat(chat, cx));
        }
    }
}

fn is_empty(field: &Entity<InputState>, cx: &App) -> bool {
    field.read(cx).value().trim().is_empty()
}

impl Render for PollDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let chat = (!self.among.is_empty()).then(|| {
            let titles = self.among.iter().map(|(_, title)| Picked::from(title.clone())).collect();
            let chosen = self.among.iter().position(|(chat, _)| Some(*chat) == self.chat);
            let pick = cx.listener(|this, index: &usize, _, cx| {
                this.chat = this.among.get(*index).map(|(chat, _)| *chat);
                cx.notify();
            });
            Choice::new("chat", titles, chosen).label("Chat").on_pick(move |index, window, cx| pick(&index, window, cx))
        });
        let options = self.options.iter().enumerate();
        let options = options.map(|(at, option)| {
            (("option", option.entity_id()), Field::new(option, format!("Option {}", at + 1)).bare())
        });
        let this = cx.weak_entity();
        let several = on_off("several", "Multiple answers", self.several, cx, move |several, _, cx| {
            let _ = this.update(cx, |this, cx| {
                this.several = several;
                cx.notify();
            });
        });
        let form = div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(FormGroup::new().children(chat).child(Field::new(&self.question, "Question").bare()))
            .child(FormGroup::new().title("Options").in_order("options", options))
            .child(
                FormGroup::new()
                    .child(form_row("Multiple answers", several, cx))
                    .note("Everyone in the chat can see who voted for what."),
            );
        let send = Button::new("send-poll", "Send")
            .primary()
            .disabled(self.poll(cx).is_none() || self.chat.is_none())
            .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)));
        let cancel = Button::cancel("cancel-poll").on_click(|_, window, cx| close_dialog(window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(dialog_content(form, window, cx))
            .child(dialog_buttons(send, cancel, None, cx))
    }
}

/// The options below the question, with who chose them. `on_vote` gets the place of the one that somebody clicked, and is
/// `None` where nobody can vote.
pub fn options(
    message: &Message,
    poll: &PollView,
    chat: &ChatView,
    me: Option<Address>,
    on_vote: Option<impl Fn(usize, &mut Window, &mut App) + Clone + 'static>,
    cx: &App,
) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let voters = poll.voters();
    let mine = me.map(|me| poll.chosen_by(me)).unwrap_or_default();
    let id = number(message.id);
    let rows = poll.options.iter().enumerate().map(|(at, (option, people))| {
        let who = || people.iter().filter_map(|who| chat.member(*who));
        let faces = who().take(FACES).enumerate().map(|(n, member)| {
            let face = member_face(id.wrapping_add((at * FACES + n) as u64), member, pt(18.), cx);
            div().when(n > 0, |this| this.ml(px(-6.))).child(face)
        });
        let names = who().map(|member| first_name(&member.name)).collect::<Vec<_>>().join(", ");
        let count = div().text_caption(&style).text_color(c.text_secondary).child(people.len().to_string());
        let end = div()
            .id(("voters", id.wrapping_add(at as u64)))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .child(div().flex().children(faces.collect::<Vec<_>>()))
            .child(count)
            .when(!names.is_empty(), |this| {
                this.tooltip(move |window, cx| Tooltip::new(names.clone()).build(window, cx))
            });
        let is_mine = mine.contains(&at);
        let row = FormOption::new(("option", id.wrapping_add(at as u64)), option.clone()).child(end);
        let row = if poll.several { row.ticked(is_mine) } else { row.chosen(is_mine) };
        let row = match on_vote.clone() {
            Some(vote) => row.on_click(move |_, window, cx| {
                cx.stop_propagation();
                vote(at, window, cx);
            }),
            None => row.settled(),
        };
        let share = people.len() as f32 / voters.max(1) as f32;
        let bar = div()
            .mx(px(10.))
            .h(px(4.))
            .rounded_full()
            .bg(c.control)
            .child(div().h_full().rounded_full().bg(c.accent).w(relative(share)));
        div().flex().flex_col().gap(px(2.)).child(row).child(bar)
    });
    let votes = match (voters, poll.several) {
        (0, true) => "Choose one or more".to_owned(),
        (0, false) => "No votes yet".to_owned(),
        (1, _) => "1 vote".to_owned(),
        (voters, _) => format!("{voters} votes"),
    };
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .w(px(300.))
        .max_w_full()
        .px(px(4.))
        .pb(px(10.))
        .children(rows.collect::<Vec<_>>())
        .child(div().px(px(10.)).pt(px(6.)).text_caption(&style).text_color(c.text_secondary).child(votes))
        .into_any_element()
}
