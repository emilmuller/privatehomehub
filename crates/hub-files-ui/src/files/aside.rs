//! What is chosen, at the side: how it looks, what it is, and the first lines of a text.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, SharedString, Window, div, px};
use hub_app::{Account, online, words};
use hub_client::protocol::{File, FileKind, PreviewSize};
use hub_ui::{ActiveStyle, Edge, FileIcon, StyledText, side, side_width};
use jiff::{Timestamp, tz::TimeZone};

use super::{ASIDE, Explorer, order, places::Where, things};

/// How much of a text is fetched. Nobody reads more in a narrow column.
const LINES: u64 = 6_000;

impl Explorer {
    pub fn turn_aside(&mut self, cx: &mut Context<Self>) {
        let aside = self.habits.read(cx).aside();
        self.habits.update(cx, |habits, cx| habits.set_aside(!aside, cx));
        self.look_aside(cx);
    }

    /// Fetches what is needed to show what is chosen.
    pub fn look_aside(&mut self, cx: &mut Context<Self>) {
        if !self.habits.read(cx).aside() || self.chosen.len() != 1 {
            return;
        }
        let Some(file) = self.all_chosen().pop() else { return };
        if !order::is_text(&file) || self.lines.as_ref().is_some_and(|(id, _)| *id == file.id) {
            return;
        }
        self.lines = Some((file.id, None));
        let (session, id, size) = (Account::session(cx), file.id, file.size);
        let answer = online(cx, async move { session.content(id, 0..LINES.min(size)).await });
        cx.spawn(async move |this, cx| {
            let Ok(bytes) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                if let Some((_, lines)) = this.lines.as_mut().filter(|(now, _)| *now == id) {
                    // The end may be in the middle of a letter.
                    let text = String::from_utf8_lossy(&bytes);
                    *lines = Some(text.trim_end_matches('\u{fffd}').replace('\t', "    ").into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn aside(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let chosen = self.all_chosen();
        let content = match chosen.as_slice() {
            [file] => self.about_one(file, window, cx),
            files => {
                let files = if files.is_empty() { self.files() } else { files };
                let (name, count) = match chosen.len() {
                    0 => (self.folders.read(cx).name(&self.here), things(files.len())),
                    count => (format!("{count} chosen").into(), String::new()),
                };
                let bytes: u64 = files.iter().map(|file| file.size).sum();
                let folders = files.iter().filter(|file| file.kind == FileKind::Folder).count();
                let mut facts = Vec::new();
                if folders > 0 {
                    facts.push(("Folders", folders.to_string().into()));
                }
                if files.len() > folders {
                    facts.push(("Files", (files.len() - folders).to_string().into()));
                    facts.push(("Size", words::size(bytes as i64).into()));
                }
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(4.))
                    .pt(px(40.))
                    .child(match chosen.iter().find(|file| file.kind != FileKind::Folder) {
                        Some(file) => FileIcon::of(&file.name).size(px(72.)),
                        None => FileIcon::folder().size(px(72.)),
                    })
                    .child(div().pt(px(10.)).text_subtitle(&style).text_center().child(name))
                    .child(div().text_caption(&style).child(count))
                    .child(facts_of(facts, cx))
            }
        };
        let content = div().id("aside").size_full().overflow_y_scroll().p(px(16.)).child(content);
        side(ASIDE.0, Edge::Right, ASIDE.1, content, cx).into_any_element()
    }

    fn about_one(&self, file: &File, window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::Div {
        let style = cx.style();
        let c = style.colors.clone();
        let room = side_width(ASIDE.0, ASIDE.1, cx) - 32.;
        // Larger than its place in the list, so the large preview is fetched already for when somebody opens it.
        if file.has_preview {
            self.pictures.update(cx, |pictures, cx| drop(pictures.get(file.id, PreviewSize::Large, cx)));
        }
        let lines = self.lines.as_ref().filter(|(id, _)| *id == file.id).and_then(|(_, lines)| lines.clone());
        let shown = match lines {
            Some(lines) => div()
                .w_full()
                .max_h(px(280.))
                .overflow_hidden()
                .p(px(10.))
                .rounded(px(6.))
                .border_1()
                .border_color(c.divider)
                .bg(c.field)
                .text_caption(&style)
                .child(lines)
                .into_any_element(),
            None => self.drawing(file, room, window, cx),
        };
        let mut facts: Vec<(&'static str, SharedString)> = vec![("Kind", order::kind(file).into())];
        match file.kind {
            FileKind::Folder => facts.push(("Inside", things(file.inside.unwrap_or_default() as usize).into())),
            _ => facts.push(("Size", words::size(file.size as i64).into())),
        }
        if let (Some(width), Some(height)) = (file.width, file.height) {
            facts.push(("Pixels", format!("{width} × {height}").into()));
        }
        if let Some(seconds) = file.seconds {
            facts.push(("Length", words::length(seconds).into()));
        }
        match file.kind {
            FileKind::Photo | FileKind::Video => facts.push(("Taken", moment(file.taken_at))),
            FileKind::File | FileKind::Part => facts.push(("Changed", moment(file.taken_at))),
            FileKind::Folder => {}
        }
        facts.push(("Added", moment(file.added_at)));
        if let Some(trashed) = file.trashed_at {
            facts.push(("Deleted", moment(trashed)));
        }
        let folders = self.folders.read(cx);
        facts.push(("Where", folders.written(&Where::around(file)).replace('/', " › ").into()));
        div()
            .flex()
            .flex_col()
            .items_center()
            .child(div().flex().w_full().min_h(px(120.)).items_center().justify_center().child(shown))
            .child(div().w_full().pt(px(14.)).text_strong(&style).child(file.name.clone()))
            .child(facts_of(facts, cx))
    }
}

fn facts_of(facts: Vec<(&'static str, SharedString)>, cx: &gpui_kit::App) -> gpui_kit::Div {
    let style = cx.style();
    let color = style.colors.text_tertiary;
    let rows = facts.into_iter().map(|(name, fact)| {
        div()
            .flex()
            .gap(px(10.))
            .child(div().flex_none().w(px(76.)).text_caption(&style).text_color(color).child(name))
            .child(div().flex_1().min_w_0().text_caption(&style).child(fact))
    });
    div().w_full().flex().flex_col().gap(px(6.)).pt(px(14.)).children(rows.collect::<Vec<_>>())
}

fn moment(moment: Timestamp) -> SharedString {
    moment.to_zoned_datetime(TimeZone::system()).strftime("%-d %B %Y, %H:%M").to_string().into()
}
