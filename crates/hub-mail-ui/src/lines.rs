//! What one conversation looks like in the list.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, FontWeight, Hsla, Pixels, Point, Role, SharedString,
    Stateful, Toggled, Window, div, px,
};
use hub_app::moments;
use hub_app::{HomeAssistant, drag_label, words::short_time};
use hub_client::protocol::mail::{Draft, DraftState, Label, Party, ThreadLine};
use hub_ui::{ActiveStyle, Icon, StyledText, high};
use hub_views::mail;
use jiff::ZonedDateTime;
use uuid::Uuid;

use crate::{ENVELOPE, labels};

/// Every line is as high as the others, so that a list of thousands scrolls as easily as a short one.
pub const HEIGHT: f32 = 84.;
/// How much of the words the tools take.
const TOOLS: f32 = 134.;
/// A draft has only one.
const DRAFT_TOOLS: f32 = 38.;

/// Conversations that somebody drags to another place.
#[derive(Clone)]
pub struct DraggedMail {
    pub threads: Vec<Uuid>,
    /// What stands next to the pointer.
    pub name: SharedString,
    /// Where the pointer took hold of them.
    pub held: Point<Pixels>,
}

impl Render for DraggedMail {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        drag_label(ENVELOPE, self.name.clone(), self.threads.len(), self.held, cx)
    }
}

pub struct Look<'a> {
    /// The addresses of whoever looks at it.
    pub mine: &'a [String],
    /// Those that say something here.
    pub labels: &'a [&'a Label],
    /// One of several that somebody picked.
    pub is_chosen: bool,
    /// Whether it says that somebody waits for an answer. Where all of them do, nobody has to.
    pub says_to_answer: bool,
    /// Among those that the person waits for, where it matters most when they hear of it.
    pub is_awaiting: bool,
}

/// What a line of the list says, whether it is a conversation or something that somebody writes.
struct Line {
    id: Uuid,
    who: SharedString,
    /// Whose picture stands in front.
    face: Party,
    subject: SharedString,
    about: SharedString,
    /// Where it says that something went wrong.
    /// The color of what it is about, if something is wrong with it.
    trouble: Option<Hsla>,
    /// Small signs in front of the time.
    signs: Vec<AnyElement>,
    time: Div,
    /// Labels and states behind the subject.
    chips: Vec<AnyElement>,
    is_new: bool,
    is_chosen: bool,
    /// What a screen reader says after everything else.
    ends: &'static str,
}

/// In this colour, if it has none of its own.
fn sign(icon: Icon, color: Option<Hsla>) -> AnyElement {
    let sign = icon.size(px(14.)).flex_none();
    color.into_iter().fold(sign, |sign, color| sign.text_color(color)).into_any_element()
}

fn read_by_assistant(id: Uuid, cx: &App) -> AnyElement {
    let words: SharedString = format!("{} marked this as read", HomeAssistant::begins(cx)).into();
    div()
        .id(("read-by-assistant", id.as_u64_pair().1))
        .flex_none()
        .child(sign(Icon::Assistant, Some(cx.style().colors.text_tertiary)))
        .tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx))
        .into_any_element()
}

fn state(words: &'static str, cx: &App) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    div()
        .flex_none()
        .px(px(7.))
        .rounded_full()
        .bg(c.waiting_background)
        .text_fine(&style)
        .text_color(c.waiting_text)
        .child(words)
        .into_any_element()
}

/// A conversation. `choose` picks it as one of several, with a click on its picture.
pub fn draw(
    line: &ThreadLine,
    look: &Look,
    now: &ZonedDateTime,
    tools: impl IntoElement,
    choose: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let style = cx.style();
    let c = &style.colors;
    let face = line.people.iter().rfind(|party| !mail::is_mine(party, look.mine)).or(line.people.last());
    // When it comes back says more than when it came.
    let caption = || div().flex_none().text_caption(&style);
    let reminder = line.reminder.as_ref();
    let reminded = reminder.filter(|reminder| look.is_awaiting && !reminder.is_due).map(|reminder| reminder.at);
    let time = match line.snoozed_until.or(reminded) {
        Some(until) => caption().text_color(c.accent_text).child(moments::said_of(until)),
        None => caption().child(short_time(line.at, now)),
    };
    let is_due = reminder.is_some_and(|reminder| reminder.is_due);
    // What they had asked says more there than what the others last said.
    let awaits = reminder.filter(|_| is_due || look.is_awaiting).and_then(|reminder| reminder.why.clone());
    let state = match line {
        _ if is_due => Some(state("No reply yet", cx)),
        _ if line.is_back => Some(state("Snoozed", cx)),
        _ if line.to_answer && look.says_to_answer => Some(state("Needs reply", cx)),
        _ => None,
    };
    let chips = look.labels.iter().take(2).map(|label| labels::chip(label, cx).into_any_element());
    let signs = [
        // Where the orange dot was, there is nothing now, so this says who has read it.
        line.read_by_assistant.then(|| read_by_assistant(line.id, cx)),
        line.is_doubtful.then(|| sign(Icon::Warning, Some(c.critical))),
        line.has_files.then(|| sign(Icon::Attach, Some(c.text_tertiary))),
        line.to_remember.then(|| sign(Icon::Calendar, None)),
        (reminder.is_some() && !is_due).then(|| sign(Icon::Bell, Some(c.text_tertiary))),
        line.muted.then(|| sign(Icon::Named("mute"), Some(c.text_tertiary))),
        line.flagged.then(|| sign(Icon::Named("flag"), None)),
    ];
    let count = (line.mails > 1).then(|| caption().text_color(c.text_tertiary).child(line.mails.to_string()));
    let shown = Line {
        id: line.id,
        who: mail::people(&line.people, look.mine).into(),
        face: face.cloned().unwrap_or_else(|| Party::new("", "")),
        subject: mail::subject(&line.subject).into(),
        about: awaits.or(line.gist.clone()).unwrap_or_else(|| line.beginning.clone()).into(),
        trouble: None,
        signs: signs.into_iter().flatten().collect(),
        time,
        chips: chips.chain(state).collect(),
        is_new: line.unread,
        is_chosen: look.is_chosen,
        ends: match line {
            _ if line.is_doubtful => ". Suspicious",
            _ if line.read_by_assistant => ". Marked as read by the assistant",
            _ => "",
        },
    };
    lay(shown, count, tools, TOOLS, choose, cx)
}

/// Something that somebody writes, or that waits for the time they chose for it.
pub fn draft(
    draft: &Draft,
    is_chosen: bool,
    now: &ZonedDateTime,
    tools: impl IntoElement,
    choose: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let style = cx.style();
    let c = &style.colors;
    let content = &draft.content;
    let caption = || div().flex_none().text_caption(&style);
    let time = match draft.state {
        DraftState::Waiting { until, .. } => caption().text_color(c.accent_text).child(moments::said_of(until)),
        _ => caption().child(short_time(draft.changed_at, now)),
    };
    let trouble = match &draft.state {
        DraftState::Failed { .. } => Some(c.critical),
        DraftState::Waiting { problem: Some(_), .. } => Some(c.waiting_text),
        _ => None,
    };
    let about = match &draft.state {
        DraftState::Failed { reason } => format!("Not sent. {reason}"),
        DraftState::Waiting { problem: Some(reason), .. } => format!("Not sent yet. {reason}"),
        DraftState::Sending => "Sending…".to_owned(),
        _ => hub_format::to_plain(&content.text).split_whitespace().take(24).collect::<Vec<_>>().join(" "),
    };
    let signs = [
        draft.by_ai.then(|| sign(Icon::Assistant, None)),
        (!draft.files.is_empty()).then(|| sign(Icon::Attach, Some(c.text_tertiary))),
    ];
    let shown = Line {
        id: draft.id,
        who: match content.to.is_empty() {
            true => "No recipient".into(),
            false => format!("To {}", mail::people(&content.to, &[])).into(),
        },
        face: content.to.first().cloned().unwrap_or_else(|| Party::new("", "")),
        subject: mail::subject(&content.subject).into(),
        about: about.into(),
        trouble,
        signs: signs.into_iter().flatten().collect(),
        time,
        chips: Vec::new(),
        is_new: false,
        is_chosen,
        ends: "",
    };
    lay(shown, None, tools, DRAFT_TOOLS, choose, cx)
}

fn lay(
    line: Line,
    count: Option<Div>,
    tools: impl IntoElement,
    tools_width: f32,
    choose: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let style = cx.style();
    let c = &style.colors;
    let Line { id, who, face, subject, about, trouble, signs, time, chips, is_new, is_chosen, ends } = line;
    let weight = if is_new { FontWeight::SEMIBOLD } else { FontWeight::NORMAL };
    let group = SharedString::from(id.to_string());
    let avatar = match is_chosen {
        true => div()
            .flex()
            .items_center()
            .justify_center()
            .size(px(36.))
            .rounded_full()
            .bg(c.accent_ground)
            .child(Icon::Check.size(px(18.)).text_color(c.on_accent))
            .into_any_element(),
        false => crate::who::avatar(&face, px(36.)).into_any_element(),
    };
    let ink = trouble.unwrap_or(c.text_secondary);
    let subject_line =
        || div().flex_1().min_w_0().truncate().text_body(&style).font_weight(weight).child(subject.clone());
    let about_line = || div().truncate().text_body(&style).text_color(ink).child(about.clone());
    let row = div().id(ElementId::Uuid(id)).group(group.clone()).aria_label(format!("{who}. {subject}. {about}{ends}"));
    let below = div()
        .relative()
        .child(
            div()
                .group_hover(group.clone(), |this| this.invisible())
                .child(div().flex().items_center().gap(px(6.)).child(subject_line()).children(chips))
                .child(about_line()),
        )
        // While the pointer is over it, the tools stand there, and the words end before them.
        .child(
            div()
                .absolute()
                .inset_0()
                .pr(px(tools_width))
                .invisible()
                .group_hover(group.clone(), |this| this.visible())
                .child(div().flex().child(subject_line()))
                .child(about_line()),
        );
    let row = row
        .relative()
        .flex()
        .items_start()
        .gap(px(12.))
        .w_full()
        .h(high(HEIGHT) - px(2.))
        .pl(px(14.))
        .pr(px(12.))
        .pt(px(10.));
    row
        // What is new has the one orange thing in the row.
        .when(is_new, |this| {
            this.child(div().absolute().left(px(4.)).top(px(24.)).size(px(7.)).rounded_full().bg(c.accent))
        })
        .child(
            div()
                .id("choose")
                .role(Role::CheckBox)
                .aria_label("Select")
                .aria_toggled(if is_chosen { Toggled::True } else { Toggled::False })
                .flex_none()
                .pt(px(1.))
                .relative()
                .on_click(choose)
                .child(avatar)
                .when(!is_chosen, |this| {
                    this.child(
                        div()
                            .absolute()
                            .top(px(1.))
                            .left_0()
                            .size(px(36.))
                            .rounded_full()
                            .bg(c.flyout)
                            .border_2()
                            .border_color(c.accent)
                            .invisible()
                            .hover(|this| this.visible()),
                    )
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(div().flex_1().min_w_0().truncate().text_body(&style).font_weight(weight).child(who))
                        .children(count)
                        .children(signs)
                        .child(time),
                )
                .child(below),
        )
        .child(
            div()
                .absolute()
                .right(px(8.))
                .bottom(px(9.))
                .invisible()
                .group_hover(group, |this| this.visible())
                .child(tools),
        )
}
