//! What is chosen, at the side: how it looks, what it is, and the first lines of a text.

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, Role, SharedString, Window, div, px};
use hub_app::{AccessChip, Account, AttachmentsOf, TasksOf, online, seen_by_whom, words};
use hub_client::protocol::{File, FileKind, PreviewSize, homes::Access, search::Named};
use hub_ui::{
    ActiveStyle, Button, Edge, FileIcon, Kind, Reachable, Scrolls, Side, StyledText, high, region, side, side_width,
};
use hub_views::files::{order, places::Where, things};
use hub_views::sharing::access_words;
use jiff::{Timestamp, tz::TimeZone};

use super::{ASIDE, Explorer, about, as_photo};
use crate::{
    cover::{photo, whole},
    shelf::show_photos,
};

/// How much of a text is fetched. Nobody reads more in a narrow column.
const LINES: u64 = 6_000;

impl Explorer {
    pub fn turn_aside(&mut self, cx: &mut Context<Self>) {
        let aside = self.habits.read(cx).aside();
        self.set_aside(!aside, cx);
    }

    pub fn set_aside(&mut self, aside: bool, cx: &mut Context<Self>) {
        self.habits.update(cx, |habits, cx| habits.set_aside(aside, cx));
        self.look_aside(cx);
    }

    /// Fetches what is needed to show what is chosen.
    pub fn look_aside(&mut self, cx: &mut Context<Self>) {
        if !self.habits.read(cx).aside() || self.chosen.len() != 1 {
            return;
        }
        let Some(file) = self.all_chosen().pop() else { return };
        TasksOf::turn_to(&mut self.tasks, about(file.id), cx);
        AttachmentsOf::turn_to(&mut self.attachments, Named::file(file.id), cx);
        self.look_into(&file, cx);
        let version = (file.id, file.size, file.taken_at);
        if !order::is_text(&file) || self.lines.as_ref().is_some_and(|(known, _)| *known == version) {
            return;
        }
        // What was there before stays until somebody's changes are here.
        let before = self.lines.take().filter(|((id, ..), _)| *id == file.id).and_then(|(_, lines)| lines);
        self.lines = Some((version, before));
        let (session, id, size) = (Account::session(cx), file.id, file.size);
        let answer = online(cx, async move { session.content(id, 0..LINES.min(size)).await });
        cx.spawn(async move |this, cx| {
            let Ok(bytes) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                if let Some((_, lines)) = this.lines.as_mut().filter(|(now, _)| *now == version) {
                    // The end may be in the middle of a letter.
                    let text = String::from_utf8_lossy(&bytes);
                    let text = text.trim_end_matches('\u{fffd}').replace('\t', "    ");
                    *lines = (!text.trim().is_empty()).then(|| text.into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Fetches what is in a document. What was there before stays until then.
    fn look_into(&mut self, file: &File, cx: &mut Context<Self>) {
        if self.enclosed.as_ref().is_some_and(|(id, _)| *id != file.id) {
            (self.enclosed, self.all_enclosed) = (None, false);
            self.versions.clear();
        }
        if !matches!(file.kind, FileKind::File | FileKind::Enclosed) || file.is_picture() || file.trashed_at.is_some() {
            return;
        }
        let (session, id) = (Account::session(cx), file.id);
        let answer = online(cx, async move { session.details(id).await });
        cx.spawn(async move |this, cx| {
            let Ok(details) = answer.await else { return };
            let _ = this.update(cx, |this, cx| {
                if this.chosen.len() == 1 && this.chosen.contains(&id) {
                    this.enclosed = Some((id, Arc::new(details.inside)));
                    this.versions = details.versions;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// What a file held before, with a way back to it.
    fn versions(&self, file: &File, cx: &mut Context<Self>) -> Option<Div> {
        let is_it = self.enclosed.as_ref().is_some_and(|(id, _)| *id == file.id);
        if !is_it || self.versions.is_empty() {
            return None;
        }
        let style = cx.style();
        let c = &style.colors;
        let rows = self.versions.iter().map(|version| {
            let (id, version_id) = (file.id, version.id);
            let restore = Button::new(("restore-version", version_id.as_u128() as u64), "Restore").small();
            let restore = restore.on_click(cx.listener(move |this, _, _, cx| this.restore_version(id, version_id, cx)));
            let replaced = format!("Replaced {}", words::at(version.until));
            let size = div().text_color(c.text_tertiary).child(words::size(version.size as i64));
            let words = div()
                .id(("version", version_id.as_u128() as u64))
                .role(Role::Button)
                .aria_label(format!("Open version replaced {}", words::at(version.until)))
                .flex_1()
                .min_w_0()
                .px(px(6.))
                .mx(px(-6.))
                .py(px(4.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|this| this.bg(c.subtle_hover))
                .reachable(cx)
                .on_click(cx.listener(move |this, _, _, cx| this.open_version(version_id, cx)))
                .text_caption(&style)
                .child(replaced)
                .child(size);
            div().flex().items_center().gap(px(14.)).child(words).child(restore)
        });
        let rows = div().flex().flex_col().gap(px(4.)).children(rows.collect::<Vec<_>>());
        let title = div().pb(px(10.)).text_strong(&style).child("Version history");
        Some(div().w_full().mt(px(18.)).pt(px(14.)).border_t_1().border_color(c.divider).child(title).child(rows))
    }

    /// The pictures of a document with their captions, and the files in it.
    fn enclosed(&self, files: &Arc<Vec<File>>, room: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        const GAP: f32 = 10.;
        /// So many are shown at first.
        const FEW: usize = 8;
        let style = cx.style();
        let c = style.colors.clone();
        let (pictures, others): (Vec<&File>, Vec<&File>) =
            files.iter().partition(|file| file.has_preview && as_photo(file).is_some());
        // A little less, because the line at the side takes some.
        let width = ((room - GAP) / 2.).floor() - 1.;
        let shown = if self.all_enclosed { pictures.len() } else { FEW.min(pictures.len()) };
        let mut cards = Vec::new();
        for file in &pictures[..shown] {
            let Some(it) = as_photo(file) else { continue };
            let picture = match file.mime.as_str() {
                "image/jpeg" | "image/heic" | "image/avif" => photo(&it, false, px(5.), &self.pictures, window, cx),
                _ => whole(&it, false, px(3.), &self.pictures, window, cx),
            };
            let place = file.within.as_ref().map(|within| within.place.clone()).unwrap_or_default();
            let (id, all) = (file.id, files.clone());
            let words: SharedString = file.title().to_owned().into();
            cards.push(
                div()
                    .id(("enclosed", file.id.as_u128() as u64))
                    .role(Role::Button)
                    .aria_label(words.clone())
                    .w(px(width))
                    .hover(|this| this.opacity(0.88))
                    .reachable(cx)
                    .on_click(move |_, _, cx| show_photos(all.iter().filter_map(as_photo).collect(), id, cx))
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px((width * 0.72).round()))
                            .rounded(px(5.))
                            .overflow_hidden()
                            .bg(c.subtle_hover)
                            .child(picture),
                    )
                    .child(
                        div()
                            .pt(px(5.))
                            .text_caption(&style)
                            .text_color(c.text)
                            .text_ellipsis()
                            .line_clamp(2)
                            .child(words),
                    )
                    .child(div().text_caption(&style).truncate().child(place)),
            );
        }
        let rows = others.iter().map(|file| {
            let to_open = (*file).clone();
            div()
                .id(("enclosed", file.id.as_u128() as u64))
                .role(Role::Button)
                .aria_label(file.name.clone())
                .flex()
                .items_center()
                .gap(px(8.))
                .h(high(34.))
                .px(px(6.))
                .mx(px(-6.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|this| this.bg(c.subtle_hover))
                .reachable(cx)
                .on_click(cx.listener(move |this, _, window, cx| this.click(&to_open, window, cx)))
                .child(FileIcon::of(&file.name).size(px(20.)))
                .child(div().flex_1().min_w_0().truncate().text_caption(&style).child(file.name.clone()))
                .child(div().flex_none().text_caption(&style).child(words::size(file.size as i64)))
        });
        let rows: Vec<_> = rows.collect();
        let more = (shown < pictures.len()).then(|| {
            let words = format!("Show all {} images", pictures.len());
            Button::new("all-enclosed", words).kind(Kind::Subtle).on_click(cx.listener(|this, _, _, cx| {
                this.all_enclosed = true;
                cx.notify();
            }))
        });
        div()
            .w_full()
            .mt(px(18.))
            .pt(px(14.))
            .border_t_1()
            .border_color(c.divider)
            .child(div().pb(px(10.)).text_strong(&style).child("Images in this document"))
            .children((!rows.is_empty()).then(|| div().pb(px(10.)).children(rows)))
            .child(div().flex().flex_wrap().gap(px(GAP)).children(cards))
            .children(more.map(|more| div().flex().ml(-Button::EDGE).pt(px(6.)).child(more)))
            .into_any_element()
    }

    pub fn aside(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Side {
        let style = cx.style();
        let chosen = self.all_chosen();
        let content = match chosen.as_slice() {
            [file] => self.about_one(file, window, cx),
            files => {
                let files = if files.is_empty() { self.files() } else { files };
                let (name, count) = match chosen.len() {
                    0 => (self.folders.read(cx).name(&self.here), self.how_many()),
                    count => (format!("{count} selected").into(), String::new()),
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
                let mut spaces: Vec<_> = files.iter().map(|file| file.space).collect();
                spaces.dedup();
                let access = match (&self.here, spaces.as_slice()) {
                    (Where::Folder(id), [space]) if chosen.is_empty() => {
                        Some(AccessChip::new("files-access", Named::file(*id), *space).plain())
                    }
                    (_, [space]) => Some(AccessChip::of("files-access", *space, seen_by_whom(*space, cx), []).plain()),
                    (_, []) => None,
                    _ => {
                        facts.push(("Visible to", "Depends on the item".into()));
                        None
                    }
                };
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
                    .child(facts_of(facts, access, cx))
            }
        };
        let content = div().id("aside").size_full().scrolls().p(px(16.)).child(content);
        side(ASIDE.0, Edge::Right, ASIDE.1, content, cx)
    }

    fn about_one(&self, file: &File, window: &mut Window, cx: &mut Context<Self>) -> gpui_kit::Div {
        let style = cx.style();
        let c = style.colors.clone();
        let room = side_width(ASIDE.0, ASIDE.1, cx) - 32.;
        // Larger than its place in the list, so the large preview is fetched already for when somebody opens it.
        if file.has_preview {
            self.pictures.update(cx, |pictures, cx| drop(pictures.get(file.id, PreviewSize::Large, cx)));
        }
        let lines = self.lines.as_ref().filter(|((id, ..), _)| *id == file.id).and_then(|(_, lines)| lines.clone());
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
        let mut access = None;
        let mut facts: Vec<(&'static str, SharedString)> = vec![("Type", order::kind(file).into())];
        match file.kind {
            FileKind::Folder => facts.push(("Items", things(file.inside.unwrap_or_default() as usize).into())),
            _ => facts.push(("Size", words::size(file.size as i64).into())),
        }
        if let (Some(width), Some(height)) = (file.width, file.height) {
            facts.push(("Dimensions", format!("{width} × {height}").into()));
        }
        if let Some(seconds) = file.seconds {
            facts.push(("Duration", words::length(seconds).into()));
        }
        match file.kind {
            FileKind::Photo | FileKind::Video => facts.push(("Date taken", moment(file.taken_at))),
            FileKind::File | FileKind::Part => facts.push(("Modified", moment(file.taken_at))),
            FileKind::Folder | FileKind::Enclosed => {}
        }
        match &file.within {
            Some(within) => {
                facts.push(("Document", within.name.clone().into()));
                if !within.place.is_empty() {
                    facts.push(("Position", within.place.clone().into()));
                }
            }
            None => facts.push(("Added", moment(file.added_at))),
        }
        if let Some(trashed) = file.trashed_at {
            facts.push(("Deleted", moment(trashed)));
        }
        let enclosed = self.enclosed.as_ref().filter(|(id, files)| *id == file.id && !files.is_empty());
        let enclosed = enclosed.map(|(_, files)| files.clone()).map(|files| self.enclosed(&files, room, window, cx));
        let versions = self.versions(file, cx);
        match &file.home {
            Some(home) => {
                facts.push(("Shared by", home.name.clone().into()));
                facts.push(("Access", access_words(if home.can_edit { Access::Edit } else { Access::Read }).into()));
            }
            None => {
                access = Some(AccessChip::new("file-access", Named::file(file.id), file.space).plain());
            }
        }
        let folders = self.folders.read(cx);
        facts.push(("Location", folders.written(&Where::around(file)).replace('/', " › ").into()));
        let of = about(file.id);
        let tasks = self.tasks.as_ref().filter(|tasks| tasks.read(cx).is_about(&of));
        let tasks = tasks.map(|tasks| TasksOf::lines(tasks, |_| true, cx)).filter(|lines| !lines.is_empty());
        let part = |title: &'static str, lines: Vec<AnyElement>| {
            let title = div().text_caption(&style).text_color(c.text_tertiary).child(title);
            div().w_full().flex().flex_col().gap(px(8.)).pt(px(16.)).child(title).children(lines)
        };
        let tasks = tasks.map(|lines| part("To-do", lines));
        let around = self.attachments.as_ref().map(|around| around.read(cx));
        let around =
            around.filter(|around| around.is_about(&Named::file(file.id))).map(|around| around.attached_to(cx));
        let attached_to = around.filter(|lines| !lines.is_empty()).map(|lines| part("Attached to", lines));
        div()
            .flex()
            .flex_col()
            .items_center()
            .child(div().flex().w_full().min_h(px(120.)).items_center().justify_center().child(shown))
            .child(div().w_full().pt(px(14.)).text_strong(&style).child(file.title().to_owned()))
            .children((!file.about.is_empty()).then(|| {
                let words = div().w_full().pt(px(4.)).text_caption(&style).text_color(c.text_secondary);
                words.child(file.about.clone())
            }))
            .child(facts_of(facts, access, cx))
            .children(attached_to)
            .children(tasks)
            .children(versions)
            .children(enclosed)
    }
}

fn facts_of(facts: Vec<(&'static str, SharedString)>, access: Option<AccessChip>, cx: &App) -> Div {
    let style = cx.style();
    let color = style.colors.text_tertiary;
    let facts = facts.into_iter().map(|(name, fact)| (name, fact.into_any_element()));
    let access = access.map(|access| ("Visible to", div().flex().child(access).into_any_element()));
    let rows = facts.chain(access).map(|(name, fact)| {
        div()
            .flex()
            .gap(px(10.))
            .child(div().flex_none().w(px(76.)).text_caption(&style).text_color(color).child(name))
            .child(div().flex_1().min_w_0().text_caption(&style).child(fact))
    });
    div().w_full().flex().flex_col().gap(px(6.)).pt(px(14.)).children(rows.collect::<Vec<_>>())
}

fn moment(moment: Timestamp) -> SharedString {
    region().exactly(TimeZone::system().to_datetime(moment)).into()
}
