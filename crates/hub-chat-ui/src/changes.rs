//! What the AI did to files on one of the person's computers: which lines are new and which are gone, and the way back.

use std::{collections::HashSet, time::Instant};

use gpui_kit::component::diff::{Diff, DiffFile, DiffHunkSeparator, DiffState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, Entity, EventEmitter, ObjectFit, Role, SharedString, Transformation,
    Window, div, img, percentage, px, svg,
};
use hub_client::protocol::ai::{
    Computer,
    computer::{ChangeKind, FileChange},
    computers::{Ask, Step, StepsThere, Undone},
};
use hub_ui::{ActiveStyle, Button, FileIcon, Icon, Kind, StyledText, high, paper, smooth};
use uuid::Uuid;

use crate::{
    assistant::Assistant,
    exactly, hands,
    talk::{Changed, ChangedFile, Shot},
    transcript::WIDTH,
    workplace::Workplace,
};

/// How many times as high as its letters a line of a diff is.
const LINE: f32 = 1.6;
/// Longer ones scroll.
const HIGHEST: f32 = 440.;

/// The lines around the changes of a file, in color.
#[derive(Clone)]
pub struct Lines {
    state: Entity<DiffState>,
    lines: usize,
    /// How many places in the file they are from.
    places: usize,
}

impl Lines {
    /// Nothing if there is nothing to see, such as in a picture.
    pub fn new(path: &str, diff: &str, cx: &mut App) -> Option<Self> {
        // The name only says which language it is.
        let name: String =
            path.chars().map(|c| if c.is_control() || matches!(c, '"' | '\\') { '_' } else { c }).collect();
        let files = DiffFile::parse(&format!("--- a/{name}\n+++ b/{name}\n{diff}"));
        let files = files.inspect_err(|error| tracing::debug!("The changes cannot be shown: {error}")).ok()?;
        let (lines, places) = measure(diff);
        let state = cx.new(|cx| DiffState::new(files, cx).with_context_lines(None));
        (lines > 0).then_some(Self { state, lines, places })
    }

    pub fn draw(&self, window: &Window, cx: &App) -> Div {
        let style = cx.style();
        let letters = style.metrics.code.size;
        // A thin line stands before each place.
        let height =
            self.lines as f32 * (letters * LINE).as_f32() + self.places as f32 * window.rem_size().as_f32() * 0.25;
        div().w_full().h(px(height.min(HIGHEST) + 2.)).rounded(px(8.)).overflow_hidden().child(
            Diff::new(&self.state)
                .header_visible(false)
                .hunk_separator(DiffHunkSeparator::Simple)
                .letters(style.metrics.code)
                .font_family(style.mono_font.clone())
                .size_full(),
        )
    }
}

/// How many lines a diff shows, and how many places of the file they are from.
fn measure(diff: &str) -> (usize, usize) {
    let places = diff.lines().filter(|line| line.starts_with("@@ ")).count();
    let others = diff.lines().filter(|line| line.starts_with('\\')).count();
    (diff.lines().count() - places - others, places)
}

/// `+12 −3`, each in its color. Nothing for what did not happen.
pub fn counts(added: usize, removed: usize, cx: &App) -> Option<Div> {
    let style = cx.style();
    let c = &style.colors;
    let one = |sign: &str, count: usize, color| {
        (count > 0).then(|| div().text_color(color).child(SharedString::from(format!("{sign}{count}"))))
    };
    let both = [one("+", added, c.added), one("−", removed, c.critical)];
    (added + removed > 0)
        .then(|| div().flex().flex_none().gap(px(6.)).text_caption(&style).children(both.into_iter().flatten()))
}

/// The last part of a path in full, and quietly where it is.
pub fn path(path: &str, cx: &App) -> Div {
    let style = cx.style();
    let (folder, name) = path.rsplit_once('/').map_or(("", path), |(folder, name)| (folder, name));
    div()
        .flex()
        .items_baseline()
        .min_w_0()
        .gap(px(8.))
        .child(div().flex_none().max_w_full().truncate().text_body(&style).child(SharedString::from(name.to_owned())))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_caption(&style)
                .text_color(style.colors.text_tertiary)
                .child(SharedString::from(folder.to_owned())),
        )
}

/// Something to look at, which people want to open, unlike the code of a program.
pub fn is_result(path: &str) -> bool {
    const RESULTS: [&str; 11] = ["html", "htm", "pdf", "docx", "xlsx", "pptx", "odt", "ods", "svg", "mp3", "wav"];
    is_for_photos(path) || ends_with(path, &RESULTS)
}

/// What the hub shows in Photos.
fn is_for_photos(path: &str) -> bool {
    ends_with(path, &["png", "jpg", "jpeg", "gif", "webp", "mp4", "mov"])
}

fn ends_with(path: &str, endings: &[&str]) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ending)| endings.iter().any(|one| ending.eq_ignore_ascii_case(one)))
}

/// Everything that is different after the AI has done something, at the end of its answer.
pub struct Card {
    computer: Option<Computer>,
    steps: Vec<Step>,
    changed: Changed,
    /// Whether it is undone. Nothing if its computer cannot do that, or is off.
    is_undone: Option<bool>,
    was_on: bool,
    /// In view, by their place in the list.
    open: HashSet<usize>,
    lines: Vec<Option<Vec<Lines>>>,
    /// Somebody else changed these since, so undoing would take that away too.
    in_the_way: Option<Vec<String>>,
    trouble: Option<SharedString>,
    saved: Saved,
    shows_all: bool,
}

/// Whether the files are on the hub as well, where the person finds them on all of their devices.
#[derive(Clone, Copy, Default, PartialEq)]
enum Saved {
    #[default]
    No,
    Now,
    Yes,
}

/// It is about to have another height.
pub struct Resizes(pub Instant);

impl EventEmitter<Resizes> for Card {}

/// So many files are listed before somebody wants to see all of them.
const FEW: usize = 6;

impl Card {
    pub fn new(conversation: Uuid, computer: Option<Computer>, changed: &Changed, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            computer,
            steps: Vec::new(),
            changed: Changed::default(),
            is_undone: None,
            was_on: false,
            open: HashSet::new(),
            lines: Vec::new(),
            in_the_way: None,
            trouble: None,
            saved: Saved::No,
            shows_all: false,
        };
        this.set(conversation, changed, cx);
        let assistant = Assistant::listening(cx);
        cx.observe(&assistant, |this, _, cx| {
            if this.is_on(cx) != this.was_on {
                this.look(cx);
            }
        })
        .detach();
        this
    }

    fn is_on(&self, cx: &App) -> bool {
        self.computer.as_ref().is_some_and(|computer| hands::is_on(computer.device_id, cx))
    }

    /// There may be more of it later, when a command in the background changes something.
    pub fn set(&mut self, conversation: Uuid, changed: &Changed, cx: &mut Context<Self>) {
        self.steps = changed.calls.iter().map(|call| Step { conversation, call: call.to_string() }).collect();
        self.take(changed.clone());
        self.look(cx);
    }

    /// Asks the computer what is there now.
    fn look(&mut self, cx: &mut Context<Self>) {
        self.was_on = self.is_on(cx);
        let Some(computer) = self.computer.as_ref().filter(|_| self.was_on) else {
            self.is_undone = None;
            return cx.notify();
        };
        let there = hands::ask::<StepsThere>(computer.device_id, Ask::Steps { steps: self.steps.clone() }, cx);
        cx.spawn(async move |this, cx| {
            // Without an answer it only shows what the conversation knows.
            let there = there.await.unwrap_or_default();
            this.update(cx, |this, cx| {
                this.is_undone = there.is_undone;
                // One change for each file instead of one for each step.
                if !there.changes.is_empty() {
                    let files = there.changes.into_iter().map(ChangedFile::from).collect();
                    this.take(Changed { files, ..this.changed.clone() });
                }
                cx.emit(Resizes(Instant::now()));
                cx.notify();
            })
        })
        .detach();
    }

    fn take(&mut self, mut changed: Changed) {
        // The computer only knows the files, and the conversation how the pictures look.
        for file in changed.files.iter_mut().filter(|file| file.shot.is_none() && file.kind != ChangeKind::Deleted) {
            let known = self.changed.files.iter().find(|known| known.path == file.path);
            file.shot = known.and_then(|known| known.shot.clone());
        }
        if self.changed != changed {
            self.lines = changed.files.iter().map(|_| None).collect();
            self.open.retain(|place| *place < changed.files.len());
            self.changed = changed;
            self.saved = Saved::No;
        }
    }

    fn toggle(&mut self, place: usize, cx: &mut Context<Self>) {
        if !self.open.remove(&place) {
            self.open.insert(place);
        }
        self.resizes(cx);
    }

    fn resizes(&self, cx: &mut Context<Self>) {
        cx.emit(Resizes(Instant::now()));
        cx.notify();
    }

    /// Puts the files back to how they were, or does the changes again after that.
    fn undo(&mut self, anyway: bool, cx: &mut Context<Self>) {
        let (Some(is_undone), Some(computer)) = (self.is_undone, &self.computer) else { return };
        (self.in_the_way, self.trouble) = (None, None);
        let (folder, steps) = (computer.folder.clone(), self.steps.clone());
        let done = hands::ask(computer.device_id, Ask::Undo { folder, steps, again: is_undone, anyway }, cx);
        cx.spawn(async move |this, cx| {
            let done = done.await;
            this.update(cx, |this, cx| {
                match done {
                    Ok(Undone::Done(_)) => this.is_undone = Some(!is_undone),
                    Ok(Undone::ChangedSince(files)) => this.in_the_way = Some(files),
                    Err(why) => this.trouble = Some(why),
                }
                this.resizes(cx);
            })
        })
        .detach();
    }

    /// What somebody may want to have on their other devices, or to share.
    fn results(&self) -> Vec<String> {
        let results =
            self.changed.files.iter().filter(|file| file.kind != ChangeKind::Deleted && is_result(&file.path));
        results.map(|file| file.path.to_string()).collect()
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(computer) = &self.computer else { return };
        (self.saved, self.trouble) = (Saved::Now, None);
        let saved = hands::save(computer, self.results(), cx);
        cx.spawn(async move |this, cx| {
            let saved = saved.await;
            this.update(cx, |this, cx| {
                this.saved = if saved.is_ok() { Saved::Yes } else { Saved::No };
                this.trouble = saved.err();
                this.resizes(cx);
            })
        })
        .detach();
        cx.notify();
    }

    fn save_button(&self, cx: &mut Context<Self>) -> Option<Button> {
        let results = self.results();
        // A website is more than its pages.
        let is_whole = !results.is_empty() && results.len() == self.changed.files.len();
        let (words, icon) = match self.saved {
            Saved::Yes => ("Saved", Icon::Check),
            _ if results.iter().all(|path| is_for_photos(path)) => ("Save to Photos", Icon::Photos),
            _ => ("Save to Files", Icon::Folder),
        };
        let button = Button::new("save", words).icon(icon).kind(Kind::Subtle).busy(self.saved == Saved::Now);
        let button = button.on_click(cx.listener(|this, _, _, cx| this.save(cx)));
        (is_whole && self.was_on).then_some(button.disabled(self.saved == Saved::Yes))
    }

    /// Whether the pictures already show everything that there is.
    fn is_only_pictures(&self) -> bool {
        self.changed.files.iter().all(|file| file.shot.is_some())
    }

    /// What was drawn, large enough to look at.
    fn pictures(&self, cx: &mut Context<Self>) -> Option<Div> {
        /// Around the pictures, and between them.
        const ROOM: f32 = 6.;
        const SMALLEST: f32 = 48.;
        let style = cx.style();
        let shots = self.changed.files.iter().enumerate().filter_map(|(place, file)| Some((place, file.shot.clone()?)));
        let shots: Vec<_> = shots.collect();
        let (widest, highest) = match shots.len() {
            0 => return None,
            1 => (WIDTH - 2. * ROOM, 460.),
            _ => ((WIDTH - 3. * ROOM) / 2., 300.),
        };
        let has_names = shots.len() > 1;
        let shots = shots.into_iter().map(|(place, Shot { picture, shape, width })| {
            let width = width.max(SMALLEST).min(widest).min(highest * shape);
            let name = self.changed.files[place].path.clone();
            let opens = self.workplace(cx).map(|workplace| {
                let path = name.clone();
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    exactly::open_result(&workplace, &path, window, cx);
                }
            });
            let picture = div()
                .id(("picture", place))
                .max_w_full()
                .w(px(width))
                .h(px(width / shape))
                .rounded(px(9.))
                .overflow_hidden()
                .aria_label(name.clone())
                .child(img(picture).size_full().object_fit(ObjectFit::Contain).rounded(px(9.)))
                .when_some(opens, |this, opens| this.role(Role::Button).cursor_pointer().on_click(opens));
            let name = has_names.then(|| div().px(px(4.)).text_caption(&style).truncate().child(name));
            div().flex().flex_col().gap(px(4.)).max_w_full().child(picture).children(name)
        });
        Some(div().flex().flex_wrap().justify_center().gap(px(ROOM)).p(px(ROOM)).pb(px(0.)).children(shots))
    }

    fn head(&self, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let c = &style.colors;
        let (files, is_undone) = (&self.changed.files, self.is_undone == Some(true));
        let verb = match files.iter().all(|file| file.kind == ChangeKind::Created) {
            true => "Created",
            false => "Changed",
        };
        let words: SharedString = match (&files[..], is_undone) {
            (_, true) => "Undone".into(),
            ([one], false) if one.shot.is_some() => one.path.clone(),
            ([_], false) => format!("{verb} 1 file").into(),
            (files, false) => format!("{verb} {} files", files.len()).into(),
        };
        let open = (files.len() == 1 && self.is_only_pictures() && !is_undone).then(|| self.open_button(0, true, cx));
        let save = (!is_undone).then(|| self.save_button(cx)).flatten();
        let (added, removed) = self.changed.lines();
        let undo = self.is_undone.map(|_| {
            let (words, icon) = if is_undone { ("Redo", Icon::Named("redo")) } else { ("Undo", Icon::Undo) };
            Button::new("undo", words)
                .icon(icon)
                .kind(Kind::Subtle)
                .on_click(cx.listener(|this, _, _, cx| this.undo(false, cx)))
        });
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .h(high(40.))
            .pl(px(14.))
            .pr(px(6.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_strong(&style)
                    .text_color(if is_undone { c.text_tertiary } else { c.text })
                    .child(words),
            )
            .children(counts(added, removed, cx).filter(|_| !is_undone))
            .child(div().flex_1())
            .children(save)
            .children(open.flatten())
            .children(undo)
    }

    fn file(&mut self, place: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let file = self.changed.files[place].clone();
        let is_open = self.open.contains(&place);
        if is_open && self.lines[place].is_none() {
            let lines = file.diffs.iter().filter_map(|diff| Lines::new(&file.path, diff, cx)).collect();
            self.lines[place] = Some(lines);
        }
        let style = cx.style();
        let c = &style.colors;
        let kind = match file.kind {
            ChangeKind::Created => Some(("New", c.added)),
            ChangeKind::Deleted => Some(("Deleted", c.critical)),
            ChangeKind::Changed => None,
        };
        let group = SharedString::from(format!("file-{place}"));
        let is_result = is_result(&file.path);
        let open = self.open_button(place, is_result, cx).map(|button| {
            let quiet = |this: Div| this.opacity(0.).group_hover(group.clone(), |this| this.opacity(1.));
            div().flex_none().my(px(-2.)).when(!is_result, quiet).child(button)
        });
        let line = div()
            .id(("file", place))
            .group(group)
            .flex()
            .items_center()
            .gap(px(10.))
            .h(high(32.))
            .px(px(10.))
            .mx(px(4.))
            .rounded(px(8.))
            .hover(|this| this.bg(c.subtle_hover))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(place, cx)))
            .child(FileIcon::of(&file.path))
            .child(path(&file.path, cx).flex_1())
            .children(open)
            .children(kind.map(|(name, color)| div().flex_none().text_caption(&style).text_color(color).child(name)))
            .children(counts(file.added, file.removed, cx))
            .child(
                svg()
                    .path("icons/chevron-right.svg")
                    .flex_none()
                    .size(px(14.))
                    .text_color(c.text_tertiary)
                    .with_transformation(Transformation::rotate(percentage(if is_open { 0.25 } else { 0. }))),
            );
        let more = is_open.then(|| {
            let lines = self.lines[place].iter().flatten().map(|lines| lines.draw(window, cx)).collect::<Vec<_>>();
            let nothing = lines.is_empty().then(|| {
                let words = "No preview: this file is very long or isn't text.";
                div().px(px(8.)).text_caption(&style).text_color(c.text_tertiary).child(words)
            });
            div().flex().flex_col().gap(px(6.)).px(px(8.)).pt(px(2.)).pb(px(8.)).children(lines).children(nothing)
        });
        div().flex().flex_col().child(line).child(smooth(("lines", place)).children(more)).into_any_element()
    }

    /// Where its files can be opened, as long as that computer is on.
    fn workplace(&self, cx: &mut App) -> Option<Workplace> {
        Some(Workplace::of(self.computer.as_ref().filter(|_| self.was_on)?, cx))
    }

    /// Opens what is made to be looked at in the app that this computer has for it, and shows the text of the rest here.
    fn open_button(&self, place: usize, is_result: bool, cx: &mut Context<Self>) -> Option<Button> {
        let file = &self.changed.files[place];
        let workplace = self.workplace(cx)?;
        let path = file.path.clone();
        let button = match is_result {
            true => Button::new(("open", place), "Open").kind(Kind::Subtle),
            false => Button::icon_only(("open", place), Icon::Window, "Open"),
        };
        let button = button.on_click(move |_, window, cx| {
            cx.stop_propagation();
            match is_result {
                true => exactly::open_result(&workplace, &path, window, cx),
                false => exactly::open_file(&workplace, &path, None, window, cx),
            }
        });
        (file.kind != ChangeKind::Deleted).then_some(button)
    }

    fn warning(&self, cx: &mut Context<Self>) -> Option<Div> {
        let style = cx.style();
        let c = &style.colors;
        let words = |words: SharedString| {
            div()
                .flex()
                .gap(px(10.))
                .px(px(14.))
                .text_body(&style)
                .child(Icon::Warning.size(px(16.)).mt(px(2.)).flex_none().text_color(c.waiting_text))
                .child(div().flex_1().min_w_0().child(words))
        };
        if let Some(trouble) = &self.trouble {
            return Some(div().pb(px(12.)).child(words(trouble.clone())));
        }
        let files = self.in_the_way.as_ref()?;
        let names = files.iter().take(3).map(|file| file.rsplit('/').next().unwrap_or(file)).collect::<Vec<_>>();
        let names = match files.len() {
            1 => format!("{} was", names[0]),
            0..=3 => format!("{} were", names.join(", ")),
            many => format!("{} and {} more were", names.join(", "), many - 3),
        };
        let text = format!("{names} changed again since then. Undoing also removes those changes.");
        let buttons = div()
            .flex()
            .gap(px(8.))
            .pl(px(40.))
            .child(Button::new("anyway", "Undo anyway").on_click(cx.listener(|this, _, _, cx| this.undo(true, cx))))
            .child(Button::new("leave", "Cancel").kind(Kind::Subtle).on_click(cx.listener(|this, _, _, cx| {
                this.in_the_way = None;
                this.resizes(cx);
            })));
        Some(div().flex().flex_col().gap(px(10.)).pb(px(12.)).child(words(text.into())).child(buttons))
    }
}

impl From<FileChange> for ChangedFile {
    fn from(change: FileChange) -> Self {
        let FileChange { path, kind, added, removed, diff } = change;
        let diffs = if diff.is_empty() { vec![] } else { vec![diff.into()] };
        Self { path: path.into(), kind, added, removed, diffs, shot: None }
    }
}

impl Render for Card {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let count = self.changed.files.len();
        let shown = if self.shows_all || count <= FEW + 1 { count } else { FEW };
        let is_undone = self.is_undone == Some(true);
        let has_list = !is_undone && !self.is_only_pictures();
        let pictures = self.pictures(cx).filter(|_| !is_undone);
        let files: Vec<_> = (0..shown).filter(|_| has_list).map(|place| self.file(place, window, cx)).collect();
        let more = (shown < count).then(|| {
            let words = format!("Show {} more", count - shown);
            div().px(px(4.)).child(Button::new("all", words).kind(Kind::Subtle).on_click(cx.listener(
                |this, _, _, cx| {
                    this.shows_all = true;
                    this.resizes(cx);
                },
            )))
        });
        let radius = style.metrics.card_radius;
        div().relative().w_full().rounded(radius).child(paper(radius)).child(
            div()
                .relative()
                .flex()
                .flex_col()
                .child(smooth("pictures").children(pictures))
                .child(self.head(cx))
                .child(smooth("warning").children(self.warning(cx)))
                .child(smooth("files").children(
                    has_list.then(|| {
                        div().flex().flex_col().pb(px(6.)).child(smooth("list").children(files).children(more))
                    }),
                )),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{is_result, measure};

    #[test]
    fn a_diff_is_measured_before_it_is_drawn() {
        assert_eq!(measure("@@ -1,2 +1,3 @@\n one\n+two\n three\n"), (3, 1));
        assert_eq!(measure("@@ -5 +5 @@\n-a\n+b\n@@ -9,2 +9 @@\n-c\n d\n\\ No newline at end of file\n"), (4, 2));
        assert_eq!(measure(""), (0, 0));
    }

    #[test]
    fn code_is_not_a_result() {
        assert!(is_result("site/Index.HTML") && is_result("invite.pdf"));
        assert!(!is_result("src/main.rs") && !is_result("html"));
    }
}
