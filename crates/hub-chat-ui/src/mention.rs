//! Files of a folder that somebody means in a message: they type @ and a part of the name, and pick one.

use std::{ops::Range, sync::Arc};

use gpui_kit::component::input::{InlineToken, InlineTokenContext, InputContent};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, MouseButton, Pixels, SharedString, Window, deferred, div, px, relative};
use hub_ui::{ActiveStyle, FileIcon, StyledText, high, motion::Rise};
use nucleo_matcher::{
    Config, Matcher,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};

use crate::composer::Composer;

const MOST: usize = 8;
const ROW: f32 = 32.;

/// An @ behind which nothing is certain yet.
pub struct Mention {
    /// Where it stands in the text, with what was typed after it.
    pub range: Range<usize>,
    /// Everything there is, so that the folder is only read once.
    pub files: Arc<Vec<String>>,
    /// What they may mean, the likeliest first.
    pub offers: Vec<String>,
    /// The offer that Enter takes.
    pub at: usize,
}

/// The @ before the cursor and what was typed after it. One in the middle of a word belongs to an address.
pub fn typed(text: &str, cursor: usize) -> Option<Range<usize>> {
    let before = text.get(..cursor)?;
    let start = before.rfind('@')?;
    (is_apart(text, start) && !before[start..].contains(char::is_whitespace)).then_some(start..cursor)
}

fn is_apart(text: &str, at: usize) -> bool {
    text[..at].chars().next_back().is_none_or(|sign| sign.is_whitespace() || "([\"'".contains(sign))
}

/// A text from another time, with the files that were mentioned in it and that are still there.
pub fn written(text: &str, is_there: impl Fn(&str) -> bool) -> InputContent {
    let mut content = InputContent::new(text);
    for (at, _) in text.match_indices('@').filter(|(at, _)| is_apart(text, *at)) {
        let rest = &text[at + 1..];
        let path = match rest.strip_prefix('"') {
            Some(quoted) => quoted.split('"').next(),
            None => rest.split(char::is_whitespace).next(),
        };
        let Some(token) = path.filter(|path| !path.is_empty() && is_there(path)).map(token) else { continue };
        let range = at..at + token.text().len();
        if text.get(range.clone()) == Some(token.text()) {
            content = content.clone().with_token(range, token).unwrap_or(content);
        }
    }
    content
}

/// `files` are in the order that counts where nothing else does.
pub fn find(files: &[String], words: &str) -> Vec<String> {
    let pattern = Pattern::new(words, CaseMatching::Smart, Normalization::Smart, AtomKind::Fuzzy);
    let mut matcher = Matcher::new(Config::DEFAULT.match_paths());
    let found = pattern.match_list(files, &mut matcher);
    found.into_iter().take(MOST).map(|(file, _)| file.clone()).collect()
}

/// What the AI reads.
pub fn token(path: &str) -> InlineToken {
    let text = if path.contains(char::is_whitespace) { format!("@\"{path}\"") } else { format!("@{path}") };
    InlineToken::new(path.to_owned(), text).with_label(split(path).1.to_owned())
}

/// The folder it is in, and its name. Folders themselves end with a slash.
fn split(path: &str) -> (&str, &str) {
    let end = path.trim_end_matches('/').rfind('/').map_or(0, |at| at + 1);
    (path[..end].trim_end_matches('/'), &path[end..])
}

fn icon(path: &str) -> FileIcon {
    if path.ends_with('/') { FileIcon::folder() } else { FileIcon::of(split(path).1) }
}

/// How a file looks in the middle of what somebody writes.
pub fn chip(context: &InlineTokenContext, _: &mut Window, cx: &mut App) -> AnyElement {
    let style = cx.style();
    let c = &style.colors;
    let token = context.token();
    div()
        .flex()
        .items_center()
        .gap(px(5.))
        .h(context.line_height() - px(2.))
        .max_w(context.available_width())
        .px(px(6.))
        .rounded(px(6.))
        .bg(if context.is_selected() { c.accent.opacity(0.35) } else { c.selected })
        .text_color(c.accent_text)
        .child(icon(token.id()).size(px(14.)))
        .child(div().min_w_0().truncate().child(token.label().clone()))
        .into_any_element()
}

impl Mention {
    pub fn step(&mut self, by: isize) {
        self.at = (self.at as isize + by).rem_euclid(self.offers.len().max(1) as isize) as usize;
    }

    /// Over the field, unless there is no room between the top of the window and `top`, where the text begins.
    pub fn list(&self, top: Pixels, cx: &mut Context<Composer>) -> Option<AnyElement> {
        if self.offers.is_empty() {
            return None;
        }
        let style = cx.style();
        let c = &style.colors;
        let rows = self.offers.iter().enumerate().map(|(index, path)| {
            let (folder, name) = split(path);
            div()
                .id(("offer", index))
                .flex()
                .items_center()
                .gap(px(10.))
                .h(high(ROW))
                .px(px(10.))
                .rounded(style.metrics.control_radius)
                .when(index == self.at, |this| this.bg(c.subtle_hover))
                .hover(|this| this.bg(c.subtle_hover))
                // Before the field loses the focus.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        window.prevent_default();
                        this.mention_offer(index, window, cx);
                    }),
                )
                .child(icon(path).size(px(16.)))
                .child(div().flex_none().max_w(relative(0.7)).truncate().text_body(&style).child(name.to_owned()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_caption(&style)
                        .child(SharedString::from(folder.to_owned())),
                )
        });
        let list = div()
            .occlude()
            .w(px(440.))
            .p(px(4.))
            .rounded(px(10.))
            .bg(c.flyout)
            .border_1()
            .border_color(c.flyout_border)
            .shadow_lg()
            .children(rows.collect::<Vec<_>>())
            .rise("offers", 0);
        let place = div().absolute().left(px(12.)).max_w_full().child(list);
        let place = match top > px(80.) + high(ROW) * MOST {
            true => place.bottom(relative(1.)).pb(px(6.)),
            false => place.top(relative(1.)).pt(px(6.)),
        };
        Some(deferred(place).with_priority(1).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{find, split, token, typed, written};

    #[test]
    fn only_an_at_sign_of_its_own_means_a_file() {
        let at = |text: &str| typed(text, text.len()).map(|range| text[range].to_owned());
        assert_eq!(at("Look at @src/ma"), Some("@src/ma".into()));
        assert_eq!(at("@"), Some("@".into()));
        assert_eq!((at("bob@home"), at("@money.py and")), (None, None));
        assert_eq!(typed("æ @a b", 5), Some(3..5));
        assert_eq!(typed("nothing", 3), None);
    }

    #[test]
    fn mentions_are_known_again() {
        let there = |path: &str| ["a.rs", "To do.txt"].contains(&path);
        let content = written("See @a.rs and @\"To do.txt\", but not @b.rs or bob@a.rs @\"", there);
        let mentioned: Vec<_> = content.tokens().iter().map(|span| span.token().text().to_string()).collect();
        assert_eq!(mentioned, ["@a.rs", "@\"To do.txt\""]);
    }

    #[test]
    fn files_are_found_by_a_part_of_their_name() {
        let files = ["notes/money.md", "src/main.rs", "src/money.rs", "src/"].map(String::from);
        assert_eq!(find(&files, ""), files);
        assert_eq!(find(&files, "smon")[0], "src/money.rs");
        assert_eq!(find(&files, "MAIN"), Vec::<String>::new());
        assert_eq!((split("src/"), split("a/b/c.rs"), split("c.rs")), (("", "src/"), ("a/b", "c.rs"), ("", "c.rs")));
        assert_eq!(token("To do.txt").text(), "@\"To do.txt\"");
    }
}
