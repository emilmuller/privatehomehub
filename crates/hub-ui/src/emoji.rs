//! Emoji as pictures, sharp and the same on every system, and picking one by looking or by searching. People also choose
//! them as icons for their own things, see [`IconChoice`](crate::IconChoice).

use std::{ops::Range, rc::Rc, sync::LazyLock};

use gpui_kit::component::input::{InputEvent, InputState, MoveDown, MoveLeft, MoveRight, MoveUp};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, Pixels, Role, ScrollStrategy,
    SharedString, StyleRefinement, Styled, Subscription, UniformListScrollHandle, Window, div, img, px, uniform_list,
};
use hub_emoji::{Emoji, Group, Languages};
use jiff::tz::TimeZone;

use crate::{
    ActiveStyle, Button, Field, Icon, Kind, StyledText,
    icon::{SizedIcon, painted},
    only_said,
};

/// From this size on, the drawings of our own have colors.
const COLORED: Pixels = px(20.);

/// One emoji as a picture. Anything else shows nothing. The weather looks as it does everywhere else in the app.
#[derive(IntoElement)]
pub struct Picture {
    emoji: Option<&'static Emoji>,
    ours: Option<Icon>,
    size: Pixels,
    grown: f32,
    is_grey: bool,
    style: StyleRefinement,
}

impl Picture {
    pub fn new(emoji: &str) -> Self {
        Self { ours: our_own(emoji), ..Self::as_sent(emoji) }
    }

    /// Exactly as others see it, for where people choose what to send.
    pub fn as_sent(emoji: &str) -> Self {
        Self {
            emoji: hub_emoji::find(emoji),
            ours: None,
            size: px(16.),
            grown: 1.,
            is_grey: false,
            style: StyleRefinement::default(),
        }
    }

    /// It is drawn for exactly this size. Below 12, nobody can tell what it is.
    pub fn size(mut self, size: Pixels) -> Self {
        self.size = size;
        self
    }

    /// How much of its size it has, while it grows into its place.
    pub fn grown(mut self, part: f32) -> Self {
        self.grown = part;
        self
    }

    /// Without its colors, for where everything is white, such as a pane on Home over a photo.
    pub fn grey(mut self, is_grey: bool) -> Self {
        self.is_grey = is_grey;
        self
    }
}

/// What somebody wrote with nothing but emoji, large.
pub fn emoji_row<'a>(all: impl IntoIterator<Item = &'a str>, size: Pixels) -> Div {
    let (all, words): (Vec<_>, Vec<_>) =
        all.into_iter().map(|emoji| (Picture::as_sent(emoji).size(size), emoji)).unzip();
    div().relative().flex().items_center().gap(size * 0.1).children(all).child(only_said(words.join(" ")))
}

impl Styled for Picture {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Picture {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { emoji, ours, size, grown, is_grey, style } = self;
        let scale = window.scale_factor();
        let pixels = (f32::from(size) * scale).round() as u32;
        let content = emoji.filter(|_| pixels > 0).map(|emoji| {
            if let Some(ours) = ours {
                // Beside other emoji it has colors as well, if it is large enough for them.
                let ours = ours.size(size);
                let ours = if is_grey { ours.plain() } else { ours.when(size >= COLORED, SizedIcon::painted) };
                return ours.into_any_element();
            }
            let on_dark = cx.style().dark;
            let draw = || if on_dark { hub_emoji::svg_on_dark(emoji, pixels) } else { hub_emoji::svg(emoji, pixels) };
            match painted(emoji.as_str(), pixels, on_dark, draw, cx) {
                Some(image) => img(image).size(px(pixels as f32 / scale * grown)).grayscale(is_grey).into_any_element(),
                // Newer than our pictures, so the system draws it.
                None => div().text_emoji(size).text_as_sign(0.84, size).child(emoji.as_str()).into_any(),
            }
        });
        let mut place = div().flex_none();
        place.style().refine(&style);
        place.size(size).children(content)
    }
}

/// The icon that we have drawn for the same weather.
fn our_own(emoji: &str) -> Option<Icon> {
    Some(Icon::Named(match emoji.trim_end_matches('\u{fe0f}') {
        "☀" => "sun",
        "🌤" | "⛅" => "weather",
        "☁" => "cloud",
        "🌦" => "showers",
        "🌧" => "rain",
        "🌨" => "snowfall",
        "⛈" => "storm",
        "🌫" => "fog",
        _ => return None,
    }))
}

/// The languages this person writes in.
pub fn languages() -> &'static Languages {
    static LANGUAGES: LazyLock<Languages> =
        LazyLock::new(|| Languages::of(&sys_locale::get_locale().unwrap_or_default(), TimeZone::system().iana_name()));
    &LANGUAGES
}

const COLUMNS: usize = 9;
const CELL: f32 = 36.;
const LINES: f32 = 7.;

pub struct EmojiPicker {
    search: Entity<InputState>,
    /// What fits best where it is picked for. It comes first.
    suggested: Vec<&'static Emoji>,
    /// The words on a button for having none at all, where that is possible.
    without: Option<SharedString>,
    lines: Rc<Vec<Line>>,
    /// Where the arrow keys are: the line, and the place in it.
    at: Option<(usize, usize)>,
    scroll: UniformListScrollHandle,
    _typing: Subscription,
}

pub struct PickedEmoji(pub &'static str);

impl EventEmitter<PickedEmoji> for EmojiPicker {}

/// Somebody wants to have none.
pub struct PickedNone;

impl EventEmitter<PickedNone> for EmojiPicker {}

#[derive(Clone)]
enum Line {
    Name(&'static str),
    Some(Vec<&'static Emoji>),
}

fn group_name(group: Group) -> (&'static str, &'static str) {
    match group {
        Group::SmileysAndEmotion => ("Smileys", "😀"),
        Group::PeopleAndBody => ("People", "👋"),
        Group::AnimalsAndNature => ("Nature", "🦊"),
        Group::FoodAndDrink => ("Food", "🍓"),
        Group::TravelAndPlaces => ("Travel and places", "🏡"),
        Group::Activities => ("Activities", "⚽"),
        Group::Objects => ("Objects", "💡"),
        Group::Symbols => ("Symbols", "💛"),
        Group::Flags => ("Flags", "🏁"),
    }
}

fn lines_of(emojis: Vec<&'static Emoji>) -> impl Iterator<Item = Line> {
    let lines: Vec<_> = emojis.chunks(COLUMNS).map(|chunk| Line::Some(chunk.to_vec())).collect();
    lines.into_iter()
}

/// All of them, with the group that begins at a line.
static ALL: LazyLock<(Vec<Line>, Vec<(Group, usize)>)> = LazyLock::new(|| {
    let (mut lines, mut groups) = (Vec::new(), Vec::new());
    for group in Group::iter() {
        groups.push((group, lines.len()));
        lines.push(Line::Name(group_name(group).0));
        lines.extend(lines_of(group.emojis().filter(|emoji| hub_emoji::has_picture(emoji)).collect()));
    }
    (lines, groups)
});

impl EmojiPicker {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let typing = cx.subscribe(&search, |this, _, event, cx| match event {
            InputEvent::Change => this.fill(cx),
            InputEvent::PressEnter { .. } => {
                let first = this.lines.iter().find_map(|line| match line {
                    Line::Some(emojis) => emojis.first(),
                    Line::Name(_) => None,
                });
                let chosen = this.at.and_then(|(line, column)| match this.lines.get(line)? {
                    Line::Some(emojis) => emojis.get(column),
                    Line::Name(_) => None,
                });
                // Without a word, somebody has to point at one first.
                let is_empty = this.search.read(cx).value().trim().is_empty();
                if let Some(emoji) = chosen.or(first.filter(|_| !is_empty)) {
                    cx.emit(PickedEmoji(emoji.as_str()));
                }
            }
            _ => {}
        });
        let mut picker = Self {
            search,
            suggested: Vec::new(),
            without: None,
            lines: Rc::default(),
            at: None,
            scroll: UniformListScrollHandle::new(),
            _typing: typing,
        };
        picker.fill(cx);
        picker
    }

    /// Begins anew, with what fits best at the top.
    pub fn start_with(&mut self, suggested: Vec<&'static Emoji>, window: &mut Window, cx: &mut Context<Self>) {
        self.suggested = suggested;
        self.search.update(cx, |search, cx| search.set_value("", window, cx));
        self.fill(cx);
    }

    /// Offers to have none, with these words.
    pub fn offer_none(&mut self, words: Option<SharedString>) {
        self.without = words;
    }

    fn fill(&mut self, cx: &mut Context<Self>) {
        let words = self.search.read(cx).value().trim().to_owned();
        self.lines = Rc::new(if !words.is_empty() {
            let mut found = hub_emoji::search(&words, languages());
            found.truncate(COLUMNS * 12);
            lines_of(found).collect()
        } else {
            let mut lines = Vec::new();
            if !self.suggested.is_empty() {
                lines.push(Line::Name("Suggested"));
                lines.extend(lines_of(self.suggested.iter().copied().take(COLUMNS).collect()));
            }
            lines.extend(ALL.0.iter().cloned());
            lines
        });
        self.at = None;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    /// Moves to the next one in a direction. Lines with a name are skipped.
    fn step(&mut self, down: isize, right: isize, cx: &mut Context<Self>) {
        let is_full = |line: usize| matches!(self.lines.get(line), Some(Line::Some(_)));
        let next = |from: isize, by: isize| {
            let mut line = from;
            while (0..self.lines.len() as isize).contains(&line) && !is_full(line as usize) {
                line += by;
            }
            usize::try_from(line).ok().filter(|line| is_full(*line))
        };
        let width = |line: usize| match &self.lines[line] {
            Line::Some(emojis) => emojis.len(),
            Line::Name(_) => 0,
        };
        let to = match self.at {
            None => next(0, 1).map(|line| (line, 0)),
            Some((line, column)) if down != 0 => {
                next(line as isize + down, down).map(|line| (line, column.min(width(line) - 1)))
            }
            Some((line, column)) => match column as isize + right {
                -1 => next(line as isize - 1, -1).map(|line| (line, width(line) - 1)),
                to if to as usize >= width(line) => next(line as isize + 1, 1).map(|line| (line, 0)),
                to => Some((line, to as usize)),
            },
        };
        // Up from the first one leads back to the words.
        self.at = to.or(self.at.filter(|_| down >= 0));
        if let Some((line, _)) = self.at {
            self.scroll.scroll_to_item(line, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn draw_lines(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let style = cx.style();
        let c = &style.colors;
        let lines = self.lines.clone();
        range
            .filter_map(|index| Some((index, lines.get(index)?)))
            .map(|(index, line)| match line {
                Line::Name(name) => {
                    let name = div().text_caption(&style).text_color(c.text_tertiary).child(*name);
                    div().h(px(CELL)).flex().items_end().px(px(8.)).pb(px(5.)).child(name).into_any_element()
                }
                Line::Some(emojis) => {
                    let cells = emojis.iter().enumerate().map(|(column, emoji)| {
                        let emoji = *emoji;
                        let is_at = self.at == Some((index, column));
                        cell(index * COLUMNS + column, emoji.name(), px(CELL))
                            .when(is_at, |this| this.bg(c.selected).border_color(c.accent))
                            .hover(|this| this.bg(c.subtle_hover))
                            .active(|this| this.bg(c.subtle_pressed))
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(PickedEmoji(emoji.as_str()))))
                            .child(Picture::as_sent(emoji.as_str()).size(px(24.)))
                    });
                    div().h(px(CELL)).flex().children(cells.collect::<Vec<_>>()).into_any_element()
                }
            })
            .collect()
    }
}

fn cell(id: impl Into<gpui_kit::ElementId>, name: &'static str, height: Pixels) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(name)
        .flex()
        .items_center()
        .justify_center()
        .w(px(CELL))
        .h(height)
        .rounded(px(8.))
        .border_1()
        .border_color(gpui_kit::transparent_black())
}

impl Focusable for EmojiPicker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.search.focus_handle(cx)
    }
}

impl Render for EmojiPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let count = self.lines.len();
        let is_searching = !self.search.read(cx).value().trim().is_empty();
        let list = uniform_list(
            "emojis",
            count,
            cx.processor(|this: &mut Self, range: Range<usize>, _, cx| this.draw_lines(range, cx)),
        )
        .track_scroll(&self.scroll)
        .h(px(CELL * LINES));
        // The groups come after what is suggested.
        let before = count.saturating_sub(ALL.0.len());
        let groups = ALL.1.iter().map(|(group, line)| {
            let (name, emoji) = group_name(*group);
            let line = before + line;
            cell(SharedString::from(name), name, px(30.))
                .opacity(0.8)
                .hover(|this| this.bg(c.subtle_hover).opacity(1.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.scroll.scroll_to_item(line, ScrollStrategy::Top);
                    cx.notify();
                }))
                .child(Picture::as_sent(emoji).size(px(18.)))
        });
        let groups: Vec<_> = groups.collect();
        div()
            .w(px(CELL * COLUMNS as f32))
            .flex()
            .flex_col()
            .gap(px(8.))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                cx.stop_propagation();
                this.step(1, 0, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                cx.stop_propagation();
                this.step(-1, 0, cx);
            }))
            // Before that, these move in the words.
            .capture_action(cx.listener(|this, _: &MoveLeft, _, cx| {
                if this.at.is_some() {
                    cx.stop_propagation();
                    this.step(0, -1, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveRight, _, cx| {
                if this.at.is_some() {
                    cx.stop_propagation();
                    this.step(0, 1, cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Field::new(&self.search, "Search emoji").bare().icon(Icon::Search)),
                    )
                    .children(self.without.clone().map(|words| {
                        Button::new("none", words)
                            .kind(Kind::Subtle)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(PickedNone)))
                    })),
            )
            .child(match count {
                0 => div()
                    .h(px(CELL * LINES))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_caption(&style)
                    .child("No emoji found")
                    .into_any_element(),
                _ => list.into_any_element(),
            })
            .when(!is_searching, |this| {
                this.child(div().flex().pt(px(6.)).border_t_1().border_color(c.divider).children(groups))
            })
    }
}
