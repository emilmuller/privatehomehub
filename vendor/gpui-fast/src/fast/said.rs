//! Text speaks for itself.
//!
//! gpui tells assistive technology only about elements with an id and a role,
//! so a plain `child("hello")` reached no screen reader. With this, every text
//! that is laid out in a window says itself, as [`say`] is called where text
//! is prepainted.
//!
//! What becomes of it depends on what it is in. In a page it is a node of its
//! own, a label. A button, a link or another control is one thing for whoever
//! listens, so its text gets no node: it is the name of the control, or its
//! description if it has a name that says something else ([`Speaks::Alone`]).
//! A row of a list is read as a whole when somebody gets there, and can be
//! looked at piece by piece too, so it has both ([`Speaks::Whole`]).
//!
//! A text has no id, so its node gets one from where it is: the ids around it
//! and a number. Drawing a stretch again from the last frame (see
//! [`crate::fast::a11y`]) says its texts again, through the same function and
//! with the ids they had.
//!
//! [`Window::announce`] is for what somebody should hear right away, wherever
//! they are in the window.

use crate::{
    Bounds, FocusHandle, Pixels, Point, SharedString, Window,
    fast::a11y::{A11yLog, Op},
    window::a11y::A11yNodeBuilder,
};
use accesskit::{Live, Node, NodeId, Role};
use gpui_scheduler::Instant;
use gpui_util::collections::{FxHashMap, FxHasher};
use smallvec::SmallVec;
use std::{
    hash::{Hash as _, Hasher as _},
    mem,
    time::Duration,
};

/// How something speaks for the text in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Speaks {
    /// It is one thing, such as a button. Its text has no nodes.
    Alone,
    /// It is one too, and what it's called says everything about it, such as
    /// what is in a picture. The initials that are drawn in it add nothing.
    ByName,
    /// It is read as one, such as the row of a list, and its text can be read
    /// piece by piece as well.
    Whole,
}

impl Speaks {
    fn of(role: Role) -> Option<Self> {
        Some(match role {
            Role::Button
            | Role::DefaultButton
            | Role::DisclosureTriangle
            | Role::Link
            | Role::CheckBox
            | Role::Switch
            | Role::RadioButton
            | Role::Tab
            | Role::MenuItem
            | Role::MenuItemCheckBox
            | Role::MenuItemRadio
            | Role::ListBoxOption
            | Role::MenuListOption
            | Role::ComboBox
            | Role::EditableComboBox
            | Role::TextInput
            | Role::MultilineTextInput
            | Role::SearchInput
            | Role::DateInput
            | Role::DateTimeInput
            | Role::WeekInput
            | Role::MonthInput
            | Role::TimeInput
            | Role::EmailInput
            | Role::NumberInput
            | Role::PasswordInput
            | Role::PhoneNumberInput
            | Role::UrlInput
            | Role::Slider
            | Role::SpinButton
            | Role::ScrollBar
            | Role::Splitter
            | Role::ProgressIndicator
            | Role::Meter
            | Role::ColorWell
            | Role::Label
            | Role::Heading
            | Role::Status
            | Role::Alert
            | Role::Tooltip => Self::Alone,
            Role::Image | Role::Canvas | Role::SvgRoot | Role::Math => Self::ByName,
            Role::ListItem | Role::TreeItem | Role::Row | Role::Article | Role::Comment => {
                Self::Whole
            }
            _ => return None,
        })
    }
}

/// Whether what something of this role says is part of what the row around it
/// says. What can be done with a row, such as its buttons, isn't.
fn is_said_by_row(role: Role) -> bool {
    matches!(
        role,
        Role::Label
            | Role::Heading
            | Role::Status
            | Role::Alert
            | Role::Link
            | Role::Image
            | Role::Canvas
            | Role::SvgRoot
            | Role::Math
    )
}

/// A text of a frame, to say it again when its place is drawn again.
#[derive(Clone, Debug)]
pub(crate) struct Said {
    text: SharedString,
    /// The ids around it.
    scope: u64,
    /// The node it has, if it has one.
    id: Option<NodeId>,
    bounds: Bounds<Pixels>,
}

/// What a node that speaks for the text in it says by itself.
#[derive(Clone, Debug, Default)]
pub(crate) struct Speaker {
    label: Option<SharedString>,
    description: Option<SharedString>,
}

/// One of them that is open, and the texts in it so far.
struct Open {
    /// How many nodes are open with it.
    depth: usize,
    speaks: Speaks,
    /// Where it is among the frame's speakers.
    at: usize,
    /// Whether it is drawn from an earlier frame, so its node already says what
    /// the text in it said then.
    again: bool,
    texts: SmallVec<[SharedString; 4]>,
    /// What its buttons are called, for a row that says nothing else.
    controls: SmallVec<[SharedString; 2]>,
}

/// What a window's texts say. Lives in the log of its accessibility tree.
#[derive(Default)]
pub(crate) struct Saying {
    pub(crate) texts: Vec<Said>,
    pub(crate) previous_texts: Vec<Said>,
    pub(crate) speakers: Vec<Speaker>,
    pub(crate) previous_speakers: Vec<Speaker>,
    open: Vec<Open>,
    /// How many texts got an id from the ids around them.
    numbers: FxHashMap<u64, u32>,
    /// How many elements that aren't there for anybody are open.
    hidden: usize,
    announced: Announced,
}

impl Saying {
    pub(crate) fn begin_frame(&mut self) {
        self.texts.clear();
        self.speakers.clear();
        self.open.clear();
        self.numbers.clear();
        self.hidden = 0;
    }

    pub(crate) fn end_frame(&mut self) {
        mem::swap(&mut self.texts, &mut self.previous_texts);
        mem::swap(&mut self.speakers, &mut self.previous_speakers);
        self.texts.clear();
        self.speakers.clear();
    }
}

/// Where the texts of a frame stand, to forget those of a prepaint that failed.
pub(crate) struct SayingCheckpoint {
    texts: usize,
    speakers: usize,
    open: SmallVec<[(usize, usize); 4]>,
    hidden: usize,
}

pub(crate) fn checkpoint(saying: &Saying) -> SayingCheckpoint {
    SayingCheckpoint {
        texts: saying.texts.len(),
        speakers: saying.speakers.len(),
        open: saying
            .open
            .iter()
            .map(|open| (open.texts.len(), open.controls.len()))
            .collect(),
        hidden: saying.hidden,
    }
}

pub(crate) fn rollback(saying: &mut Saying, checkpoint: SayingCheckpoint) {
    saying.texts.truncate(checkpoint.texts);
    saying.speakers.truncate(checkpoint.speakers);
    saying.open.truncate(checkpoint.open.len());
    for (open, (texts, controls)) in saying.open.iter_mut().zip(checkpoint.open) {
        open.texts.truncate(texts);
        open.controls.truncate(controls);
    }
    // The next text looks for the first id that is free, as without the failed prepaint.
    saying.numbers.clear();
    saying.hidden = checkpoint.hidden;
}

/// Whether there is something in `text` to say. What only parts one text from
/// the next, such as a dot, is for the eyes.
fn says_something(text: &str) -> bool {
    text.chars().any(|letter| {
        !letter.is_whitespace()
            && !letter.is_control()
            && !matches!(
                letter,
                '·' | '•' | '|' | '›' | '‹' | '/' | '–' | '—' | '-' | '\u{200b}'..='\u{200f}' | '\u{feff}'
            )
    })
}

/// Tells assistive technology about a text at `bounds`, where the element
/// being prepainted is.
#[inline]
pub(crate) fn say(window: &mut Window, text: &SharedString, bounds: Bounds<Pixels>) {
    if window.a11y.is_active() {
        say_now(window, text, bounds);
    }
}

#[inline(never)]
fn say_now(window: &mut Window, text: &SharedString, bounds: Bounds<Pixels>) {
    // An element can also be prepainted without a frame.
    if window.a11y.nodes.ids_stack.is_empty() || !says_something(text) {
        return;
    }
    let mut hasher = FxHasher::default();
    window.element_id_stack.hash().hash(&mut hasher);
    let said = Said {
        text: text.clone(),
        scope: hasher.finish(),
        id: None,
        bounds,
    };
    say_at(window, said, Point::default());
}

/// Says a text, also one that an earlier frame said `delta` from here.
pub(crate) fn say_at(window: &mut Window, mut said: Said, delta: Point<Pixels>) {
    said.bounds.origin += delta;
    let scale = window.scale_factor();
    let nodes = &mut window.a11y.nodes;
    let hidden = nodes.fast.saying.hidden > 0;
    let has_node = !hidden
        && match nodes.fast.saying.open.last_mut() {
            Some(open) => {
                open.texts.push(said.text.clone());
                open.speaks == Speaks::Whole
            }
            None => true,
        };
    said.id = has_node.then(|| {
        let id = free_id(nodes, &said);
        let mut node = Node::new(Role::Label);
        node.set_value(said.text.to_string());
        let (from, to) = (said.bounds.origin, said.bounds.bottom_right());
        node.set_bounds(accesskit::Rect {
            x0: (from.x.0 * scale) as f64,
            y0: (from.y.0 * scale) as f64,
            x1: (to.x.0 * scale) as f64,
            y1: (to.y.0 * scale) as f64,
        });
        nodes.push_text(id, node);
        id
    });
    let log = &mut nodes.fast;
    A11yLog::log(log, Op::Text(log.saying.texts.len()));
    log.saying.texts.push(said);
}

/// The id a text had in the last frame, or the first one after those that the
/// texts beside it have.
fn free_id(nodes: &mut A11yNodeBuilder, said: &Said) -> NodeId {
    if let Some(id) = said.id
        && !nodes.seen_ids.contains(&id)
    {
        return id;
    }
    let number = nodes.fast.saying.numbers.entry(said.scope).or_default();
    loop {
        let mut hasher = FxHasher::default();
        ("text", said.scope, *number).hash(&mut hasher);
        *number += 1;
        let id = NodeId(hasher.finish());
        if !nodes.seen_ids.contains(&id) {
            return id;
        }
    }
}

/// Notes that `node` was opened as the innermost of `depth` nodes, if it speaks
/// for the text in it. `again` is what it says by itself, if it is drawn from
/// an earlier frame.
pub(crate) fn opened(log: &mut A11yLog, depth: usize, role: Role, again: Option<Speaker>) {
    let Some(speaks) = Speaks::of(role) else {
        return;
    };
    let at = log.saying.speakers.len();
    log.saying.open.push(Open {
        depth,
        speaks,
        at,
        again: again.is_some(),
        texts: SmallVec::new(),
        controls: SmallVec::new(),
    });
    log.saying.speakers.push(again.unwrap_or_default());
    A11yLog::log(log, Op::Speaker(at, role));
}

/// Lets the innermost of `depth` nodes say what the text in it said, before it
/// is finished.
pub(crate) fn closes(log: &mut A11yLog, depth: usize, node: &mut Node) {
    let saying = &mut log.saying;
    if saying.open.last().is_none_or(|open| open.depth != depth) {
        return;
    }
    let (Some(open), hidden) = (saying.open.pop(), saying.hidden > 0) else {
        return;
    };
    let Some(speaker) = saying.speakers.get_mut(open.at) else {
        return;
    };
    if !open.again {
        let own = |words: Option<&str>| words.map(|words| SharedString::from(words.to_owned()));
        speaker.label = own(node.label());
        speaker.description = own(node.description());
    }
    let is_silent = open.speaks == Speaks::Whole
        && open.texts.is_empty()
        && speaker.label.is_none()
        && speaker.description.is_none();
    let texts = if is_silent {
        &open.controls[..]
    } else {
        &open.texts
    };
    speaker.speak(open.speaks, texts, node);
    if !hidden
        && !node.is_hidden()
        && let Some(around) = saying.open.last_mut()
        && let Some(words) = node.label().or(node.value())
    {
        let words = words.to_owned().into();
        match is_said_by_row(node.role()) {
            true => around.texts.push(words),
            false => around.controls.push(words),
        }
    }
}

impl Speaker {
    /// Without a name, the texts are the name. Otherwise, what the name doesn't
    /// say is the description.
    fn speak(&self, speaks: Speaks, texts: &[SharedString], node: &mut Node) {
        // A label is called what its value says.
        let named = self.label.is_some() || (node.role() == Role::Label && node.value().is_some());
        let mut rest = String::new();
        if !(named && speaks == Speaks::ByName) {
            let known = [
                self.label.as_deref(),
                self.description.as_deref(),
                node.value(),
                node.placeholder(),
            ];
            let known: SmallVec<[String; 4]> = known.into_iter().flatten().map(plain).collect();
            let mut before = String::new();
            for text in texts {
                let words = plain(text);
                if words != before && !known.iter().any(|known| contains(known, &words)) {
                    add(&mut rest, text);
                    before = words;
                }
            }
        }
        let mut label = self.label.as_deref().unwrap_or_default().to_owned();
        let mut description = self.description.as_deref().unwrap_or_default().to_owned();
        add(if named { &mut description } else { &mut label }, &rest);
        if label.is_empty() {
            node.clear_label();
        } else {
            node.set_label(label);
        }
        if description.is_empty() {
            node.clear_description();
        } else {
            node.set_description(description);
        }
    }
}

/// `text` as it's compared with others: in small letters, on one line.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(word.chars().flat_map(char::to_lowercase));
    }
    out
}

/// Whether `known` already says `words`. A short word, such as the number of
/// new messages, is only the same as another one: the 2 of “Room 2” says
/// nothing about it.
fn contains(known: &str, words: &str) -> bool {
    if words.chars().nth(2).is_none() && words.contains(char::is_alphanumeric) {
        return known == words;
    }
    let ends = |letter: Option<char>| letter.is_none_or(|letter| !letter.is_alphanumeric());
    known.match_indices(words).any(|(at, _)| {
        ends(known[..at].chars().next_back()) && ends(known[at + words.len()..].chars().next())
    })
}

/// Adds `text` to `all` on the same line, with a pause between the two, and
/// where a line of it ends.
fn add(all: &mut String, text: &str) {
    let words = text
        .lines()
        .flat_map(|line| line.split_whitespace().enumerate());
    for (at, word) in words {
        let pause = all.chars().next_back().is_some_and(|last| {
            at == 0 && (last.is_alphanumeric() || matches!(last, ')' | '"' | '”' | '%'))
        });
        if pause {
            all.push(',');
        }
        if !all.is_empty() {
            all.push(' ');
        }
        all.push_str(word);
    }
}

/// Says nothing of what an element contains, if `hidden`, until
/// [`end_hidden`].
#[inline]
pub(crate) fn begin_hidden(window: &mut Window, hidden: bool) {
    if hidden && window.a11y.is_active() {
        set_hidden(&mut window.a11y.nodes.fast, true);
    }
}

#[inline]
pub(crate) fn end_hidden(window: &mut Window, hidden: bool) {
    if hidden && window.a11y.is_active() {
        set_hidden(&mut window.a11y.nodes.fast, false);
    }
}

pub(crate) fn set_hidden(log: &mut A11yLog, hidden: bool) {
    let count = &mut log.saying.hidden;
    *count = if hidden { *count + 1 } else { count.saturating_sub(1) };
    A11yLog::log(log, Op::Hidden(hidden));
}

/// How soon what an element of this role says is read aloud when it is new or
/// changes, as on the web.
pub(crate) fn live(role: Role) -> Option<Live> {
    match role {
        Role::Status => Some(Live::Polite),
        Role::Alert => Some(Live::Assertive),
        _ => None,
    }
}

/// What was announced a moment ago. It stays in the tree until every screen
/// reader has asked for it.
#[derive(Default)]
struct Announced {
    texts: Vec<(NodeId, SharedString, Instant)>,
    count: u64,
}

/// For how long.
const STAYS: Duration = Duration::from_secs(10);

impl Window {
    /// Puts `focus` in the order of the Tab key where the element being painted
    /// is, instead of where the element that tracks it is. A list that keeps the
    /// focus itself does this in its selected row, so that the Tab key goes on
    /// from there to what is in the row.
    pub fn insert_tab_stop(&mut self, focus: &FocusHandle) {
        self.invalidator.debug_assert_paint();
        self.next_frame.tab_stops.insert(focus);
    }

    /// Tells assistive technology about something that isn't text for gpui,
    /// such as words in a picture or a drawing. `bounds` is where it is. Call it
    /// in the prepaint of an element.
    ///
    /// Text elements do this by themselves.
    pub fn say(&mut self, text: impl Into<SharedString>, bounds: Bounds<Pixels>) {
        if self.a11y.is_active() {
            say_now(self, &text.into(), bounds);
        }
    }

    /// Has a screen reader read `text` aloud once it has finished what it says
    /// at the moment, wherever somebody is in the window. It shows nothing.
    ///
    /// It is for what somebody who sees the window notices by itself, such as a
    /// new message in the chat they have open.
    pub fn announce(&mut self, text: impl Into<SharedString>) {
        let text = text.into();
        if !self.a11y.is_active() || !says_something(&text) {
            return;
        }
        let announced = &mut self.a11y.nodes.fast.saying.announced;
        announced.count += 1;
        let mut hasher = FxHasher::default();
        ("announced", announced.count).hash(&mut hasher);
        let id = NodeId(hasher.finish());
        announced.texts.push((id, text, Instant::now()));
        crate::fast::retained::draw_next_frame(self);
    }
}

/// Adds what was announced to a frame's tree, at its end. It isn't part of the
/// log, because no element stands for it.
pub(crate) fn add_announced(nodes: &mut A11yNodeBuilder) {
    let announced = &mut nodes.fast.saying.announced.texts;
    announced.retain(|(_, _, since)| since.elapsed() < STAYS);
    let announced = announced.clone();
    for (id, text, _) in announced {
        let mut node = Node::new(Role::Label);
        node.set_value(text.to_string());
        node.set_live(Live::Polite);
        nodes.push_text(id, node);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spoken(label: Option<&str>, description: Option<&str>, texts: &[&str]) -> Node {
        let speaker = Speaker {
            label: label.map(|label| label.to_owned().into()),
            description: description.map(|words| words.to_owned().into()),
        };
        let texts: Vec<SharedString> = texts.iter().map(|text| (*text).to_owned().into()).collect();
        let mut node = Node::new(Role::Button);
        speaker.speak(Speaks::Alone, &texts, &mut node);
        node
    }

    #[test]
    fn what_has_no_name_is_called_what_is_in_it() {
        let node = spoken(None, None, &["Show more", "3"]);
        assert_eq!(node.label(), Some("Show more, 3"));
        assert_eq!(node.description(), None);
    }

    #[test]
    fn a_description_says_what_the_name_does_not() {
        let node = spoken(Some("Open plan.pdf"), None, &["plan.pdf", "240 KB"]);
        assert_eq!(node.label(), Some("Open plan.pdf"));
        assert_eq!(node.description(), Some("240 KB"));

        let node = spoken(Some("Reply"), Some("Ctrl+R"), &["reply", "Ctrl+R"]);
        assert_eq!(node.description(), Some("Ctrl+R"));

        let node = spoken(Some("Alice"), None, &["Alice", "Are you  coming?", "14:05"]);
        assert_eq!(node.description(), Some("Are you coming? 14:05"));
    }

    #[test]
    fn a_number_in_the_name_is_not_the_number_beside_it() {
        let node = spoken(Some("Room 2"), None, &["Room 2", "2"]);
        assert_eq!(node.description(), Some("2"));
        assert!(contains("open the plan", "plan"));
        assert!(!contains("open the plane", "plan"));
        assert!(contains("❤️ from alice", "❤️"));
    }

    #[test]
    fn a_new_line_is_a_pause() {
        let mut all = String::new();
        add(&mut all, "Jul\nHeating: 120 kWh");
        add(&mut all, "Is it cold?\nYes");
        assert_eq!(all, "Jul, Heating: 120 kWh, Is it cold? Yes");
    }

    #[test]
    fn a_dot_between_two_texts_is_for_the_eyes() {
        assert!(!says_something(" · "));
        assert!(!says_something("—"));
        assert!(says_something("❤️"));
        assert!(says_something("a - b"));
        assert!(says_something("?"));
    }
}
