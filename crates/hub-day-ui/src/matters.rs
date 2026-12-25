//! What needs somebody, and what can be done about it with one press.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Context, Div, Entity, MouseButton, Pixels, SharedString, Window, div, px};
use hub_client::protocol::{
    front::HomeSize,
    notices::{Notice, Weight},
};
use hub_ui::{
    ActiveStyle, Button, Icon, Kind, Picked, Picture, StyledText, Tile, menu, open_menu, over_photo, pane, sign,
    smooth, tile_words,
};

use crate::{Today, open};

/// One of them on Home. With enough room it says all of it, with what can be done about it. None when it is settled.
pub fn notice<V>(today: &Entity<Today>, id: &str, size: HomeSize, cx: &mut Context<V>) -> Option<AnyElement> {
    let notice = today.read(cx).for_all_eyes().into_iter().find(|notice| notice.id == id)?;
    Some(match size {
        // It is red with white words, whatever is behind it.
        _ if notice.weight == Weight::Danger => over_photo(cx, |cx| card(today, &notice, cx)).into_any_element(),
        HomeSize::Small => tile(&notice, cx),
        _ => card(today, &notice, cx),
    })
}

/// What one part of the hub noticed, for the page of that part. `part` is the start of the ids, such as `contacts`.
pub fn noticed_by(today: &Entity<Today>, part: &str, cx: &App) -> Vec<AnyElement> {
    let notices = today.read(cx).notices().into_iter();
    let its = notices.filter(|notice| notice.id.split_once(':').is_some_and(|(id, _)| id == part));
    its.map(|notice| row(today, &notice, cx)).collect()
}

/// What a click with the right button offers for one of them.
pub fn notice_choices(today: &Entity<Today>, id: &str, cx: &App) -> Option<(Vec<Picked>, Choose)> {
    let notice = today.read(cx).notices().into_iter().find(|notice| notice.id == id)?;
    Some((choices(&notice), Rc::new(choose(today, &notice))))
}

type Choose = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// In full. What matters stands on a pane, so that it is the first thing somebody sees.
fn card(today: &Entity<Today>, notice: &Notice, cx: &App) -> AnyElement {
    let style = cx.style();
    let radius = style.metrics.card_radius;
    let off = {
        let (today, notice) = (today.clone(), notice.clone());
        Button::icon_only("wave-off", Icon::Close, "Dismiss")
            .small()
            .on_click(move |_, _, cx| today.update(cx, |today, cx| today.wave_off(&notice, cx)))
    };
    let trouble = today.read(cx).trouble(&notice.id);
    let color = if trouble.is_some() { style.colors.critical } else { style.colors.text_secondary };
    let text = trouble.unwrap_or_else(|| notice.text.clone().into());
    let words = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(title(notice, cx).line_clamp(2).text_ellipsis())
        .when(!text.is_empty(), |this| {
            this.child(div().text_body(&style).text_color(color).line_clamp(4).text_ellipsis().child(text))
        })
        .when(!notice.presses.is_empty(), |this| this.child(div().pt(px(8.)).child(presses(today, notice, 3))));
    div()
        .relative()
        .when(notice.weight == Weight::Danger, |this| this.rounded(radius).bg(style.colors.danger))
        .when(notice.weight > Weight::Note, |this| this.child(pane(radius)))
        .child(
            div()
                .relative()
                .flex()
                .gap(px(12.))
                .pl(px(12.))
                .pr(px(8.))
                .py(px(12.))
                .child(sign_of(notice, cx))
                .child(words)
                .child(div().flex_none().mt(px(-4.)).child(off)),
        )
        .into_any_element()
}

/// On two lines, like everything beside it. It has no buttons: it can come where the cross of a [`card`] was a moment
/// ago, and a click too many must not settle anything.
fn tile(notice: &Notice, cx: &App) -> AnyElement {
    let thing = notice.opens.clone().or_else(|| notice.about.clone());
    let go = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
        if let Some(thing) = &thing {
            open(thing, window, cx);
        }
    };
    let words = tile_words(sign_of(notice, cx), notice.title.clone(), in_short(&notice.text).to_owned(), cx);
    let id = SharedString::from(format!("notice-{}", notice.id));
    Tile::new(id, format!("{}. {}", notice.title, notice.text), go).child(words).into_any_element()
}

/// The first sentence of a text that has more to say than there is room for. One alone is no text any more, and has no
/// full stop.
fn in_short(text: &str) -> &str {
    /// What fits on two lines.
    const FITS: usize = 64;
    /// Shorter than this it is an abbreviation, or says too little.
    const LEAST: usize = 12;
    let mut ends = text.match_indices(". ").map(|(at, _)| at).filter(|at| *at >= LEAST);
    match ends.next() {
        Some(_) if text.chars().count() <= FITS => text,
        Some(end) => &text[..end],
        None => text.strip_suffix('.').unwrap_or(text),
    }
}

/// Says that something private needs somebody, but not what, because anybody in the room can read it. `show` tells them.
pub fn private_tile(
    today: &Entity<Today>,
    show: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> Option<AnyElement> {
    let today = today.read(cx);
    if !today.is_private_urgent() {
        return None;
    }
    let big = match today.private() {
        1 => "1 private item needs attention".to_owned(),
        count => format!("{count} private items need attention"),
    };
    let small = "Open to show details";
    let lock = sign(Icon::Named("lock").size(px(20.)), cx);
    let line = Tile::new("private-notices", format!("{big}. {small}"), move |_, window, cx| show(window, cx));
    Some(line.child(tile_words(lock, big, small, cx)).into_any_element())
}

fn sign_of(notice: &Notice, cx: &App) -> Div {
    sign(Picture::new(&notice.icon).size(px(20.)), cx)
}

/// All of them side by side. Each one keeps its column for as long as it is there, so that nothing jumps when another one
/// is settled: what is below glides into its place.
#[derive(Default)]
pub struct Columns(Vec<Vec<Row>>);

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

    /// Opens what is new, once it has been there closed.
    pub fn come_in(&mut self) {
        let rows = self.0.iter_mut().flatten().filter(|row| row.moves == Moves::In);
        rows.for_each(|row| row.moves = Moves::Not);
    }

    /// Forgets what has closed.
    pub fn clear(&mut self) {
        self.0.iter_mut().for_each(|side| side.retain(|row| row.moves != Moves::Out));
    }

    pub fn draw(&self, today: &Entity<Today>, cx: &App) -> Option<AnyElement> {
        const GAP: Pixels = px(8.);
        if self.0.iter().all(Vec::is_empty) {
            return None;
        }
        let sides = self.0.iter().map(|side| {
            let rows = side.iter().map(|Row { notice, moves }| {
                smooth(SharedString::from(format!("row-{}", notice.id)))
                    .in_gap(GAP)
                    .folded(*moves != Moves::Not)
                    .child(row(today, notice, cx))
            });
            div().flex().flex_col().flex_1().min_w_0().gap(GAP).children(rows.collect::<Vec<_>>())
        });
        Some(div().flex().gap(GAP).children(sides.collect::<Vec<_>>()).into_any_element())
    }
}

fn row(today: &Entity<Today>, notice: &Notice, cx: &App) -> AnyElement {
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

/// The buttons, the best one first. Only the first one of something that matters stands out.
fn presses(today: &Entity<Today>, notice: &Notice, most: usize) -> Div {
    let buttons = notice.presses.iter().take(most).enumerate().map(|(index, press)| {
        let (today, notice, press) = (today.clone(), notice.clone(), press.clone());
        let id = SharedString::from(format!("press-{index}-{}", notice.id));
        let kind = if index == 0 && notice.weight > Weight::Note { Kind::Primary } else { Kind::Standard };
        Button::new(id, press.label.clone()).small().kind(kind).on_click(move |_, _, cx| {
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
        assert_eq!(
            in_short("Sunday at 15:00. Rose asks if you are coming."),
            "Sunday at 15:00. Rose asks if you are coming."
        );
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
