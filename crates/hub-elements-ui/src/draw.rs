//! From parts to what people see.

use std::sync::Arc;

use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnimationExt, AnyElement, Context, Div, FontWeight, Hsla, Pixels, SharedString, SpringAnimation, Window, div, px,
    relative,
};
use hub_app::HomePeople;
use hub_client::protocol::screens::{Act, Button as ButtonPart, Choice, Color, Part, Size, TableColumn, TableRow};
use hub_ui::{
    ActiveStyle, Avatar, Button, CARD_EDGE, Card, FaceTab, FaceTabs, Field, Icon, Kind, LineAbove, Notice, Scrolls,
    Segmented, Slider, Style, StyledText, Tile, Tone, code_colors, empty_page,
    motion::{Appears, USUAL_SPRING},
    paper, pt, tile_icon,
};
use serde_json::{Map, Value};

use crate::{
    chart, design,
    drawing::Drawing,
    figures::{ready, with_figures},
    form::{FormView, Place},
    icon, icon_of,
    live::{Live, Room},
    paint::{ink, paint},
};

/// Draws the parts of one screen. Knows where it is among them, so that everything keeps its identity from one look
/// to the next: what was there stays put, and what is new moves in.
pub struct Draw<'a, 'b, 'c> {
    pub page: &'a mut Live,
    pub window: &'a mut Window,
    pub cx: &'b mut Context<'c, Live>,
    pub style: Arc<Style>,
    /// Whether this is on a surface already. Glass on glass looks like a mistake.
    pub on_card: bool,
}

impl<'a, 'b, 'c> Draw<'a, 'b, 'c> {
    pub fn new(page: &'a mut Live, window: &'a mut Window, cx: &'b mut Context<'c, Live>) -> Self {
        let style = cx.style();
        // A widget is a card already.
        let on_card = page.room() == Room::Widget;
        Self { page, window, cx, style, on_card }
    }

    /// Everything there is.
    pub fn all(&mut self, parts: &[Part]) -> AnyElement {
        let gap = match self.page.room() {
            Room::Page => 18.,
            Room::Between | Room::Added => 12.,
            Room::Widget => 8.,
        };
        let edge = if self.page.room() == Room::Widget { px(0.) } else { CARD_EDGE };
        let drawn = self.parts(parts, "").into_iter().enumerate().map(|(at, drawn)| {
            // Small words below a group belong to it: they begin where its rows do, and closer to it than the next part.
            let is_note = matches!(parts[at], Part::Text { size: Size::Small, .. });
            match is_note && at > 0 && matches!(parts[at - 1], Part::List { .. } | Part::Table { .. } | Part::Form(_)) {
                true => div().mt(px(8. - gap)).px(edge).child(drawn).into_any_element(),
                false => drawn,
            }
        });
        let drawn: Vec<_> = drawn.collect();
        let fills = self.page.is_empty_widget();
        let all = div().flex().flex_col().w_full().when(fills, |this| this.h_full());
        all.gap(px(gap)).children(drawn).into_any_element()
    }

    fn parts(&mut self, parts: &[Part], path: &str) -> Vec<AnyElement> {
        // Counted by kind, so that a list is still the same list when something appears above it.
        let mut counts = std::collections::HashMap::<&'static str, usize>::new();
        let mut drawn = Vec::new();
        // In a widget, a form waits behind a button, see `ProgramWidget`.
        let is_widget = self.page.room() == Room::Widget;
        for part in parts.iter().filter(|part| !is_widget || !matches!(part, Part::Form(_))) {
            let kind = kind_of(part);
            let count = counts.entry(kind).or_default();
            let path = format!("{path}/{kind}{count}");
            *count += 1;
            drawn.push(self.part(part, &path));
        }
        drawn
    }

    pub fn part(&mut self, part: &Part, path: &str) -> AnyElement {
        let style = self.style.clone();
        let c = &style.colors;
        match part {
            // The same as the headings that stand there already.
            Part::Text { text, size: Size::Heading, color: None } if self.page.room() == Room::Added => {
                div().text_strong(&style).text_color(c.text).child(text.clone()).into_any_element()
            }
            Part::Text { text, size, color } => words(text, *size, *color, &style).into_any_element(),
            Part::Markdown { text } => {
                let look = TextViewStyle {
                    highlight_theme: code_colors(style.dark),
                    is_dark: style.dark,
                    ..TextViewStyle::default()
                };
                let text = SharedString::from(ready(text).into_owned());
                let text = with_figures(TextView::markdown(SharedString::from(path.to_owned()), text))
                    .selectable(true)
                    .style(look)
                    .letters(style.metrics.body);
                div().w_full().child(text).into_any_element()
            }
            Part::Row { parts } => {
                let inside = self.parts(parts, path).into_iter().zip(parts).map(|(drawn, part)| {
                    // Buttons and words are as wide as they are. The rest shares what is left.
                    let own_width = matches!(part, Part::Button(_) | Part::Text { .. } | Part::Tabs { .. });
                    div().when(!own_width, |this| this.flex_1()).min_w_0().child(drawn)
                });
                let inside = inside.collect::<Vec<_>>();
                div().flex().flex_wrap().w_full().items_center().gap(px(14.)).children(inside).into_any_element()
            }
            Part::Grid { parts, width } => {
                let width = px(width.unwrap_or(210.).clamp(120., 600.));
                let cells =
                    self.parts(parts, path).into_iter().map(|part| div().flex().flex_1().min_w(width).child(part));
                let cells = cells.collect::<Vec<_>>();
                div().flex().flex_wrap().w_full().gap(px(16.)).children(cells).into_any_element()
            }
            Part::Card { title, icon: name, color, parts, press } => {
                self.card(title.as_deref(), name.as_deref(), *color, parts, press.as_ref(), path)
            }
            Part::List { items, title } => self.list(items, title.as_deref(), path),
            Part::Board { columns } => self.board(columns, path),
            Part::Table { columns, rows } => self.table(columns, rows, path),
            Part::Stat { label, value, note, icon: name, color } => {
                let tint = color.map_or(c.accent_text, |color| ink(color, &style));
                let inside = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(9.))
                            .children(name.as_ref().map(|name| icon(name).size(px(16.)).text_color(tint)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_body(&style)
                                    .text_color(c.text_secondary)
                                    .child(label.clone()),
                            ),
                    )
                    .child(div().heading(&style, pt(34.)).truncate().child(value.clone()))
                    .children(note.as_ref().map(|note| div().text_caption(&style).child(note.clone())));
                self.surface(inside, path)
            }
            Part::Progress { value, label, end, color } => {
                let bar = progress(path, *value, color.map(|color| paint(color, &style)), &style);
                let ends = (label.is_some() || end.is_some()).then(|| {
                    div()
                        .flex()
                        .justify_between()
                        .gap(px(12.))
                        .text_body(&style)
                        .child(div().font_weight(FontWeight::MEDIUM).child(label.clone().unwrap_or_default()))
                        .child(div().text_color(c.text_secondary).child(end.clone().unwrap_or_default()))
                });
                let inside = div().flex().flex_col().w_full().gap(px(10.)).children(ends).child(bar);
                if self.on_card { inside.into_any_element() } else { self.surface(inside, path) }
            }
            Part::Chart { kind, labels, series, unit } => {
                let chart = chart::draw(path, *kind, labels, series, unit.as_deref(), &style);
                if self.on_card { chart } else { self.surface(chart, path) }
            }
            Part::Button(button) => div().flex().child(self.button(button, path)).into_any_element(),
            Part::Form(form) => {
                let page = self.cx.weak_entity();
                let view = match self.page.forms.get(path).cloned() {
                    Some(view) => {
                        view.update(self.cx, |view, cx| view.update(form, self.window, cx));
                        view
                    }
                    None => {
                        let window = &mut *self.window;
                        let view = self.cx.new(|cx| FormView::new(form.clone(), Place::Page, page, window, cx));
                        self.page.forms.insert(path.to_owned(), view.clone());
                        view
                    }
                };
                div().w_full().child(view).into_any_element()
            }
            Part::Tabs { name, options, value } => {
                // What was picked a moment ago shows before the hub has answered.
                let value = self.page.remembered(name).and_then(Value::as_str).unwrap_or(value);
                let selected = options.iter().position(|option| option.value == *value).unwrap_or(0);
                let names = options.iter().map(|option| option.label.clone().into()).collect();
                let (name, values) = (name.clone(), options.iter().map(|o| o.value.clone()).collect::<Vec<_>>());
                let pick = self.cx.listener(move |page, picked: &usize, _, cx| {
                    let value = values.get(*picked).cloned().unwrap_or_default();
                    page.remember([(name.clone(), value.into())].into_iter().collect(), cx);
                });
                let id = SharedString::from(path.to_owned());
                if options.iter().any(|option| option.person.is_some()) {
                    let tab = |option: &Choice| FaceTab {
                        name: option.label.clone().into(),
                        face: option
                            .person
                            .as_ref()
                            .map(|name| Avatar::new(name.clone()).of(HomePeople::called(name, self.cx))),
                        progress: option.progress,
                    };
                    let tabs = options.iter().map(tab).collect();
                    let tabs = FaceTabs::new(id, tabs, selected, move |index, window, cx| pick(&index, window, cx));
                    return div().w_full().child(tabs).into_any_element();
                }
                let tabs = Segmented::of(id, names, selected, move |index, window, cx| pick(&index, window, cx));
                div().flex().child(tabs).into_any_element()
            }
            Part::Search { name, placeholder, .. } => {
                let hint = placeholder.as_deref().unwrap_or("Search");
                let input = self.page.search(name, hint, self.window, self.cx);
                let field = Field::new(&input, hint.to_owned()).bare().icon(Icon::Search);
                div().w_full().max_w(px(420.)).child(field).into_any_element()
            }
            Part::Empty { title, icon: name, .. } if self.page.room() == Room::Widget => {
                let icon = tile_icon(icon(name.as_deref().unwrap_or("layout-grid")), px(28.), self.cx);
                let words = div().text_center().text_caption(&style).text_color(c.text_secondary).child(title.clone());
                let whole = div().flex().flex_col().size_full().items_center().justify_center().gap(px(8.));
                whole.child(icon).child(words).into_any_element()
            }
            Part::Empty { title, icon: name, text, button } => {
                let button = button.as_ref().map(|button| self.button(button, path));
                let icon = icon(name.as_deref().unwrap_or("layout-grid"));
                empty_page(icon, title.clone(), text.clone().unwrap_or_default(), self.cx)
                    .py(px(44.))
                    .children(button.map(|button| div().pt(px(10.)).child(button)))
                    .into_any_element()
            }
            Part::Divider => div().w_full().h(px(1.)).bg(c.divider).into_any_element(),
            Part::Drawing { svg, about } => {
                let drawing = match self.page.drawings.get(path) {
                    Some((same, drawing)) if same == svg => drawing.clone(),
                    _ => {
                        let drawing = self.cx.new(|_| Drawing::new(svg, about));
                        self.page.drawings.insert(path.to_owned(), (svg.clone(), drawing.clone()));
                        drawing
                    }
                };
                self.surface(drawing, path)
            }
            Part::Event { .. }
            | Part::Agenda { .. }
            | Part::Photos { .. }
            | Part::Files { .. }
            | Part::Attachments { .. }
            | Part::Devices { .. }
            | Part::Automation { .. } => {
                match self.page.own(path, part, self.window, self.cx) {
                    // Photos are enough by themselves, and devices bring their own paper. Everything else needs some.
                    Some(view) if self.on_card || matches!(part, Part::Photos { .. } | Part::Devices { .. }) => {
                        div().w_full().child(view).into_any_element()
                    }
                    Some(view) => Card::new().flush().child(view).into_any_element(),
                    None => too_new(),
                }
            }
            Part::Slider { name, label, value, least, most, step, unit } => {
                let value = self.page.remembered(name).and_then(Value::as_f64).unwrap_or(*value);
                let (least, most) = (*least, most.max(*least));
                let step = step.filter(|step| *step > 0.).unwrap_or_else(|| usual_step(most - least));
                let share = if most > least { ((value - least) / (most - least)) as f32 } else { 0. };
                let (page, key) = (self.cx.weak_entity(), name.clone());
                let slide = move |share: f32, _: &mut Window, cx: &mut gpui_kit::App| {
                    let value = stepped(least + (most - least) * f64::from(share), least, step).min(most);
                    let _ = page.update(cx, |page, cx| page.slide(key.clone(), value, cx));
                };
                let title = label.clone().unwrap_or_else(|| name.clone());
                let words = hub_design::number(value, unit.as_deref());
                let slider = Slider::new(SharedString::from(path.to_owned()), title, share, slide).words(words);
                if self.on_card { div().w_full().child(slider).into_any_element() } else { self.surface(slider, path) }
            }
            Part::Design(node) => design::draw(self, node, path),
            Part::OnDevice(piece) => div().w_full().child(self.page.runner(piece, self.cx)).into_any_element(),
            Part::Unknown => too_new(),
        }
    }

    /// Puts something on glass of its own, or lets it be when there is glass already.
    pub fn surface(&self, inside: impl IntoElement, path: &str) -> AnyElement {
        if self.page.room() == Room::Widget {
            return div().w_full().child(inside).into_any_element();
        }
        if self.on_card {
            let c = &self.style.colors;
            return div().w_full().p(px(16.)).rounded(px(14.)).bg(c.subtle_hover).child(inside).into_any_element();
        }
        div()
            .flex()
            .w_full()
            .child(Card::new().child(inside))
            .appears(SharedString::from(format!("{path} rises")))
            .into_any_element()
    }

    fn card(
        &mut self,
        title: Option<&str>,
        name: Option<&str>,
        color: Option<Color>,
        parts: &[Part],
        press: Option<&Act>,
        path: &str,
    ) -> AnyElement {
        let style = self.style.clone();
        let c = &style.colors;
        let tint = color.map_or(c.accent_text, |color| ink(color, &style));
        let was = std::mem::replace(&mut self.on_card, true);
        let inside = self.parts(parts, path);
        self.on_card = was;
        let head = (title.is_some() || name.is_some()).then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .children(name.map(|name| icon(name).size(px(16.)).text_color(tint)))
                .child(div().flex_1().min_w_0().text_strong(&style).child(title.unwrap_or_default().to_owned()))
        });
        let content = div().flex().flex_col().w_full().gap(px(14.)).children(head).children(inside);
        match press {
            Some(press) if !was => {
                let press = press.clone();
                let go = self.cx.listener(move |page, _, window, cx| page.press(&press, Map::new(), window, cx));
                let id = SharedString::from(path.to_owned());
                let tile = Tile::new(id, title.unwrap_or("Open").to_owned(), go).whole().child(content);
                Card::new().flush().child(tile).into_any_element()
            }
            _ => self.surface(content, path),
        }
    }

    pub fn button(&mut self, button: &ButtonPart, path: &str) -> Button {
        let pressed = button.clone();
        let answer = self.page.answer();
        // Once the conversation went on, one of them is what somebody chose, and none asks for attention any more.
        let is_chosen = matches!((answer, &button.press), (Some(said), Act::Ask(words)) if said.trim() == words.trim());
        let is_past = answer.is_some();
        let kind = match (button.primary, button.danger) {
            (_, true) => Kind::Danger,
            (true, _) if !is_past => Kind::Primary,
            _ => Kind::Standard,
        };
        let drawn = Button::new(SharedString::from(format!("{path} {}", button.label)), button.label.clone());
        if is_chosen {
            return drawn.icon(Icon::Check).disabled(true);
        }
        if self.page.is_held(path) {
            let button = button.clone();
            self.cx.defer_in(self.window, move |page, window, cx| page.press_now(&button, window, cx));
        }
        let place = path.to_owned();
        let drawn = drawn.kind(kind).on_click(self.cx.listener(move |page, _, window, cx| {
            cx.stop_propagation();
            page.press_button(&place, &pressed, window, cx);
        }));
        match icon_of(button) {
            Some(icon) => drawn.icon(icon),
            None => drawn,
        }
    }

    fn table(&mut self, columns: &[TableColumn], rows: &[TableRow], path: &str) -> AnyElement {
        let style = self.style.clone();
        let c = &style.colors;
        const GAP: f32 = 18.;
        let widths = widths(columns, rows);
        let least: Vec<f32> = widths.iter().map(|width| least_width(*width)).collect();
        let whole = least.iter().sum::<f32>() + GAP * least.len().saturating_sub(1) as f32 + 2. * f32::from(CARD_EDGE);
        let cell = |index: usize| {
            let number = columns.get(index).is_some_and(|column| column.number);
            div()
                .flex_basis(relative(0.))
                .map(|mut this| {
                    this.style().flex_grow = widths.get(index).copied();
                    this
                })
                .min_w(px(least.get(index).copied().unwrap_or_default()))
                .truncate()
                .when(number, |this| this.text_right())
        };
        let head = div()
            .flex()
            .gap(px(GAP))
            .px(CARD_EDGE)
            .py(px(8.))
            .text_caption(&style)
            .font_weight(FontWeight::MEDIUM)
            .children(columns.iter().enumerate().map(|(index, column)| cell(index).child(column.title.clone())));
        let mut lines: Vec<AnyElement> = Vec::new();
        for (number, row) in rows.iter().enumerate() {
            let cells = row.cells.iter().enumerate().map(|(index, words)| {
                let quiet = index > 0 && !columns.get(index).is_some_and(|column| column.number);
                cell(index).when(quiet, |this| this.text_color(c.text_secondary)).child(words.0.clone())
            });
            let line = div()
                .id((SharedString::from(path.to_owned()), number))
                .flex()
                .items_center()
                .gap(px(GAP))
                .min_h(px(40.))
                .px(CARD_EDGE)
                .line_above(&style)
                .text_body(&style)
                .children(cells.collect::<Vec<_>>());
            let name = row.cells.first().map_or("", |cell| &cell.0);
            lines.push(self.pressable(line, name, row.press.as_ref()).into_any_element());
        }
        let table = div().flex().flex_col().w_full().min_w(px(whole)).child(head).children(lines);
        // In a narrow window, somebody moves it sideways to see the rest. The wheel still moves the page.
        let id = SharedString::from(format!("{path} sideways"));
        let room = div().id(id).w_full().restrict_scroll_to_axis().scrolls_sideways();
        self.sheet(div().child(room.child(table)), path)
    }

    /// Glass without padding, for rows that reach the edges.
    pub fn sheet(&self, inside: Div, path: &str) -> AnyElement {
        let radius = self.style.metrics.card_radius;
        if self.page.room() == Room::Widget {
            return inside.into_any_element();
        }
        if self.on_card {
            // The edges of the card are the edges of the list, too.
            return div().mx(-CARD_EDGE).child(inside).into_any_element();
        }
        div()
            .relative()
            .w_full()
            .rounded(radius)
            .child(paper(radius))
            .child(div().relative().w_full().rounded(radius).overflow_hidden().child(inside))
            .appears(SharedString::from(format!("{path} rises")))
            .into_any_element()
    }
}

/// How much of a table each column gets, by the longest that stands in it. A short one is never cut for a long one.
fn widths(columns: &[TableColumn], rows: &[TableRow]) -> Vec<f32> {
    const LEAST: usize = 6;
    const MOST: usize = 28;
    let longest = |(index, column): (usize, &TableColumn)| {
        let cells = rows.iter().filter_map(|row| row.cells.get(index)).map(|cell| cell.0.chars().count());
        cells.chain([column.title.chars().count()]).max().unwrap_or_default().clamp(LEAST, MOST) as f32
    };
    columns.iter().enumerate().map(longest).collect()
}

/// A column never gets narrower than this. A day or a name says nothing without its end, and a sentence does.
fn least_width(letters: f32) -> f32 {
    const LETTER: f32 = 7.6;
    const ENOUGH: f32 = 17.;
    letters.min(ENOUGH) * LETTER
}

/// How far a slider goes at once if nobody says it: about a hundredth, and something people would count in.
fn usual_step(range: f64) -> f64 {
    if range <= 0. {
        return 1.;
    }
    let exact = range / 100.;
    let ten = 10_f64.powf(exact.log10().floor());
    [1., 2., 5., 10.].into_iter().map(|times| times * ten).find(|step| *step >= exact * 0.999).unwrap_or(ten)
}

/// The closest step, without the noise that adding fractions brings.
fn stepped(value: f64, least: f64, step: f64) -> f64 {
    let value = least + ((value - least) / step).round() * step;
    (value * 1e6).round() / 1e6
}

/// For a part that a newer hub made and this app cannot draw.
fn too_new() -> AnyElement {
    Notice::new(Tone::Info, "Update the app to see this").into_any_element()
}

fn kind_of(part: &Part) -> &'static str {
    match part {
        Part::Text { .. } => "text",
        Part::Markdown { .. } => "markdown",
        Part::Row { .. } => "row",
        Part::Grid { .. } => "grid",
        Part::Card { .. } => "card",
        Part::List { .. } => "list",
        Part::Board { .. } => "board",
        Part::Table { .. } => "table",
        Part::Stat { .. } => "stat",
        Part::Progress { .. } => "progress",
        Part::Chart { .. } => "chart",
        Part::Button(_) => "button",
        Part::Form(_) => "form",
        Part::Tabs { .. } => "tabs",
        Part::Search { .. } => "search",
        Part::Empty { .. } => "empty",
        Part::Divider => "divider",
        Part::Event { .. } => "event",
        Part::Agenda { .. } => "agenda",
        Part::Photos { .. } => "photos",
        Part::Files { .. } => "files",
        Part::Attachments { .. } => "attachments",
        Part::Devices { .. } => "devices",
        Part::Automation { .. } => "automation",
        Part::Drawing { .. } => "drawing",
        Part::Slider { .. } => "slider",
        Part::Design(_) => "design",
        Part::OnDevice(_) => "on device",
        Part::Unknown => "unknown",
    }
}

fn words(text: &str, size: Size, color: Option<Color>, style: &Style) -> Div {
    let c = &style.colors;
    let text = text.to_owned();
    let drawn = match size {
        Size::Small => div().text_caption(style),
        Size::Normal => div().text_body(style),
        Size::Heading => div().pt(px(10.)).text_subtitle(style),
        Size::Big => div().text_title(style),
    };
    let own = if size == Size::Small { c.text_tertiary } else { c.text };
    drawn.text_color(color.map_or(own, |color| ink(color, style))).child(text)
}

/// A bar that fills with light.
fn progress(path: &str, value: f32, color: Option<Hsla>, style: &Style) -> impl IntoElement {
    let c = &style.colors;
    let color = color.unwrap_or(c.accent);
    let filled = SpringAnimation::new(USUAL_SPRING).to(value.clamp(0., 1.));
    const HIGH: Pixels = px(6.);
    div().relative().w_full().h(HIGH).rounded_full().bg(c.control).child(
        div().absolute().left_0().top_0().h(HIGH).rounded_full().bg(color).with_spring(
            SharedString::from(format!("{path} fills")),
            filled,
            |this, value: f32| {
                let value = value.clamp(0., 1.);
                // Even a little has to look like something.
                this.when(value > 0., |this| this.w(relative(value)).min_w(HIGH))
            },
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slider_stops_at_numbers_that_people_count_in() {
        assert_eq!((usual_step(100.), usual_step(1.), usual_step(5000.), usual_step(24.)), (1., 0.01, 50., 0.5));
        assert_eq!(stepped(0.30000000004, 0., 0.1), 0.3);
        assert_eq!(stepped(17.4, 5., 5.), 15.);
    }

    #[test]
    fn a_column_gets_room_for_what_stands_in_it() {
        let label = |text: &str| hub_client::protocol::screens::Label(text.into());
        let column = |title: &str| TableColumn { title: title.into(), number: false };
        let rows = [TableRow { cells: vec![label("14 October 2026"), label("Rune")], press: None }];
        assert_eq!(widths(&[column("Day"), column("By"), column("Price")], &rows), [15., 6., 6.]);
    }
}
