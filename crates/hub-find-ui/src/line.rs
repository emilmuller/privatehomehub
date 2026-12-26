//! One thing in a list of what was found.

use std::ops::Range;

use gpui_kit::prelude::*;
use gpui_kit::{App, Div, ElementId, FontWeight, HighlightStyle, Role, Stateful, div, px};
use hub_app::{Hit, Reference, seen_by, seen_by_icon, words::ago};
use hub_client::protocol::search::Found;
use hub_files_ui::Shelf;
use hub_ui::{ActiveStyle, AppIcon, StyledText, high, region};
use hub_views::kinds::{kind_in_words, places_in_words};
use jiff::{Timestamp, ZonedDateTime, civil::Time, tz::TimeZone};
use uuid::Uuid;

/// Between photos.
pub const PICTURE_GAP: f32 = 7.;

const LINE: f32 = 38.;
/// With the words around what was found.
const HIGH_LINE: f32 = 54.;

/// Draws one of them. Whoever shows the list says what a click does.
pub fn line(id: impl Into<ElementId>, hit: &Hit, is_chosen: bool, shelf: &Shelf, cx: &mut App) -> Stateful<Div> {
    let style = cx.style();
    let c = &style.colors;
    let light = HighlightStyle { color: Some(c.text), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
    let text = (!hit.text.is_empty()).then(|| {
        let marks = hit.marks.iter().map(|range| (range.clone(), light));
        let text = gpui_kit::StyledText::new(hit.text.clone()).with_highlights(marks);
        div().truncate().text_caption(&style).text_color(c.text_secondary).child(text)
    });
    let picture = match hit.picture {
        Some(picture) => shelf.square(picture, px(28.), hit.icon, cx),
        None if hit.is_place => AppIcon::new(hit.icon, px(24.)).into_any_element(),
        None => hit.icon.size(px(16.)).text_color(hit.color.unwrap_or(c.text_secondary)).into_any_element(),
    };
    div()
        .id(id)
        .role(Role::ListItem)
        .aria_label(hit.title.clone())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(12.))
        .h(high(if hit.text.is_empty() { LINE } else { HIGH_LINE }))
        .px(px(12.))
        .rounded(style.metrics.control_radius)
        .when(is_chosen, |this| this.bg(c.selected))
        .child(div().flex_none().flex().justify_center().w(px(28.)).child(picture))
        .child(
            div().flex_1().min_w_0().child(div().truncate().text_body(&style).child(hit.title.clone())).children(text),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .text_caption(&style)
                .text_color(c.text_tertiary)
                .children(hit.seen_by.map(|audience| {
                    let sign = seen_by_icon(audience).size(px(13.)).flex_none();
                    div().id("seen-by").aria_label(format!("Visible to: {}", seen_by(audience, cx))).child(sign)
                }))
                .child(div().max_w(px(240.)).truncate().child(hit.note.clone())),
        )
}

/// Photos next to each other, for whoever remembers what one looks like and not what it's called. Under them stands what
/// is known about the one that is chosen.
pub fn picture_line(pictures: Vec<Stateful<Div>>) -> Div {
    div().flex().flex_none().gap(px(PICTURE_GAP)).px(px(6.)).pb(px(PICTURE_GAP)).children(pictures)
}

/// One of them, `side` wide and high.
pub fn picture(
    id: impl Into<ElementId>,
    hit: &Hit,
    side: f32,
    is_chosen: bool,
    shelf: &Shelf,
    cx: &mut App,
) -> Option<Stateful<Div>> {
    let c = cx.style().colors.clone();
    let square = shelf.tile(hit.picture?, px(side), px(10.), hit.icon, cx);
    // The ring is around the photo and covers nothing of it.
    let ring = div().absolute().inset(px(-3.)).rounded(px(13.)).border_2().border_color(c.accent);
    Some(
        div()
            .id(id)
            .role(Role::ListItem)
            .aria_label(format!("{}, {}", hit.title, hit.note))
            .relative()
            .flex_none()
            .rounded(px(10.))
            .bg(c.subtle_hover)
            .cursor_pointer()
            .child(square)
            .when(is_chosen, |this| this.child(ring)),
    )
}

/// What stands under photos about one of them.
pub fn about_picture(hit: &Hit, cx: &App) -> Div {
    let style = cx.style();
    let words = [&hit.text, &hit.note].into_iter().filter(|words| !words.is_empty());
    let words = words.map(|words| words.to_string()).collect::<Vec<_>>().join(" · ");
    div().flex_none().px(px(12.)).pb(px(4.)).truncate().text_caption(&style).child(words)
}

/// The photo to show for it.
fn photo_of(found: &Found) -> Option<Uuid> {
    matches!(found.kind.as_str(), "photo" | "video" | "picture").then_some(found.id)
}

/// Something that the hub found, with where it is and the words around it.
pub fn hit(found: &Found, cx: &App) -> Hit {
    let thing = Reference::from(found);
    let title = if found.title.is_empty() { &found.text } else { &found.title };
    let mut note: Vec<String> = found.page.map(|page| format!("Page {page}")).into_iter().collect();
    // Where it is tells what it is. Without that, an album could pass for the event with the same name.
    let places: Vec<_> = places_in_words(&found.kind, &found.within).collect();
    note.push(match found.kind.as_str() {
        "mail" if !found.within.is_empty() => sender(&found.within).to_owned(),
        kind if places.is_empty() => kind_in_words(kind),
        _ => places.join(", "),
    });
    note.extend(found.at.map(|at| if found.kind == "event" { on(at) } else { ago(at) }));
    let way = thing.way(cx);
    let mut hit = Hit::new(thing.icon(), title.clone(), note.join(" · "), move |window, cx| {
        if let Some(way) = &way {
            way(window, cx);
        }
    });
    hit.seen_by = Some(found.audience);
    hit.picture = photo_of(found);
    // The words are often only the title once more.
    let is_worth_it = !found.text.is_empty() && (found.source != "home" || says_more(found));
    if *title != found.text && is_worth_it {
        let (text, marks) = plain(&found.text, &found.marks);
        (hit.text, hit.marks) = (text.into(), marks);
    }
    hit
}

/// Who wrote a mail, without their address if there is a name too. That one stands in the mail.
fn sender(within: &str) -> &str {
    within.split_once(" <").map_or(within, |(name, _)| name)
}

/// Whether somebody looks for a word that stands neither in the title nor in the place. Nobody reads what a database says
/// about something for any other reason.
fn says_more(found: &Found) -> bool {
    let shown = format!("{} {}", found.title, found.within).to_lowercase();
    let word = |(from, to): &(u32, u32)| found.text.get(*from as usize..*to as usize);
    found.marks.iter().filter_map(word).any(|word| !shown.contains(&word.to_lowercase()))
}

/// The text without the signs of Markdown, and where the marks are in it then.
fn plain(text: &str, marks: &[(u32, u32)]) -> (String, Vec<Range<usize>>) {
    let mut plain = String::with_capacity(text.len());
    // Where each byte of the text has gone.
    let mut places = Vec::with_capacity(text.len() + 1);
    let mut rest = text.chars().peekable();
    while let Some(letter) = rest.next() {
        places.extend(std::iter::repeat_n(plain.len(), letter.len_utf8()));
        let is_after_space = plain.is_empty() || plain.ends_with(' ');
        // A dash between two spaces is one of a list, because the text is on one line.
        let is_sign = matches!(letter, '*' | '#' | '`' | '|')
            || is_after_space && (letter == ' ' || letter == '-' && rest.peek() == Some(&' '));
        if !is_sign {
            plain.push(letter);
        }
    }
    places.push(plain.len());
    let moved = |(from, to): &(u32, u32)| {
        let range = *places.get(*from as usize)?..*places.get(*to as usize)?;
        (!range.is_empty()).then_some(range)
    };
    let marks = marks.iter().filter_map(moved).collect();
    (plain, marks)
}

/// Such as `Fri 14 Feb 2027, 18:00`. The year is only there if it is another one, and the time if there is one.
fn on(at: Timestamp) -> String {
    let (at, now) = (at.to_zoned_datetime(TimeZone::system()), ZonedDateTime::now());
    let day = at.strftime(if at.year() == now.year() { "%a %-d %b" } else { "%a %-d %b %Y" });
    if at.time() == Time::midnight() { day.to_string() } else { format!("{day}, {}", region().time(at.time())) }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn what_the_database_says_is_shown_for_words_that_are_nowhere_else() {
        let text = "calendar: Kids location: the Sports Hall attends Leo Berg";
        let says_more = |word: &str| {
            let from = text.find(word).unwrap() as u32;
            let found = json!({
                "source": "home", "id": Uuid::nil(), "kind": "event", "title": "Judo with leo", "within": "Kids",
                "text": text, "marks": [[from, from + word.len() as u32]], "score": 1.0,
            });
            super::says_more(&serde_json::from_value(found).unwrap())
        };
        assert!(says_more("Sports"));
        assert!(!says_more("Leo") && !says_more("Kids"));
    }

    #[test]
    fn the_signs_of_markdown_are_left_out() {
        let text = "… - To fill up the **boiler**, open the tap - *Blåser* # Ås";
        let at = |word: &str| text.find(word).map(|from| (from as u32, (from + word.len()) as u32)).unwrap();
        let (plain, marks) = plain(text, &[at("boiler"), at("Blåser"), at("Ås")]);
        assert_eq!(plain, "… To fill up the boiler, open the tap Blåser Ås");
        assert_eq!(marks.into_iter().map(|mark| &plain[mark]).collect::<Vec<_>>(), ["boiler", "Blåser", "Ås"]);
        assert_eq!(super::plain("well-known 5 - 3", &[]).0, "well-known 5 3");
    }
}
