//! Lists and boards.

use std::collections::HashMap;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, EntityId, FontWeight, Pixels, Role, SharedString, Stateful, Window, div, px,
};
use hub_app::{HomePeople, stands};
use hub_client::protocol::{
    screens::{Act, Color, Column, Item, Tag},
    search::Named,
};
use hub_ui::{
    ActiveStyle, Avatar, Button, CARD_EDGE, HomeTile, Icon, LEAST_FACE, LineAbove, Nearby, OnGlass, Reachable, Scrolls,
    Style, StyledText, Tick, glass, high, in_order, page_width, region, up_and_down, wide,
};
use serde_json::{Map, Value};

use crate::{
    draw::Draw,
    icon, icon_of,
    live::{Live, OnWidget, Room},
    paint::{ink, paint},
};

/// How high a row on a widget is, for [`high`], and how large what can be ticked there. Four of them fit a small and a
/// medium one, and eleven a large one.
pub const LINE: f32 = 26.;
pub const LINE_TICK: Pixels = px(17.);

/// Something on its way from one column to another.
struct Dragged {
    /// The program it is part of.
    live: EntityId,
    with: Map<String, Value>,
}

/// What follows the pointer while something is dragged.
struct Ghost(SharedString);

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        div()
            .max_w(px(240.))
            .px(px(14.))
            .py(px(10.))
            .rounded(px(14.))
            .on_glass(glass(px(14.)).high(1.6))
            .font_family(style.text_font.clone())
            .text_color(c.text)
            .text_body(&style)
            .font_weight(FontWeight::MEDIUM)
            .truncate()
            .child(self.0.clone())
    }
}

/// What tells an item from the others for as long as it is there, whatever its place. Most have an action that says
/// which one it is.
fn key(item: &Item) -> String {
    let id = |act: &Act| match act {
        Act::Run { with, .. } => with.get("id").map(Value::to_string),
        Act::Form(form) => match &form.done {
            Act::Run { with, .. } => with.get("id").map(Value::to_string),
            _ => None,
        },
        _ => None,
    };
    let presses = [&item.check, &item.press].into_iter().flatten().chain(item.buttons.iter().map(|b| &b.press));
    let dragged = item.drag.as_ref().and_then(|with| with.get("id")).map(Value::to_string);
    dragged.or_else(|| presses.into_iter().find_map(id)).unwrap_or_else(|| item.title.clone())
}

/// The keys of all items of a list, which are never the same twice.
fn keys(items: &[Item], path: &str) -> Vec<String> {
    let mut seen = HashMap::<String, usize>::new();
    let keys = items.iter().map(|item| {
        let key = key(item);
        let count = seen.entry(key.clone()).or_default();
        *count += 1;
        format!("{path} {key} {count}")
    });
    keys.collect()
}

/// Such as `Tomorrow at 09:00`.
fn words_of(tag: &Tag) -> String {
    let time = tag.time.map(|time| region().time(time));
    time.map_or(tag.text.clone(), |time| format!("{} at {time}", tag.text))
}

impl Draw<'_, '_, '_> {
    /// The words that stand out in a line. Those that lead somewhere have a light of their own under the pointer. The
    /// others are only words in a list, as due dates on a Mac are, and labels on a board.
    fn tags(&mut self, item: &Item, key: &str, are_labels: bool) -> Vec<AnyElement> {
        let tags = item.tags.iter().enumerate();
        tags.map(|(number, one)| self.tag(one, &format!("{key} tag {number}"), are_labels)).collect()
    }

    fn tag(&mut self, tag: &Tag, id: &str, is_label: bool) -> AnyElement {
        let style = self.style.clone();
        let c = &style.colors;
        let strong = if style.dark { 0.24 } else { 0.15 };
        let (background, lit, text) = match tag.color {
            Some(color) => {
                let light = paint(color, &style);
                (light.opacity(strong), light.opacity(strong + 0.1), ink(color, &style))
            }
            None => (c.subtle_hover, c.selected, c.text_secondary),
        };
        let sign = tag.icon.as_deref().map(|name| icon(name).size(px(13.)).text_color(text));
        let said = words_of(tag);
        let words = div().min_w_0().truncate().child(said.clone());
        let shape = div()
            .id(SharedString::from(id.to_owned()))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(5.))
            .max_w(px(200.))
            .text_caption(&style)
            .text_color(text)
            .when(is_label || tag.press.is_some(), |this| {
                this.px(px(9.)).py(px(2.)).rounded_full().bg(background).font_weight(FontWeight::MEDIUM)
            })
            .children(sign)
            .child(words);
        let Some(press) = tag.press.clone() else { return shape.into_any_element() };
        shape
            .role(Role::Link)
            .aria_label(said)
            .cursor_pointer()
            .hover(move |this| this.bg(lit))
            .reachable(self.cx)
            .on_click(self.cx.listener(move |page, _, window, cx| {
                // The line it is in does something else.
                cx.stop_propagation();
                page.press(&press, Map::new(), window, cx);
            }))
            .into_any_element()
    }

    /// A list on a widget: only what matters of each item, in one line.
    fn lines(&mut self, items: &[Item], title: Option<&str>, path: &str) -> AnyElement {
        let style = self.style.clone();
        let is_narrow = self.page.widget().is_some_and(OnWidget::is_narrow);
        let has_faces = !is_narrow && items.iter().any(|item| item.person.is_some() || !item.people.is_empty());
        // All of them are equally high, and with faces as many as fit share the room, so that none is cut in half.
        let line_high = self.page.widget().filter(|_| has_faces).map_or(high(LINE), |widget| {
            let room = HomeTile::inside(widget.room).height;
            let count = (room / high(LINE).max(LEAST_FACE + px(3.))).floor().max(1.);
            (room / count).floor()
        });
        let mut lines = Vec::new();
        for (item, key) in items.iter().zip(keys(items, path)) {
            let line = self.line(item, &key, is_narrow).h(line_high);
            lines.push((key, line.into_any_element()));
        }
        let head = title.map(|title| {
            let title = div().truncate().child(title.to_owned());
            div().text_caption(&style).font_weight(FontWeight::SEMIBOLD).pt(px(4.)).child(title)
        });
        let id = SharedString::from(format!("{path} lines"));
        div().flex().flex_col().w_full().children(head).child(in_order(id, px(0.), lines)).into_any_element()
    }

    fn line(&mut self, item: &Item, key: &str, is_narrow: bool) -> Stateful<Div> {
        let style = self.style.clone();
        let c = &style.colors;
        let checked = item.checked.map(|checked| self.page.ticked.get(key).copied().unwrap_or(checked));
        let done = checked == Some(true);
        let loud = item.tags.iter().filter_map(|tag| tag.color).find(|color| *color != Color::Gray);
        // Where a tag has no room, the box says that there is one.
        let edge = loud.filter(|_| is_narrow).map_or(c.text.opacity(0.7), |color| ink(color, &style));
        let tick =
            self.tick(item, checked, key).map(|tick| tick.size(LINE_TICK).colors(edge, c.accent_ground, c.on_accent));
        let icon = item.icon.as_deref().filter(|_| tick.is_none()).map(|name| {
            icon(name).size(px(16.)).text_color(item.color.map_or(c.accent_text, |color| ink(color, &style)))
        });
        let dot = item.color.filter(|_| tick.is_none() && icon.is_none());
        let dot = dot.map(|color| div().flex_none().size(px(8.)).rounded_full().bg(paint(color, &style)));
        let title = div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_body(&style)
            .when(done, |this| this.text_color(c.text_tertiary).line_through())
            .child(item.title.clone());
        let tags = item.tags.iter().filter(|_| !is_narrow && !done).map(|tag| {
            let color = tag.color.filter(|color| *color != Color::Gray);
            let color = color.map_or(c.text_secondary, |color| ink(color, &style));
            div().flex_none().max_w(px(120.)).truncate().text_caption(&style).text_color(color).child(words_of(tag))
        });
        let end = item.end.clone().map(|end| {
            div().flex_none().max_w(px(120.)).truncate().text_caption(&style).text_color(c.text_secondary).child(end)
        });
        let faces = item.person.iter().chain(&item.people).take(if is_narrow { 0 } else { 2 });
        let faces = faces.map(|name| Avatar::new(name.clone()).of(HomePeople::called(name, self.cx)).size(LEAST_FACE));
        let faces: Vec<_> = faces.collect();
        let seen = self.page.shows_row(key);
        let line = div()
            .id(SharedString::from(key.to_owned()))
            .relative()
            .flex()
            .items_center()
            .w_full()
            .gap(px(10.))
            .rounded(px(8.))
            .children(seen)
            .children(tick)
            .children(icon)
            .children(dot)
            .child(title)
            .children(tags.collect::<Vec<_>>())
            .children(end)
            .children(
                (!faces.is_empty())
                    .then(|| div().flex().flex_none().gap(px(3.)).when(done, |this| this.opacity(0.5)).children(faces)),
            );
        self.pressable(line, &item.title, item.press.as_ref())
    }

    pub fn list(&mut self, items: &[Item], title: Option<&str>, path: &str) -> AnyElement {
        if self.page.room() == Room::Widget {
            return self.lines(items, title, path);
        }
        let style = self.style.clone();
        // What is ticked off no longer counts, unless all of it is, and then a tick says so.
        let open = items.iter().filter(|item| item.checked != Some(true)).count();
        let is_done = open == 0 && !items.is_empty();
        let count = if is_done { items.len() } else { open };
        let head = title.map(|title| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(CARD_EDGE)
                .pt(px(6.))
                .child(div().text_strong(&style).child(title.to_owned()))
                .child(
                    div()
                        .text_body(&style)
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_color(style.colors.text_tertiary)
                        .children(is_done.then(|| Icon::Check.size(px(12.)).text_color(style.colors.added)))
                        .child(count.to_string()),
                )
        });
        let faces = items.iter().map(|item| shown_faces(people_of(item).count())).max().unwrap_or_default();
        let mut rows = Vec::new();
        for (number, (item, key)) in items.iter().zip(keys(items, path)).enumerate() {
            let row = self.row(item, &key, faces);
            rows.push((key, div().w_full().when(number > 0, |this| this.line_above(&style)).child(row)));
        }
        let rows = (!rows.is_empty())
            .then(|| self.sheet(div().flex().flex_col().w_full().child(in_order("items", px(0.), rows)), path));
        div().flex().flex_col().w_full().gap(px(8.)).children(head).children(rows).into_any_element()
    }

    /// `faces` is how many there are in front of the row that has the most of them.
    fn row(&mut self, item: &Item, key: &str, faces: usize) -> AnyElement {
        let style = self.style.clone();
        let c = &style.colors;
        let checked = item.checked.map(|checked| self.page.ticked.get(key).copied().unwrap_or(checked));
        let done = checked == Some(true);
        let group = SharedString::from(format!("{key} row"));
        // What leads somewhere has to stay when the pointer comes.
        let is_link = item.tags.iter().map(|tag| tag.press.is_some());
        let (links, tags): (Vec<_>, Vec<_>) =
            is_link.zip(self.tags(item, key, false)).partition(|(is_link, _)| *is_link);
        let end = item.end.clone().map(|end| div().text_body(&style).text_color(c.text_secondary).child(end));
        let mut ends: Vec<_> = self.paperclip(item).into_iter().collect();
        ends.extend(tags.into_iter().map(|(_, tag)| tag));
        ends.extend(end.map(IntoElement::into_any_element));
        // Where there is little room, the buttons take the place of what stands there otherwise, not of the title.
        let is_narrower = |width| self.page.room() != Room::Page || page_width(self.window, self.cx) < wide(width);
        let (is_narrow, takes_links) = (is_narrower(560.), !is_narrower(720.));
        let at_rest = (is_narrow && !item.buttons.is_empty() && !ends.is_empty())
            .then(|| div().flex().items_center().gap(px(14.)).children(ends.drain(..)));
        let buttons = self.small_buttons(item, key, &group, at_rest);
        // What does not open has no other place where people could read the rest.
        let is_whole = item.press.is_none();
        let fit = |words: Div| if is_whole { words.line_clamp(MOST_LINES) } else { words.truncate() };
        let text = item.text.clone().map(|text| fit(div().min_w_0().text_caption(&style)).child(text));
        // They would leave no room for the title.
        let (below, beside) = if takes_links { (vec![], links) } else { (links, vec![]) };
        let has_more = text.is_some() || !below.is_empty();
        let row = div()
            .id(SharedString::from(key.to_owned()))
            .group(group)
            .flex()
            .items_center()
            .gap(px(12.))
            .min_h(px(if has_more { 54. } else { 42. }))
            // The light under the pointer keeps away from the edges.
            .m(ROOM)
            .px(CARD_EDGE - ROOM)
            .rounded(style.metrics.card_radius - ROOM)
            .py(px(if is_whole { 7. } else { 4. }))
            .children(self.tick(item, checked, key))
            .children(front(item, done, &style, self.cx).or_else(|| (faces > 0).then(|| nobody(&style))).map(|front| {
                // All titles begin at the same place.
                div().flex().flex_none().when(faces > 0, |this| this.w(width_of(faces))).child(front)
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(1.))
                    .child(fit(title(item, done, &style)))
                    .when(has_more, |this| {
                        this.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .min_w_0()
                                .children(text)
                                .children(below.into_iter().map(|(_, link)| link)),
                        )
                    }),
            )
            .children(buttons)
            .children(beside.into_iter().map(|(_, link)| link))
            .children(ends.into_iter().map(|end| div().flex_none().child(end)));
        self.pressable(row, &item.title, item.press.as_ref()).into_any_element()
    }

    /// Says how many things are attached to what it stands for, if there are any.
    fn paperclip(&mut self, item: &Item) -> Option<AnyElement> {
        let there = stands(&Named::thing(item.attachments?), self.cx)??;
        let color = self.style.colors.text_tertiary;
        (there.attachments > 0).then(|| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(3.))
                .text_caption(&self.style)
                .text_color(color)
                .child(Icon::Attach.size(px(13.)).text_color(color))
                .child(there.attachments.to_string())
                .into_any_element()
        })
    }

    /// Lets the whole of it be pressed. `name` is what a screen reader says.
    pub fn pressable(&mut self, this: Stateful<Div>, name: &str, press: Option<&Act>) -> Stateful<Div> {
        let Some(press) = press.cloned() else { return this };
        let lit = self.style.colors.subtle_hover;
        this.role(Role::Button)
            .aria_label(name.to_owned())
            .hover(move |this| this.bg(lit))
            .reachable(self.cx)
            .on_key_down(up_and_down)
            .on_click(self.cx.listener(move |page, _, window, cx| page.press(&press, Map::new(), window, cx)))
    }

    fn tick(&mut self, item: &Item, checked: Option<bool>, key: &str) -> Option<Tick> {
        let tick = Tick::new(SharedString::from(format!("{key} tick")), item.title.clone(), checked?);
        let Some(check) = item.check.clone() else { return Some(tick) };
        let (key, uncheck) = (key.to_owned(), item.uncheck.clone());
        let change = self.cx.listener(move |page, on: &bool, window, cx| {
            let act = uncheck.as_ref().filter(|_| !on).unwrap_or(&check);
            page.tick(key.clone(), *on, act, window, cx);
        });
        Some(tick.on_change(move |on, window, cx| change(&on, window, cx)))
    }

    /// They stay out of the way until somebody is there. `at_rest` stands in their place until then.
    fn small_buttons(
        &mut self,
        item: &Item,
        key: &str,
        group: &SharedString,
        at_rest: Option<Div>,
    ) -> Option<AnyElement> {
        if item.buttons.is_empty() {
            return None;
        }
        let mut drawn = Vec::new();
        for (number, button) in item.buttons.iter().enumerate() {
            let id = SharedString::from(format!("{key} button {number}"));
            if self.page.is_held(&id) {
                let button = button.clone();
                self.cx.defer_in(self.window, move |page, window, cx| page.press_now(&button, window, cx));
            }
            let (place, pressed) = (id.clone(), button.clone());
            let go = self.cx.listener(move |page, _, window, cx| {
                cx.stop_propagation();
                page.press_button(&place, &pressed, window, cx);
            });
            drawn.push(match icon_of(button) {
                Some(icon) => Button::icon_only(id, icon, button.label.clone()).on_click(go),
                None => Button::new(id, button.label.clone()).on_click(go),
            });
        }
        let id = SharedString::from(format!("{key} buttons"));
        let buttons = Nearby::new(id, group.clone()).instead_of(at_rest).children(drawn);
        Some(div().flex_none().my(px(-4.)).child(buttons).into_any_element())
    }

    pub fn board(&mut self, columns: &[Column], path: &str) -> AnyElement {
        let mut drawn = Vec::new();
        for (number, column) in columns.iter().enumerate() {
            drawn.push(self.column(column, &format!("{path} {number}")));
        }
        div()
            .id(SharedString::from(path.to_owned()))
            .flex()
            .items_start()
            .w_full()
            .gap(px(14.))
            .scrolls_sideways()
            // Room for the shadows, which would be cut off otherwise, and for the bar.
            .pb(px(30.))
            .mb(px(-12.))
            .children(drawn)
            .into_any_element()
    }

    fn column(&mut self, column: &Column, path: &str) -> AnyElement {
        let style = self.style.clone();
        let c = &style.colors;
        let mut cards = Vec::new();
        for (item, key) in column.items.iter().zip(keys(&column.items, "board")) {
            let card = self.on_board(item, &key);
            cards.push((key, card));
        }
        let is_empty = cards.is_empty();
        let color = column.color.map(|color| paint(color, &style));
        let head = div()
            .flex()
            .items_center()
            .gap(px(9.))
            .px(px(6.))
            .pb(px(4.))
            .children(color.map(|color| div().flex_none().size(px(9.)).rounded_full().bg(color)))
            .child(div().flex_1().min_w_0().truncate().text_strong(&style).child(column.title.clone()))
            .child(div().text_caption(&style).child(column.items.len().to_string()));
        let inside = div()
            .id(SharedString::from(path.to_owned()))
            .flex()
            .flex_col()
            .w_full()
            .min_h(px(150.))
            .rounded(style.metrics.card_radius)
            .gap(px(8.))
            .p(px(12.))
            .child(head)
            .child(in_order("cards", px(8.), cards))
            .when(is_empty, |this| {
                this.child(
                    div()
                        .flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .min_h(px(72.))
                        .rounded(px(14.))
                        .border_1()
                        .border_dashed()
                        .border_color(c.control_border)
                        .text_caption(&style)
                        .child("No items"),
                )
            });
        let inside = match column.drop.clone() {
            Some(drop) => {
                let (live, glow) = (self.cx.entity_id(), c.selected);
                inside
                    .drag_over::<Dragged>(
                        move |this, dragged, _, _| {
                            if dragged.live == live { this.bg(glow) } else { this }
                        },
                    )
                    .on_drop(self.cx.listener(move |page: &mut Live, dragged: &Dragged, window, cx| {
                        if dragged.live == live {
                            page.press(&drop, dragged.with.clone(), window, cx);
                        }
                    }))
            }
            None => inside,
        };
        let sheet = self.sheet(div().w_full().child(inside), path);
        div().flex_1().min_w(px(220.)).child(sheet).into_any_element()
    }

    fn on_board(&mut self, item: &Item, key: &str) -> AnyElement {
        let style = self.style.clone();
        let c = &style.colors;
        let checked = item.checked.map(|checked| self.page.ticked.get(key).copied().unwrap_or(checked));
        let done = checked == Some(true);
        let group = SharedString::from(format!("{key} card"));
        let buttons = self.small_buttons(item, key, &group, None);
        let tags = self.tags(item, key, true);
        let paperclip = self.paperclip(item);
        let foot =
            (!item.tags.is_empty() || paperclip.is_some() || item.end.is_some() || buttons.is_some()).then(|| {
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .children(tags)
                    .children(paperclip)
                    .child(div().flex_1())
                    .children(buttons)
                    .children(item.end.clone().map(|end| div().text_caption(&style).child(end)))
            });
        let card = div()
            .id(SharedString::from(key.to_owned()))
            .group(group)
            .flex()
            .flex_col()
            .w_full()
            .gap(px(8.))
            .px(px(13.))
            .py(px(12.))
            .rounded(px(14.))
            .bg(c.control)
            .border_1()
            .border_color(c.control_border)
            .shadow_xs()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(11.))
                    .children(self.tick(item, checked, key))
                    .children(front(item, done, &style, self.cx))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(title(item, done, &style))
                            .children(item.text.clone().map(|text| div().text_caption(&style).child(text))),
                    ),
            )
            .children(foot);
        let card = match item.drag.clone() {
            Some(with) => {
                let (live, title) = (self.cx.entity_id(), SharedString::from(item.title.clone()));
                card.cursor_grab().on_drag(Dragged { live, with }, move |_, _, _, cx: &mut App| {
                    let title = title.clone();
                    cx.new(|_| Ghost(title))
                })
            }
            None => card,
        };
        self.pressable(card, &item.title, item.press.as_ref()).into_any_element()
    }
}

fn title(item: &Item, done: bool, style: &Style) -> Div {
    let c = &style.colors;
    div().text_body(style).when(done, |this| this.text_color(c.text_tertiary).line_through()).child(item.title.clone())
}

/// More than this is not a line of a list any more.
const MOST_LINES: usize = 8;

const FACE: Pixels = LEAST_FACE;
/// How far each lies over the one before.
const OVER: Pixels = px(9.);
/// How many there are at most. A number says how many more there are.
const MOST: usize = 2;

/// Those whose it is.
fn people_of(item: &Item) -> impl Iterator<Item = &String> {
    item.person.iter().chain(&item.people)
}

/// How many places are taken by the faces of this many people, with the number of the others.
fn shown_faces(people: usize) -> usize {
    if people > MOST { MOST + 1 } else { people }
}

/// How wide that is.
fn width_of(faces: usize) -> Pixels {
    FACE + (FACE - OVER) * faces.saturating_sub(1) as f32
}

/// Stands where the others have a portrait, so that all titles begin at the same place.
fn nobody(style: &Style) -> AnyElement {
    let ring = div().flex_none().size(FACE).rounded_full().border_1().border_dashed();
    ring.border_color(style.colors.text_disabled.opacity(0.6)).into_any_element()
}

/// Between the edges of a row and what lights up in it.
const ROOM: Pixels = px(3.);

/// What an item is recognised by: those whose it is, an icon, or a colour.
fn front(item: &Item, done: bool, style: &Style, cx: &App) -> Option<AnyElement> {
    let c = &style.colors;
    let tint = item.color.map_or(c.accent_text, |color| ink(color, style));
    let face = |name: &String| Avatar::new(name.clone()).of(HomePeople::called(name, cx));
    let people: Vec<&String> = people_of(item).collect();
    let drawn = if !people.is_empty() {
        // A line in the color of what is behind them parts each from the one before.
        let place = |index: usize| {
            let edge = px(if index > 0 { 2. } else { 0. });
            div().flex_none().when(index > 0, |this| this.ml(-OVER - edge)).p(edge).rounded_full().bg(c.card)
        };
        let faces = people.iter().take(MOST).enumerate();
        let faces = faces.map(|(index, name)| place(index).child(face(name).size(FACE)));
        let more = people.len().checked_sub(MOST).filter(|more| *more > 0).map(|more| {
            let more = div().text_caption(style).child(format!("+{more}"));
            let more =
                div().flex().items_center().justify_center().size(FACE).rounded_full().bg(c.subtle_hover).child(more);
            place(MOST).child(more)
        });
        div().flex().items_center().children(faces.collect::<Vec<_>>()).children(more).into_any_element()
    } else if let Some(name) = &item.icon {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(FACE)
            .rounded(px(7.))
            .bg(item
                .color
                .map_or(c.subtle_hover, |color| paint(color, style).opacity(if style.dark { 0.24 } else { 0.15 })))
            .child(icon(name).size(px(16.)).text_color(tint))
            .into_any_element()
    } else {
        let color = paint(item.color?, style);
        div().flex_none().size(px(10.)).rounded_full().bg(color).into_any_element()
    };
    Some(div().flex_none().when(done, |this| this.opacity(0.5)).child(drawn).into_any_element())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_keep_their_identity_when_they_change() {
        let item = |title: &str, id: i32| -> Item {
            let press = serde_json::json!({ "run": { "action": "tick", "with": { "id": id } } });
            serde_json::from_value(serde_json::json!({ "title": title, "check": press })).unwrap()
        };
        assert_eq!(keys(&[item("Milk", 1)], "a"), keys(&[item("Oat milk", 1)], "a"));
        let twice = keys(
            &[Item { title: "Milk".into(), ..Item::default() }, Item { title: "Milk".into(), ..Item::default() }],
            "a",
        );
        assert_ne!(twice[0], twice[1]);
    }
}
