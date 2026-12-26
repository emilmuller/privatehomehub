//! What needs somebody, and what can be done about it with one press.

use std::{rc::Rc, time::Duration};

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, Entity, Hsla, MouseButton, Pixels, SharedString, Task, Window, div, px};
use hub_client::protocol::notices::{Notice, Thing, Weight};
use hub_ui::{
    ActiveStyle, Button, Icon, Picked, Picture, StyledText, TILE_ROW, high, menu, open_menu, over_photo, smooth,
    tile_picture, tile_row,
};

use crate::{Today, open};

/// The start of the ids of what the assistant suggests and did.
const ASSISTANT: &str = "assistant";

/// How high [`danger`] is at least, for [`high`].
const DANGER: f32 = 64.;

/// One of several on Home, in a row that is this `wide`, with what can be done about it at the end.
pub fn notice_row(today: &Entity<Today>, notice: &Notice, wide: Pixels, cx: &App) -> AnyElement {
    /// With this much room there is a second button.
    const TWO: Pixels = px(430.);
    let style = cx.style();
    // More of it is there one click away.
    let (text, color) = text_of(today, notice, in_short(&notice.text), cx);
    let has_presses = !notice.presses.is_empty();
    let buttons = has_presses.then(|| presses(today, notice, if wide >= TWO { 2 } else { 1 }).into_any_element());
    let row = tile_row(sign_of(today, notice, cx), notice.title.clone(), text, color, buttons, cx);
    let row = row.h(high(TILE_ROW)).mx(px(-8.)).px(px(8.)).rounded(px(10.));
    leads_on(row, today, notice)
        .hover(|this| this.bg(style.colors.subtle_hover))
        .active(|this| this.bg(style.colors.subtle_pressed))
        .into_any_element()
}

/// The only one on Home, with all that there is to say about it.
pub fn notice_alone(today: &Entity<Today>, notice: &Notice, cx: &App) -> AnyElement {
    let style = cx.style();
    let (text, color) = text_of(today, notice, &notice.text, cx);
    let title = div().text_strong(&style).line_clamp(2).text_ellipsis().child(notice.title.clone());
    let text = div().text_note(&style).text_color(color).line_clamp(3).text_ellipsis().child(text);
    let said = div().flex().flex_1().min_h_0().gap(px(12.)).child(tile_picture(sign_of(today, notice, cx)));
    let said = said.child(div().flex_1().min_w_0().child(title).child(text));
    let buttons = (!notice.presses.is_empty()).then(|| presses(today, notice, 3));
    let all = div().flex().flex_col().flex_1().min_h_0().gap(px(8.)).child(said).children(buttons);
    leads_on(all, today, notice).into_any_element()
}

/// That somebody may get hurt, across all of Home. It is red with white words, whatever is behind it.
pub fn danger<V>(today: &Entity<Today>, notice: &Notice, radius: Pixels, cx: &mut Context<V>) -> AnyElement {
    let red = cx.style().colors.danger;
    let draw = |cx: &mut Context<V>| {
        let style = cx.style();
        let (text, _) = text_of(today, notice, &notice.text, cx);
        let buttons = presses(today, notice, 2).into_any_element();
        let row =
            tile_row(sign_of(today, notice, cx), notice.title.clone(), text, style.colors.text, Some(buttons), cx);
        leads_on(row.min_h(high(DANGER)).px(px(16.)).rounded(radius).bg(red), today, notice)
    };
    over_photo(cx, draw).into_any_element()
}

/// What it says, or why something that somebody tried has not worked.
fn text_of(today: &Entity<Today>, notice: &Notice, text: &str, cx: &App) -> (SharedString, Hsla) {
    let c = &cx.style().colors;
    match today.read(cx).trouble(&notice.id) {
        Some(trouble) => (trouble, c.critical),
        None => (text.to_owned().into(), c.text_secondary),
    }
}

/// All of it leads to what it is about, and a click with the right button offers the rest.
fn leads_on(content: Div, today: &Entity<Today>, notice: &Notice) -> gpui_kit::Stateful<Div> {
    let thing = notice.opens.clone().or_else(|| notice.about.clone());
    with_menu(content, today, notice)
        .group(group_of(notice))
        .role(gpui_kit::Role::Link)
        .aria_label(format!("{}. {}", notice.title, notice.text))
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            if let Some(thing) = &thing {
                open(thing, window, cx);
            }
        })
}

fn group_of(notice: &Notice) -> SharedString {
    format!("of-{}", notice.id).into()
}

/// Its picture. Under the pointer there is a small cross at its corner, which dismisses it.
fn sign_of(today: &Entity<Today>, notice: &Notice, cx: &App) -> Div {
    const CROSS: Pixels = px(18.);
    let style = cx.style();
    let light = style.colors.text;
    let ink = if style.dark || style.on_photo { gpui_kit::black() } else { gpui_kit::white() };
    let wave_off = choose(today, notice);
    let cross = div()
        .id(SharedString::from(format!("dismiss-{}", notice.id)))
        .role(gpui_kit::Role::Button)
        .aria_label("Dismiss")
        .tooltip(|window, cx| Tooltip::new("Dismiss").build(window, cx))
        .absolute()
        .top(px(-7.))
        .left(px(-7.))
        .size(CROSS)
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(light)
        .opacity(0.)
        .group_hover(group_of(notice), |this| this.opacity(1.))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            wave_off(0, window, cx);
        })
        .child(Icon::Close.size(px(10.)).text_color(ink));
    div().relative().child(Picture::new(&notice.icon).size(px(26.)).grey(style.on_photo)).child(cross)
}

/// What one part of the hub noticed, for the page of that part. `part` is the start of the ids, such as `contacts`.
pub fn noticed_by(today: &Entity<Today>, part: &str, cx: &App) -> Vec<AnyElement> {
    let notices = today.read(cx).notices().into_iter();
    let its = notices.filter(|notice| notice.id.split_once(':').is_some_and(|(id, _)| id == part));
    its.map(|notice| row(today, &notice, cx)).collect()
}

/// What the assistant did because of something or offers to do about it, such as a note on the wall, the newest first.
pub fn offered_about(today: &Entity<Today>, thing: &Thing, cx: &App) -> Vec<Notice> {
    let is_it = |notice: &Notice| {
        notice.about.as_ref() == Some(thing) && notice.id.split_once(':').is_some_and(|(id, _)| id == ASSISTANT)
    };
    today.read(cx).notices().into_iter().filter(is_it).collect()
}

/// One of these on the thing itself, with everything about it.
pub fn offered(today: &Entity<Today>, notice: &Notice, cx: &App) -> AnyElement {
    row(today, notice, cx)
}

/// What a click with the right button offers for one of them.
pub fn notice_choices(today: &Entity<Today>, id: &str, cx: &App) -> Option<(Vec<Picked>, Choose)> {
    let notice = today.read(cx).notices().into_iter().find(|notice| notice.id == id)?;
    Some((choices(&notice), Rc::new(choose(today, &notice))))
}

type Choose = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// The first sentence of a text that has more to say than there is room for. One alone is no text any more, and has no
/// full stop.
fn in_short(text: &str) -> &str {
    /// What fits on one line, beside a button.
    const FITS: usize = 38;
    /// Shorter than this it is an abbreviation, or says too little.
    const LEAST: usize = 12;
    let mut ends = text.match_indices(". ").map(|(at, _)| at).filter(|at| *at >= LEAST);
    match ends.next() {
        Some(_) if text.chars().count() <= FITS => text,
        Some(end) => &text[..end],
        None => text.strip_suffix('.').unwrap_or(text),
    }
}

/// All of them side by side. Each one keeps its column for as long as it is there, so that nothing jumps when another one
/// is settled: what is below glides into its place.
#[derive(Default)]
pub struct Columns(Vec<Vec<Row>>);

/// Longer than one picture takes to be drawn, and than a row takes to close.
const A_FRAME: Duration = Duration::from_millis(16);
const CLOSES: Duration = Duration::from_millis(220);

struct Row {
    notice: Notice,
    moves: Moves,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Moves {
    /// It makes room for itself.
    In,
    Not,
    /// It is settled, and closes.
    Out,
}

impl Columns {
    /// Takes over what there is now, the most important first. Tells whether something has to come in or go out, see
    /// [`Self::come_in`] and [`Self::clear`].
    pub fn take(&mut self, notices: &[Notice], count: usize) -> bool {
        // The first ones do not come one by one.
        let is_new = self.0.len() != count || self.0.iter().all(Vec::is_empty);
        if is_new {
            self.0 = (0..count).map(|_| Vec::new()).collect();
        }
        let mut before: Vec<Vec<Row>> = self.0.iter_mut().map(std::mem::take).collect();
        let mut has_moved = false;
        // Those that are new go where there is the most room, after the others have taken their places.
        let has = |side: &[Row], notice: &Notice| side.iter().any(|row| row.notice.id == notice.id);
        let mut left: Vec<usize> =
            before.iter().map(|side| notices.iter().filter(|notice| has(side, notice)).count()).collect();
        for notice in notices {
            let there = before.iter().position(|side| has(side, notice));
            let side = there.unwrap_or_else(|| (0..count).min_by_key(|side| left[*side]).unwrap_or(0));
            let mut moves = Moves::Not;
            if there.is_none() {
                left[side] += 1;
                if !is_new {
                    (moves, has_moved) = (Moves::In, true);
                }
            } else if before[side].iter().any(|row| row.notice.id == notice.id && row.moves == Moves::In) {
                moves = Moves::In;
            }
            self.0[side].push(Row { notice: notice.clone(), moves });
        }
        for (side, before) in self.0.iter_mut().zip(&mut before) {
            for (index, row) in before.drain(..).enumerate() {
                if !has(side, &row.notice) {
                    has_moved |= row.moves != Moves::Out;
                    side.insert(index.min(side.len()), Row { moves: Moves::Out, ..row });
                }
            }
        }
        has_moved
    }

    /// Opens what is new and forgets what has closed, once [`Self::take`] says that something moves. `find` is where
    /// whoever draws them keeps them.
    pub fn go_on<V: 'static>(find: fn(&mut V) -> &mut Self, cx: &mut Context<V>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            for (wait, go) in [(A_FRAME, Self::come_in as fn(&mut Self)), (CLOSES, Self::clear)] {
                cx.background_executor().timer(wait).await;
                let is_there = this.update(cx, |this, cx| {
                    go(find(this));
                    cx.notify();
                });
                if is_there.is_err() {
                    return;
                }
            }
        })
    }

    /// Opens what is new, once it has been there closed.
    fn come_in(&mut self) {
        let rows = self.0.iter_mut().flatten().filter(|row| row.moves == Moves::In);
        rows.for_each(|row| row.moves = Moves::Not);
    }

    /// Forgets what has closed.
    fn clear(&mut self) {
        self.0.iter_mut().for_each(|side| side.retain(|row| row.moves != Moves::Out));
    }

    /// `row` draws one of them, with `gap` between them.
    pub fn draw(&self, gap: Pixels, row: impl Fn(&Notice) -> AnyElement) -> Option<AnyElement> {
        if self.0.iter().all(Vec::is_empty) {
            return None;
        }
        let sides = self.0.iter().map(|side| {
            let rows = side.iter().map(|Row { notice, moves }| {
                smooth(SharedString::from(format!("row-{}", notice.id)))
                    .in_gap(gap)
                    .folded(*moves != Moves::Not)
                    .child(row(notice))
            });
            div().flex().flex_col().flex_1().min_w_0().gap(gap).children(rows.collect::<Vec<_>>())
        });
        Some(div().flex().gap(gap).children(sides.collect::<Vec<_>>()).into_any_element())
    }
}

/// One of them on a page, with everything about it.
pub(crate) fn row(today: &Entity<Today>, notice: &Notice, cx: &App) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let trouble = today.read(cx).trouble(&notice.id);
    let color = if trouble.is_some() { c.critical } else { c.text_secondary };
    let text = trouble.unwrap_or_else(|| notice.text.clone().into());
    let id = |part: &str| SharedString::from(format!("{part}-{}", notice.id));
    let more = menu(
        id("more"),
        Button::icon_only(id("more-button"), Icon::More, "More").small(),
        gpui_kit::Anchor::TopRight,
        choices(notice),
        choose(today, notice),
    );
    let has_presses = !notice.presses.is_empty();
    let row = div()
        .flex()
        .gap(px(12.))
        .px(px(12.))
        .py(px(10.))
        .rounded(style.metrics.card_radius)
        .bg(c.text.opacity(if style.dark { 0.05 } else { 0.035 }))
        .child(div().flex_none().child(Picture::new(&notice.icon).size(px(26.))))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(title(notice, cx))
                .when(!text.is_empty(), |this| this.child(div().text_body(&style).text_color(color).child(text)))
                .when(has_presses, |this| this.child(div().pt(px(6.)).child(presses(today, notice, 3)))),
        )
        .child(more);
    with_menu(row, today, notice).into_any_element()
}

/// What is the matter, which leads to the thing itself.
fn title(notice: &Notice, cx: &App) -> gpui_kit::Stateful<Div> {
    let style = cx.style();
    let thing = notice.opens.clone().or_else(|| notice.about.clone());
    let words =
        div().id(SharedString::from(format!("title-{}", notice.id))).text_strong(&style).child(notice.title.clone());
    match thing {
        Some(thing) => words
            .role(gpui_kit::Role::Link)
            .hover(|this| this.underline())
            .on_click(move |_, window, cx| open(&thing, window, cx)),
        None => words,
    }
}

/// The buttons, the best one first. None of them stands out, because they are about many things and not the one thing that
/// somebody came to do.
fn presses(today: &Entity<Today>, notice: &Notice, most: usize) -> Div {
    let buttons = notice.presses.iter().take(most).enumerate().map(|(index, press)| {
        let (today, notice, press) = (today.clone(), notice.clone(), press.clone());
        let id = SharedString::from(format!("press-{index}-{}", notice.id));
        Button::new(id, press.label.clone()).small().on_click(move |_, _, cx| {
            // The line that it stands on leads somewhere else.
            cx.stop_propagation();
            today.update(cx, |today, cx| today.press(&notice, &press, cx));
        })
    });
    div().flex().flex_wrap().flex_none().gap(px(6.)).children(buttons)
}

/// What else can be done about any of them.
fn choices(notice: &Notice) -> Vec<Picked> {
    let mut choices = vec![Picked::from("Dismiss").icon(Icon::Close)];
    if notice.weight < Weight::Danger {
        choices.push(Picked::from("Don't notify me about this again").icon(Icon::Named("bell")));
    }
    choices
}

/// Does what was picked from [`choices`].
fn choose(today: &Entity<Today>, notice: &Notice) -> impl Fn(usize, &mut Window, &mut App) + 'static {
    let (today, notice) = (today.clone(), notice.clone());
    move |index, _, cx| {
        today.update(cx, |today, cx| match index {
            0 => today.wave_off(&notice, cx),
            _ => today.never_again(&notice, cx),
        });
    }
}

fn with_menu(content: Div, today: &Entity<Today>, notice: &Notice) -> gpui_kit::Stateful<Div> {
    let (choices, choose) = (choices(notice), std::rc::Rc::new(choose(today, notice)));
    content.id(SharedString::from(format!("notice-{}", notice.id))).on_mouse_down(
        MouseButton::Right,
        move |event, window, cx| {
            cx.stop_propagation();
            let choose = choose.clone();
            open_menu(event.position, choices.clone(), move |index, window, cx| choose(index, window, cx), window, cx);
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_text_becomes_its_first_sentence() {
        assert_eq!(in_short("Until 20:00."), "Until 20:00");
        assert_eq!(in_short("Sunday at 15:00. Rose asks you."), "Sunday at 15:00. Rose asks you.");
        assert_eq!(in_short("Sunday at 15:00. Rose asks if you are coming."), "Sunday at 15:00");
        let long = "10 GB of 271 GB left. When it's full, nothing new can be saved. Delete what you don't need.";
        assert_eq!(in_short(long), "10 GB of 271 GB left");
        let long = "Dr. Holm has time on Monday, on Tuesday and on Friday. Which of these days is best for all of you?";
        assert_eq!(in_short(long), "Dr. Holm has time on Monday, on Tuesday and on Friday");
    }

    fn notices(names: &str) -> Vec<Notice> {
        let notice = |name: char| Notice {
            id: name.into(),
            kind: "late".into(),
            icon: "🧹".into(),
            title: name.into(),
            text: String::new(),
            weight: Weight::Note,
            at: None,
            people: vec![],
            private: false,
            about: None,
            opens: None,
            presses: vec![],
        };
        names.chars().map(notice).collect()
    }

    fn sides(columns: &Columns) -> Vec<String> {
        let name = |row: &Row| match row.moves {
            Moves::In => format!("+{}", row.notice.id),
            Moves::Not => row.notice.id.clone(),
            Moves::Out => format!("-{}", row.notice.id),
        };
        columns.0.iter().map(|side| side.iter().map(name).collect()).collect()
    }

    #[test]
    fn everything_keeps_its_column_when_something_is_settled_or_comes() {
        let mut columns = Columns::default();
        assert!(!columns.take(&notices("abcde"), 2));
        assert_eq!(sides(&columns), ["ace", "bd"]);
        assert!(columns.take(&notices("bcde"), 2));
        assert_eq!(sides(&columns), ["-ace", "bd"]);
        assert!(!columns.take(&notices("bcde"), 2), "it is on its way already");
        columns.clear();
        // What is new and important goes to the top.
        assert!(columns.take(&notices("xbcde"), 2));
        assert_eq!(sides(&columns), ["+xce", "bd"]);
        columns.come_in();
        assert_eq!(sides(&columns), ["xce", "bd"]);
        // In a narrower window everything is arranged anew.
        assert!(!columns.take(&notices("xbcde"), 1));
        assert_eq!(sides(&columns), ["xbcde"]);
    }
}
