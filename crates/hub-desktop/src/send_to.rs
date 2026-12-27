//! A small window that asks where files should go: a screenshot, something from the menu of the file manager, or photos and
//! files that the hub has. It lists whatever takes them, see [`Section::takes`](hub_app::Section::takes). Nothing is
//! sent from here. Whoever chose a chat or an email sees the files there, writes something and sends it.

use std::path::{Path, PathBuf};

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, FontWeight, KeyBinding, ObjectFit, Pixels, Role, ScrollHandle, SharedString,
    Window, actions, div, img, px, size,
};
use hub_app::{DraggedFiles, SendFiles, Taker, failure};
use hub_files_ui::FILES;
use hub_pages_ui::sections::sections;
use hub_ui::{ActiveStyle, Follows, Icon, Notice, Scrolls, Style, StyledText, Tone, high, progress_ring};

use crate::floating;

actions!(send_to, [Up, Down, Take, Leave]);

/// Where the keys of this window count.
const CONTEXT: &str = "SendTo";
/// Which one of the [`floating`] windows it is.
const KIND: &str = "send-to";
const WIDTH: Pixels = px(440.);
const HEIGHT: Pixels = px(560.);
const LINE: f32 = 46.;

pub fn init(cx: &mut App) {
    let keys = format!("{CONTEXT} > Input");
    cx.bind_keys([
        KeyBinding::new("up", Up, Some(&keys)),
        KeyBinding::new("down", Down, Some(&keys)),
        KeyBinding::new("enter", Take, Some(&keys)),
        KeyBinding::new("escape", Leave, Some(&keys)),
    ]);
    cx.set_global(SendFiles(|files, cx| {
        if !files.ids.is_empty() {
            show(Files::OnHub(files), cx);
        }
    }));
}

/// Asks where these files of this computer should go.
pub fn ask(files: Vec<PathBuf>, cx: &mut App) {
    if !files.is_empty() {
        show(Files::Here(files), cx);
    }
}

fn show(files: Files, cx: &mut App) {
    floating::close_kind(KIND, cx);
    floating::toggle(KIND, size(WIDTH, HEIGHT), |_, window, cx| SendTo::new(files, window, cx), cx);
}

/// What somebody wants to send.
#[derive(Clone)]
enum Files {
    /// They are on this computer.
    Here(Vec<PathBuf>),
    /// They come to this computer once it is clear where they go.
    OnHub(DraggedFiles),
}

impl Files {
    fn count(&self) -> usize {
        match self {
            Self::Here(paths) => paths.len(),
            Self::OnHub(files) => files.ids.len(),
        }
    }
}

struct SendTo {
    files: Files,
    /// They are on the way to this computer.
    is_bringing: bool,
    trouble: Option<SharedString>,
    takers: Vec<Taker>,
    words: Entity<InputState>,
    chosen: usize,
    scroll: ScrollHandle,
    _follows: Follows,
}

impl SendTo {
    fn new(files: Files, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let paths: &[PathBuf] = if let Files::Here(paths) = &files { paths } else { &[] };
        // What the hub has already does not go into its files once more.
        let is_there = |id| matches!(files, Files::OnHub(_)) && id == FILES.id;
        let mine = sections().filter(|section| section.is_for_me(cx) && !is_there(section.id));
        let mine: Vec<_> = mine.filter_map(|section| section.take).collect();
        let mut takers: Vec<_> = mine.into_iter().flat_map(|take| take(paths, cx)).collect();
        // The few places first, so that they are always at the same spot.
        takers.sort_by_key(|taker| !taker.is_place);
        let words = cx.new(|cx| InputState::new(window, cx).placeholder("Search people and chats"));
        words.update(cx, |words, cx| words.focus(window, cx));
        cx.subscribe(&words, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.chosen = 0;
                cx.notify();
            }
        })
        .detach();
        let scroll = ScrollHandle::new();
        let _follows = Style::follow_system(window, cx);
        Self { files, is_bringing: false, trouble: None, takers, words, chosen: 0, scroll, _follows }
    }

    /// Those that somebody looks for.
    fn listed(&self, cx: &App) -> Vec<Taker> {
        let words = self.words.read(cx).value().trim().to_lowercase();
        let fits = |known: &str| {
            let known = known.to_lowercase();
            words.split_whitespace().all(|word| known.split_whitespace().any(|part| part.starts_with(word)))
        };
        let known = |taker: &&Taker| fits(&format!("{} {}", taker.name, taker.note));
        let mut listed: Vec<_> = self.takers.iter().filter(known).cloned().collect();
        // Whoever has the name comes before the groups they are in.
        listed.sort_by_key(|taker| !fits(&taker.name));
        listed
    }

    fn is_searching(&self, cx: &App) -> bool {
        !self.words.read(cx).value().trim().is_empty()
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let listed = self.listed(cx);
        self.chosen = self.chosen.saturating_add_signed(by).min(listed.len().saturating_sub(1));
        // The heading over the chats is one of the lines, too.
        let places = listed.iter().filter(|taker| taker.is_place).count();
        self.scroll.scroll_to_item(self.chosen + usize::from(!self.is_searching(cx) && self.chosen >= places));
        cx.notify();
    }

    fn take(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(taker) = self.listed(cx).get(index).cloned().filter(|_| !self.is_bringing) else { return };
        let files = match self.files.clone() {
            Files::Here(paths) => {
                floating::close(KIND, window, cx);
                return cx.defer(move |cx| (taker.take)(paths, cx));
            }
            Files::OnHub(files) => files.bring(cx),
        };
        (self.chosen, self.is_bringing, self.trouble) = (index, true, None);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let brought = files.await;
            _ = this.update_in(cx, |this, window, cx| match brought {
                Ok(paths) if paths.is_empty() => {
                    (this.is_bringing, this.trouble) = (false, Some("Folders can't be sent.".into()));
                    cx.notify();
                }
                Ok(paths) => {
                    floating::close(KIND, window, cx);
                    cx.defer(move |cx| (taker.take)(paths, cx));
                }
                Err(error) => {
                    (this.is_bringing, this.trouble) = (false, Some(failure(&error, cx)));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn line(&self, index: usize, taker: &Taker, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        div()
            .id(("taker", index))
            .role(Role::ListItem)
            .aria_label(taker.name.clone())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .h(high(LINE))
            .px(px(12.))
            .rounded(style.metrics.control_radius)
            .when(index == self.chosen, |this| this.bg(c.selected))
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if this.chosen != index && !this.is_bringing {
                    this.chosen = index;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| this.take(index, window, cx)))
            .child(div().flex().flex_none().justify_center().w(px(30.)).child(taker.sign.size(px(26.))))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().text_body(&style).text_color(c.text).child(taker.name.clone()))
                    .when(!taker.note.is_empty(), |this| {
                        this.child(div().truncate().text_caption(&style).child(taker.note.clone()))
                    }),
            )
            .children((index == self.chosen && self.is_bringing).then(|| progress_ring("bringing", px(16.), cx)))
            .into_any_element()
    }

    /// What it is about, so that nobody sends something else than they think.
    fn head(&self, cx: &App) -> impl IntoElement + use<> {
        let style = cx.style();
        let c = &style.colors;
        let (front, name) = match &self.files {
            Files::Here(paths) => {
                let first = paths.first().cloned().unwrap_or_default();
                let name = SharedString::from(first.file_name().unwrap_or_default().to_string_lossy().into_owned());
                let front = if is_shown(&first) {
                    img(first).size(px(44.)).rounded(px(6.)).object_fit(ObjectFit::Cover).into_any_element()
                } else {
                    let icon = if first.is_dir() { Icon::Folder } else { Icon::File };
                    icon.size(px(30.)).painted().into_any_element()
                };
                (front, name)
            }
            Files::OnHub(files) => (files.icon().size(px(30.)).painted().into_any_element(), files.name().clone()),
        };
        // The name of several on the hub is for all of them, such as “3 photos”.
        let note = match self.files.count().saturating_sub(1) {
            0 => None,
            _ if matches!(self.files, Files::OnHub(_)) => None,
            1 => Some("and 1 more".to_owned()),
            others => Some(format!("and {others} more")),
        };
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .px(px(16.))
            .pt(px(14.))
            .pb(px(12.))
            .child(div().flex().flex_none().items_center().justify_center().size(px(44.)).child(front))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div().text_body(&style).font_weight(FontWeight::SEMIBOLD).text_color(c.text).child("Send to"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(4.))
                            .text_caption(&style)
                            .child(div().min_w_0().truncate().child(name))
                            .children(note.map(|note| div().flex_none().child(note))),
                    ),
            )
    }
}

/// Whether the app can draw it as it is.
fn is_shown(path: &Path) -> bool {
    let ending = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    ["png", "jpg", "jpeg", "gif", "webp", "bmp"].contains(&ending.as_str())
}

impl Render for SendTo {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let listed = self.listed(cx);
        let mut lines = Vec::new();
        for (index, taker) in listed.iter().enumerate() {
            let begins = !self.is_searching(cx) && !taker.is_place && (index == 0 || listed[index - 1].is_place);
            if begins {
                let name = div().flex_none().px(px(12.)).pt(px(10.)).pb(px(4.)).text_caption(&style).child("Chats");
                lines.push(name.text_color(c.text_tertiary).into_any_element());
            }
            lines.push(self.line(index, taker, cx));
        }
        if listed.is_empty() {
            let nothing = div().p(px(16.)).text_caption(&style).child("No results");
            lines.push(nothing.into_any_element());
        }
        let field = Input::new(&self.words)
            .appearance(false)
            .bordered(false)
            .focus_bordered(false)
            .aria_label("Search people and chats")
            .px(px(0.))
            .letters(style.metrics.body);
        floating::card(size(WIDTH, HEIGHT), cx)
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &Up, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &Take, window, cx| this.take(this.chosen, window, cx)))
            .on_action(cx.listener(|_, _: &Leave, window, cx| floating::close(KIND, window, cx)))
            .child(self.head(cx))
            .children(self.trouble.clone().map(|words| {
                let words = Notice::new(Tone::Caution, words);
                div().flex_none().px(px(16.)).pb(px(12.)).child(words)
            }))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(high(44.))
                    .px(px(16.))
                    .gap(px(12.))
                    .border_y_1()
                    .border_color(c.divider)
                    .child(Icon::Search.size(px(16.)).flex_none().text_color(c.text_secondary))
                    .child(field),
            )
            .child(
                div()
                    .id("takers")
                    .relative()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .p(px(6.))
                    .scrolls()
                    .track_scroll(&self.scroll)
                    .children(lines),
            )
    }
}
