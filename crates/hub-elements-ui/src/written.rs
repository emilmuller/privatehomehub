//! What people write. Most of it is plain, and then it stays exactly as it was typed. But everybody can use the same
//! things as the AI: bold and italic words, lists, tables, code, diagrams and formulas.
//!
//! People write the way they know from other apps, which is not quite Markdown: `*bold*` has one star, a new line is a
//! new line, and `2 * 3 * 4` is a sum.

use std::{collections::HashMap, ops::Range};

use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Entity, HighlightStyle, Hsla, Role, StyleRefinement, UnderlineStyle, base::SelectableText, div, px,
};
use hub_ui::{ActiveStyle, Icon};

use crate::{look, ready, with_figures};

/// How wide a diagram may be, which fits in every place where people write.
const WIDE: f32 = 576.;

/// What people wrote in one place, such as the messages of a chat, laid out where it is more than plain words.
#[derive(Default)]
pub struct Writings {
    laid: HashMap<u64, Laid>,
    /// As small as the rest of the app, and not larger for reading.
    is_small: bool,
}

struct Laid {
    text: String,
    /// Nothing for plain words.
    shown: Option<Shown>,
}

struct Shown {
    state: Entity<TextViewState>,
    /// It has a table or a picture in it, which are not made for a colored bubble.
    is_sheet: bool,
    /// Diagrams take the room they get, so this has to give them some.
    is_wide: bool,
}

impl Writings {
    /// For short things that stand below something else, such as comments.
    pub fn small() -> Self {
        Self { is_small: true, ..Self::default() }
    }

    /// Draws what somebody wrote, to select, with a button for each page it leads to. `id` stands for the message, or whatever it is.
    /// `is_colored` says that it stands on the color of the app.
    pub fn draw(&mut self, id: u64, text: &str, ink: Hsla, is_colored: bool, cx: &mut App) -> AnyElement {
        let style = cx.style();
        if self.laid.get(&id).is_none_or(|laid| laid.text != text) {
            let shown = markdown(text).map(|(markdown, is_sheet)| Shown {
                state: cx.new(|cx| TextViewState::markdown(&ready(&markdown), cx)),
                is_sheet,
                is_wide: text.contains("```mermaid"),
            });
            self.laid.insert(id, Laid { text: text.to_owned(), shown });
        }
        let (size, height) = match self.is_small {
            true => (style.metrics.body, px(20.)),
            false => (look::text_size(&style), px(22.)),
        };
        let links = links(text);
        let pages: Vec<AnyElement> =
            links.iter().take(3).enumerate().map(|(at, link)| page(at, &text[link.clone()], ink)).collect();
        let words = match self.laid.get(&id).and_then(|laid| laid.shown.as_ref()) {
            Some(Shown { state, is_sheet, is_wide }) => {
                let is_sheet = *is_sheet && is_colored;
                let ink = if is_sheet { style.colors.text } else { ink };
                let words = with_figures(TextView::new(state))
                    .selectable(true)
                    .style(look::markdown(&style, cx))
                    .text_size(size)
                    .line_height(height)
                    .text_color(ink)
                    .list_style(StyleRefinement::default().text_color(ink.opacity(0.75)));
                let sheet = div()
                    .when(is_sheet, |this| {
                        this.mx(px(-9.)).my(px(-3.)).px(px(12.)).py(px(8.)).rounded(px(9.)).bg(style.colors.flyout)
                    })
                    .child(words);
                div()
                    .when(*is_wide, |this| this.w(px(WIDE)).max_w_full())
                    .child(sheet)
                    .into_any_element()
            }
            None => {
                let shown = HighlightStyle {
                    underline: Some(UnderlineStyle { thickness: px(1.), color: None, wavy: false }),
                    ..HighlightStyle::default()
                };
                SelectableText::new(("words", id), text.to_owned())
                    .in_paint_order()
                    .highlights(links.iter().map(|range| (range.clone(), shown)))
                    .into_any_element()
            }
        };
        div()
            .text_size(size)
            .line_height(height)
            .text_color(ink)
            .child(words)
            .when(!pages.is_empty(), |this| {
                this.child(div().flex().flex_wrap().gap(px(6.)).pt(px(7.)).pb(px(3.)).children(pages))
            })
            .into_any_element()
    }
}

fn page(index: usize, url: &str, ink: Hsla) -> AnyElement {
    let url = url.to_owned();
    let name = url.split("://").nth(1).unwrap_or(&url).split('/').next().unwrap_or_default().to_owned();
    div()
        .id(("page", index))
        .role(Role::Link)
        .aria_label(format!("Open {name}"))
        .flex()
        .items_center()
        .gap(px(7.))
        .px(px(10.))
        .h(px(30.))
        .rounded(px(10.))
        .bg(ink.opacity(0.09))
        .hover(|this| this.bg(ink.opacity(0.16)))
        .cursor_pointer()
        .text_size(px(13.))
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            cx.open_url(&url);
        })
        .child(Icon::Globe.size(px(14.)))
        .child(name)
        .into_any_element()
}

/// The addresses of web pages in a text, as ranges of bytes.
pub fn links(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut start = 0;
    for part in text.split_inclusive(char::is_whitespace) {
        let word = part.trim_end();
        let inner = word.trim_start_matches(['(', '<', '"', '“']);
        let skipped = word.len() - inner.len();
        let inner = inner.trim_end_matches(['.', ',', ')', '!', '?', ':', ';', '>', '"', '”']);
        let rest = inner.strip_prefix("https://").or_else(|| inner.strip_prefix("http://"));
        if rest.is_some_and(|rest| !rest.is_empty()) {
            found.push(start + skipped..start + skipped + inner.len());
        }
        start += part.len();
    }
    found
}

/// What a line of a message is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line {
    Empty,
    Words,
    Heading,
    Quote,
    Item,
    Table,
    /// Code, a diagram or a formula. Nothing in it is touched.
    Exact,
}

/// Sorts the lines. Only what cannot be meant in another way counts as more than words: one line that begins with a
/// number is the beginning of a sentence, two of them are a list.
fn sorted(text: &str) -> Vec<(Line, &str)> {
    let mut until: Option<&str> = None;
    let mut lines: Vec<(Line, &str)> = Vec::new();
    for line in text.lines() {
        let words = line.trim();
        let is = match until {
            Some(end) => {
                if words.ends_with(end) {
                    until = None;
                }
                Line::Exact
            }
            None if words.starts_with("```") && !words[3..].contains('`') => {
                until = Some("```");
                Line::Exact
            }
            None if words.starts_with("$$") || words.starts_with("\\[") => {
                let end = if words.starts_with('$') { "$$" } else { "\\]" };
                until = (!words[2..].ends_with(end)).then_some(end);
                Line::Exact
            }
            None if words.is_empty() => Line::Empty,
            None if is_heading(words) => Line::Heading,
            None if words.starts_with("> ") => Line::Quote,
            None if is_item(words) => Line::Item,
            None => Line::Words,
        };
        lines.push((is, line));
    }
    if until.is_some() {
        // Never closed, so it was not meant.
        let start = lines.iter().rposition(|(is, line)| {
            *is == Line::Exact && ["```", "$$", "\\["].iter().any(|open| line.trim().starts_with(open))
        });
        lines[start.unwrap_or(0)..].iter_mut().for_each(|(is, _)| *is = Line::Words);
    }
    for at in 0..lines.len() {
        let near = |other: Option<&(Line, &str)>| other.is_some_and(|(is, _)| *is == Line::Item);
        let is_alone = !near(at.checked_sub(1).and_then(|at| lines.get(at))) && !near(lines.get(at + 1));
        if lines[at].0 == Line::Item && is_alone {
            lines[at].0 = Line::Words;
        }
        let is_ruler = |line: &str| {
            line.contains('|') && line.contains("--") && line.trim().chars().all(|letter| "|-: ".contains(letter))
        };
        if at > 0 && is_ruler(lines[at].1) && lines[at - 1].1.contains('|') && lines[at].0 != Line::Exact {
            lines[at - 1].0 = Line::Table;
            let rows = lines[at..].iter_mut().take_while(|(_, line)| line.contains('|'));
            rows.for_each(|(is, _)| *is = Line::Table);
        }
    }
    lines
}

fn is_heading(words: &str) -> bool {
    let level = words.bytes().take_while(|byte| *byte == b'#').count();
    (1..=3).contains(&level) && words[level..].starts_with(' ')
}

fn is_item(words: &str) -> bool {
    let number = words.bytes().take_while(u8::is_ascii_digit).count();
    ["- ", "* ", "• "].iter().any(|sign| words.starts_with(sign))
        || ((1..=3).contains(&number) && [". ", ") "].iter().any(|sign| words[number..].starts_with(sign)))
}

/// The same as Markdown, and whether there is something in it that needs a sheet of its own. Nothing if it is plain.
fn markdown(text: &str) -> Option<(String, bool)> {
    let lines = sorted(text);
    let mut is_more = lines.iter().any(|(is, _)| !matches!(is, Line::Empty | Line::Words));
    let is_sheet = lines.iter().any(|(is, _)| matches!(is, Line::Table | Line::Exact));
    let mut out = String::with_capacity(text.len() + 32);
    let mut before = Line::Empty;
    for (is, line) in lines {
        if is != before && before != Line::Empty && is != Line::Empty {
            out.push('\n');
        } else if is == before && is == Line::Words && out.ends_with('\n') {
            // A new line is a new line.
            out.truncate(out.len() - 1);
            out.push_str("  \n");
        }
        let words = line.trim();
        match is {
            Line::Exact | Line::Table => out.push_str(line),
            Line::Item => {
                // How far it is in says what it belongs to.
                out.push_str(&line[..line.len() - line.trim_start().len()]);
                let (sign, rest) = words.split_once(' ').unwrap_or((words, ""));
                out.push_str(if sign == "•" { "-" } else { sign });
                out.push(' ');
                // Something to tick off.
                let boxed = ["[ ] ", "[x] ", "[X] "].into_iter().find(|boxed| rest.starts_with(boxed)).unwrap_or("");
                out.push_str(boxed);
                is_more |= inline(&rest[boxed.len()..], &mut out);
            }
            Line::Heading | Line::Quote => {
                let (sign, rest) = words.split_once(' ').unwrap_or((words, ""));
                out.push_str(sign);
                out.push(' ');
                is_more |= inline(rest, &mut out);
            }
            Line::Empty => {}
            Line::Words => {
                // Signs that would make something else of the line.
                let number = words.bytes().take_while(u8::is_ascii_digit).count();
                if number > 0 && words[number..].starts_with(['.', ')']) {
                    out.push_str(&words[..number]);
                    out.push('\\');
                    is_more |= inline(&words[number..], &mut out);
                } else {
                    if words.starts_with(['#', '-', '+', '=', '>', '|']) || words.starts_with("* ") {
                        out.push('\\');
                    }
                    is_more |= inline(words, &mut out);
                }
            }
        }
        out.push('\n');
        before = is;
    }
    is_more.then_some((out, is_sheet))
}

/// Writes one line and returns whether there is more in it than words.
fn inline(line: &str, out: &mut String) -> bool {
    let links = links(line);
    let mut is_more = false;
    let mut at = 0;
    while let Some(letter) = line[at..].chars().next() {
        let rest = &line[at..];
        if let Some(link) = links.iter().find(|link| link.start == at) {
            out.push_str(&line[link.clone()]);
            at = link.end;
            continue;
        }
        let before = line[..at].chars().next_back();
        let opens =
            before.is_none_or(|before| before.is_whitespace() || "([{\"'“«–—*_~".contains(before) && before != letter);
        // From one sign to the next one like it, with nothing but words in between.
        let pair = |sign: &str| {
            let inside = rest.strip_prefix(sign)?;
            let ends = inside.match_indices(sign).find(|(end, _)| {
                let after = inside[end + sign.len()..].chars().next();
                let last = inside[..*end].chars().next_back();
                last.is_some_and(|last| !last.is_whitespace())
                    && after.is_none_or(|after| !after.is_alphanumeric() && !sign.starts_with(after))
            });
            let (end, _) = ends.filter(|_| opens && !inside.starts_with(char::is_whitespace))?;
            Some(&inside[..end])
        };
        let mark = match letter {
            '*' => pair("**").map(|inside| ("**", "**", inside)).or(pair("*").map(|inside| ("*", "**", inside))),
            '_' => pair("__").map(|inside| ("__", "**", inside)).or(pair("_").map(|inside| ("_", "*", inside))),
            '~' => pair("~~").map(|inside| ("~~", "~~", inside)).or(pair("~").map(|inside| ("~", "~~", inside))),
            _ => None,
        };
        if let Some((sign, written, inside)) = mark {
            out.push_str(written);
            inline(inside, out);
            out.push_str(written);
            at += 2 * sign.len() + inside.len();
            is_more = true;
            continue;
        }
        let exact = match letter {
            '`' => {
                let count = rest.bytes().take_while(|byte| *byte == b'`').count();
                let end = rest[count..].find(&rest[..count]).filter(|end| *end > 0);
                end.map(|end| end + 2 * count)
            }
            '$' => formula(rest),
            '\\' if rest.starts_with("\\(") => rest.find("\\)").map(|end| end + 2),
            '[' => rest.find("](http").and_then(|middle| Some(middle + rest[middle..].find(')')? + 1)),
            _ => None,
        };
        if let Some(length) = exact {
            out.push_str(&rest[..length]);
            at += length;
            is_more = true;
            continue;
        }
        if "*_~`$\\[]<&!".contains(letter) {
            out.push('\\');
        }
        out.push(letter);
        at += letter.len_utf8();
    }
    is_more
}

/// How long the formula is that begins here. Two prices are none, so it has to look like one.
fn formula(rest: &str) -> Option<usize> {
    let inside = &rest[1..];
    let end = inside.find('$')?;
    let (inside, after) = (&inside[..end], &inside[end + 1..]);
    let is_tight = !inside.is_empty() && inside.trim() == inside && !after.starts_with(|c: char| c.is_alphanumeric());
    let has_signs = inside.contains(['=', '^', '_', '\\', '+', '<', '>', '{']) || inside.chars().count() == 1;
    (is_tight && has_signs && !inside.starts_with(|c: char| c.is_ascii_digit() && inside.contains(' ')))
        .then_some(end + 2)
}

/// In one line and without any signs, for lists, quotes and notifications.
pub fn in_words(text: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    let mut is_code = false;
    for (is, line) in sorted(text) {
        let line = line.trim();
        match is {
            Line::Exact if line.starts_with("```") => {
                is_code = !is_code;
                if is_code && line[3..].trim().eq_ignore_ascii_case("mermaid") {
                    words.push("Diagram:".into());
                }
            }
            Line::Exact => words.push(line.trim_matches(['$', '\\', '[', ']']).trim().to_owned()),
            Line::Table if line.chars().all(|letter| "|-: ".contains(letter)) => {}
            Line::Table => words
                .push(line.split('|').map(str::trim).filter(|cell| !cell.is_empty()).collect::<Vec<_>>().join(", ")),
            Line::Heading | Line::Quote => words.push(bare(line.split_once(' ').map_or("", |(_, rest)| rest))),
            _ => words.push(bare(line)),
        }
    }
    words.iter().flat_map(|line| line.split_whitespace()).collect::<Vec<_>>().join(" ")
}

/// Takes the signs out of a line.
fn bare(line: &str) -> String {
    let mut marked = String::new();
    if !inline(line, &mut marked) {
        return line.to_owned();
    }
    let mut out = String::with_capacity(marked.len());
    let mut rest = marked.as_str();
    while let Some(letter) = rest.chars().next() {
        if rest.starts_with("\\(") || rest.starts_with("\\)") {
            rest = &rest[2..];
            continue;
        }
        if letter == '\\' {
            let escaped = rest[1..].chars().next();
            out.extend(escaped);
            rest = &rest[1 + escaped.map_or(0, char::len_utf8)..];
            continue;
        }
        if letter == '['
            && let Some(middle) = rest.find("](http")
            && let Some(end) = rest[middle..].find(')')
        {
            out.push_str(&rest[1..middle]);
            rest = &rest[middle + end + 1..];
            continue;
        }
        if !"*~`$".contains(letter) {
            out.push(letter);
        }
        rest = &rest[letter.len_utf8()..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(text: &str) -> Option<String> {
        markdown(text).map(|(markdown, _)| markdown.trim_end().to_owned())
    }

    #[test]
    fn plain_words_stay_as_they_are() {
        for text in [
            "Hi! Are you home?",
            "2 * 3 * 4 = 24",
            "1. mai er fri",
            "- kanskje",
            "It is $5 and $10 there",
            "snake_case_name and a*b*c",
            "https://example.com/a_b_c?d=*e*",
            "One\nTwo\n\nThree",
            "#5 is alive",
            "``` was never closed",
            "¯\\_(ツ)_/¯",
            "<3 <3",
        ] {
            assert_eq!(shown(text), None, "{text}");
            assert_eq!(in_words(text), text.split_whitespace().collect::<Vec<_>>().join(" "));
        }
    }

    #[test]
    fn signs_from_other_apps_work() {
        assert_eq!(shown("*Bold*, _soft_ and ~gone~").unwrap(), "**Bold**, *soft* and ~~gone~~");
        assert_eq!(shown("**Bold** as well").unwrap(), "**Bold** as well");
        assert_eq!(shown("Use `a*b`!").unwrap(), "Use `a*b`\\!");
        assert_eq!(shown("*Now*\n1. mai").unwrap(), "**Now**  \n1\\. mai");
        assert_eq!(shown("So $a^2$ costs $5").unwrap(), "So $a^2$ costs \\$5");
    }

    #[test]
    fn lists_tables_and_exact_things_have_room_around_them() {
        assert_eq!(shown("Buy:\n- [ ] milk\n• bread\nThanks").unwrap(), "Buy:\n\n- [ ] milk\n- bread\n\nThanks");
        let table = "| a | b |\n|---|---|\n| 1 | 2 |";
        assert_eq!(markdown(&format!("Look\n{table}")).unwrap(), (format!("Look\n\n{table}\n"), true));
        let diagram = "```mermaid\ngraph TD\n  A --> B\n```";
        assert_eq!(markdown(diagram).unwrap(), (format!("{diagram}\n"), true));
    }

    #[test]
    fn lists_of_chats_show_no_signs() {
        assert_eq!(in_words("On Friday at **ten**."), "On Friday at ten.");
        assert_eq!(in_words("## Plan\n- *milk*\n- [here](https://a.no)"), "Plan - milk - here");
        assert_eq!(in_words("```mermaid\ngraph TD\n```"), "Diagram: graph TD".replace("graph TD", "graph TD"));
    }

    #[test]
    fn links_are_found_without_what_is_around_them() {
        let text = "Look (https://example.com/a?b=c), or http://x.no. Not https:// though";
        let found: Vec<_> = links(text).into_iter().map(|range| &text[range]).collect();
        assert_eq!(found, ["https://example.com/a?b=c", "http://x.no"]);
    }
}
