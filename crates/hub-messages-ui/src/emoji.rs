//! Picking an emoji, by looking or by searching.

use std::{ops::Range, rc::Rc, sync::LazyLock};

use emojis::{Emoji, Group};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, Role, ScrollStrategy, SharedString, Subscription,
    UniformListScrollHandle, Window, div, px, uniform_list,
};
use hub_ui::{ActiveStyle, Field, Icon, StyledText};

/// For answering without words.
pub const QUICK: [&str; 6] = ["❤️", "👍", "😂", "😮", "😢", "🙏"];

const COLUMNS: usize = 9;
const CELL: f32 = 36.;

pub struct EmojiPicker {
    search: Entity<InputState>,
    lines: Rc<Vec<Line>>,
    scroll: UniformListScrollHandle,
    _typing: Subscription,
}

pub struct PickedEmoji(pub &'static str);

impl EventEmitter<PickedEmoji> for EmojiPicker {}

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
        Group::TravelAndPlaces => ("Places", "🏡"),
        Group::Activities => ("Fun", "🎉"),
        Group::Objects => ("Things", "💡"),
        Group::Symbols => ("Signs", "💛"),
        Group::Flags => ("Flags", "🏁"),
    }
}

/// Windows has no pictures for flags of countries, only for these.
const FLAGS: [&str; 6] = ["🏁", "🚩", "🎌", "🏴", "🏳️", "🏳️‍🌈"];

fn is_shown(emoji: &Emoji) -> bool {
    emoji.group() != Group::Flags || FLAGS.contains(&emoji.as_str())
}

static ALL: LazyLock<Vec<Laid>> = LazyLock::new(|| {
    let mut lines = Vec::new();
    for group in Group::iter() {
        lines.push((Some(group), Vec::new()));
        let emojis: Vec<&'static Emoji> = group.emojis().filter(|emoji| is_shown(emoji)).collect();
        lines.extend(emojis.chunks(COLUMNS).map(|chunk| (None, chunk.to_vec())));
    }
    lines
});

/// The name of a group, or emoji that stand next to each other.
type Laid = (Option<Group>, Vec<&'static Emoji>);

fn everything() -> Vec<Line> {
    let line = |(group, emojis): &Laid| match group {
        Some(group) => Line::Name(group_name(*group).0),
        None => Line::Some(emojis.clone()),
    };
    ALL.iter().map(line).collect()
}

fn matching(words: &str) -> Vec<Line> {
    let words = words.to_lowercase();
    let mut found: Vec<(usize, &'static Emoji)> = emojis::iter()
        .filter(|emoji| is_shown(emoji))
        .filter_map(|emoji| {
            let names = std::iter::once(emoji.name()).chain(emoji.shortcodes());
            let place = names.filter_map(|name| name.to_lowercase().replace('_', " ").find(&words)).min()?;
            Some((place, emoji))
        })
        .collect();
    // What begins like that is most likely meant.
    found.sort_by_key(|(place, _)| *place);
    let found: Vec<_> = found.into_iter().map(|(_, emoji)| emoji).take(COLUMNS * 12).collect();
    found.chunks(COLUMNS).map(|chunk| Line::Some(chunk.to_vec())).collect()
}

impl EmojiPicker {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let typing = cx.subscribe(&search, |this, search, event, cx| match event {
            InputEvent::Change => {
                let words = search.read(cx).value().trim().to_owned();
                this.lines = Rc::new(if words.is_empty() { everything() } else { matching(&words) });
                this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {
                if let Some(Line::Some(emojis)) = this.lines.first()
                    && let Some(emoji) = emojis.first()
                {
                    cx.emit(PickedEmoji(emoji.as_str()));
                }
            }
            _ => {}
        });
        Self { search, lines: Rc::new(everything()), scroll: UniformListScrollHandle::new(), _typing: typing }
    }

    fn lines(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<gpui_kit::AnyElement> {
        let style = cx.style();
        let lines = self.lines.clone();
        let (over, under) = (style.colors.subtle_hover, style.colors.subtle_pressed);
        range
            .filter_map(|index| Some((index, lines.get(index)?)))
            .map(|(index, line)| match line {
                Line::Name(name) => {
                    let name = div().text_caption(&style).text_color(style.colors.text_tertiary).child(*name);
                    div().h(px(CELL)).flex().items_end().px(px(8.)).pb(px(5.)).child(name).into_any_element()
                }
                Line::Some(emojis) => {
                    let cells = emojis.iter().enumerate().map(|(column, emoji)| {
                        let emoji = *emoji;
                        div()
                            .id(index * COLUMNS + column)
                            .role(Role::Button)
                            .aria_label(emoji.name())
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(CELL))
                            .rounded(px(10.))
                            .cursor_pointer()
                            .text_emoji()
                            .text_size(px(23.))
                            .hover(|this| this.bg(over))
                            .active(|this| this.bg(under))
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(PickedEmoji(emoji.as_str()))))
                            .child(emoji.as_str())
                    });
                    div().h(px(CELL)).flex().children(cells.collect::<Vec<_>>()).into_any_element()
                }
            })
            .collect()
    }
}

impl Focusable for EmojiPicker {
    fn focus_handle(&self, cx: &gpui_kit::App) -> FocusHandle {
        self.search.focus_handle(cx)
    }
}

impl Render for EmojiPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let count = self.lines.len();
        let is_searching = !matches!(self.lines.first(), Some(Line::Name(_)));
        let list = uniform_list(
            "emojis",
            count,
            cx.processor(|this: &mut Self, range: Range<usize>, _, cx| this.lines(range, cx)),
        )
        .track_scroll(&self.scroll)
        .h(px(CELL * 7.));
        let groups = Group::iter().map(|group| {
            let (name, emoji) = group_name(group);
            let place = ALL.iter().position(|(other, _)| *other == Some(group)).unwrap_or(0);
            div()
                .id(SharedString::from(name))
                .role(Role::Button)
                .aria_label(name)
                .flex_1()
                .flex()
                .justify_center()
                .py(px(5.))
                .rounded(px(9.))
                .cursor_pointer()
                .text_emoji()
                .text_size(px(17.))
                .opacity(0.75)
                .hover(|this| this.bg(c.subtle_hover).opacity(1.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.scroll.scroll_to_item(place, ScrollStrategy::Top);
                    cx.notify();
                }))
                .child(emoji)
        });
        div()
            .w(px(CELL * COLUMNS as f32))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(Field::new(&self.search, "Search emoji").bare().icon(Icon::Search))
            .child(match count {
                0 => div()
                    .h(px(CELL * 7.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_caption(&style)
                    .child("There is none for that")
                    .into_any_element(),
                _ => list.into_any_element(),
            })
            .when(!is_searching, |this| {
                this.child(
                    div().flex().pt(px(6.)).border_t_1().border_color(c.divider).children(groups.collect::<Vec<_>>()),
                )
            })
    }
}
