//! All of the input and output of a step, or a file of a project, in a window of its own: with colors, line numbers and a
//! search.

use std::{
    ops::{Range, RangeInclusive},
    path::PathBuf,
    rc::Rc,
};

use gpui_kit::component::Sizable;
use gpui_kit::component::input::{Editor, EditorState, LineDecoration, LineDecorationProvider, Position, TabSize};
use gpui_kit::prelude::*;
use gpui_kit::{App, ClipboardItem, Context, Div, Entity, Pixels, SharedString, Window, div, px};
use hub_app::{Account, online};
use hub_client::protocol::ai::computers::{Ask, FileThere};
use hub_local::{CodeEditor, code_editor};
use hub_ui::{ActiveStyle, Button, Icon, Segmented, StyledText, open_beside};
use hub_views::conversation::{
    Step,
    code::{Code, Given},
    is_result,
};
use uuid::Uuid;

use crate::{assistant::Assistant, code, hands, json, model_input::Of, workplace::Workplace};

/// Longer files are for other programs.
const LONGEST: u64 = 4 << 20;

#[derive(Default)]
struct Exactly {
    given: Given,
    /// Everything that is long, one of them in view.
    parts: Vec<(String, Code, Entity<EditorState>)>,
    /// The file that it comes from, if it is one on this computer, and the line that matters.
    file: Option<(PathBuf, usize)>,
    /// Where the person can go on with it.
    program: Option<&'static CodeEditor>,
    shown: usize,
    is_copied: bool,
}

/// `of` is where the hub finds the whole output, if the model got only a part of it.
pub fn open(step: &Step, of: Option<Of>, window: &mut Window, cx: &mut App) {
    let given = Given::of(step);
    let mut parts = given.codes.clone();
    if let [(name, _)] = &mut parts[..] {
        *name = step.kind.input_name().into();
    }
    // The longest one is why somebody wants to see everything, unless something went wrong.
    let mut shown = (0..parts.len()).max_by_key(|at| parts[*at].1.text.len()).unwrap_or(0);
    if !step.output.trim().is_empty() {
        let output = Code::output(&step.given, &step.output);
        if step.has_failed() || parts.get(shown).is_none_or(|(_, longest)| longest.text.len() <= output.text.len()) {
            shown = parts.len();
        }
        parts.push((step.kind.output_name().into(), output));
    }
    let whole = of.zip(step.record.whole.as_ref().map(|kept| kept.id));
    let (known, output) = (step.given.clone(), parts.len().saturating_sub(1));
    let make = move |window: &mut Window, cx: &mut App| {
        let parts = parts.into_iter().map(|(name, code)| {
            let state = editor(&code, window, cx);
            (name, code, state)
        });
        let view = Exactly { given, parts: parts.collect(), shown, ..Exactly::default() };
        cx.new(|cx: &mut Context<Exactly>| {
            if let Some((of, whole)) = whole {
                let ai = Account::session(cx).ai();
                let answer = online(cx, async move { of.kept(&ai, whole).await });
                cx.spawn_in(window, async move |this, cx| {
                    let Ok(whole) = answer.await else { return };
                    let _ = this.update_in(cx, |this, window, cx| {
                        let code = Code::output(&known, &String::from_utf8_lossy(&whole));
                        let state = editor(&code, window, cx);
                        if let Some(part) = this.parts.get_mut(output) {
                            (part.1, part.2) = (code, state);
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            view
        })
    };
    open_beside(step.words(), px(860.), make, window, cx);
}

/// Shows a file, and marks these lines of it. What is not a text is only shown where it is.
pub fn open_file(
    workplace: &Workplace,
    path: &str,
    lines: Option<RangeInclusive<usize>>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(file) = workplace.here(path) else {
        return open_from_another(workplace, path, lines, window, cx);
    };
    let there = file.clone();
    let read = cx.background_spawn(async move {
        let is_short = std::fs::metadata(&there).is_ok_and(|about| about.len() <= LONGEST);
        let data = is_short.then(|| std::fs::read(&there).ok()).flatten();
        data.and_then(text_of).map(|text| (text, code_editor()))
    });
    let window = window.window_handle();
    cx.spawn(async move |cx| {
        let text = read.await;
        let shown = window.update(cx, |_, window, cx| match text {
            Some((text, program)) => {
                let line = lines.as_ref().map_or(1, |lines| *lines.start());
                let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let view = Exactly { file: Some((file, line)), program, ..Exactly::default() };
                show_file(view, name, text, lines, window, cx);
            }
            None => cx.reveal_path(&file),
        });
        let _ = shown;
    })
    .detach();
}

/// Opens what is made to be looked at in the program that this computer has for it.
pub fn open_result(workplace: &Workplace, path: &str, window: &mut Window, cx: &mut App) {
    match workplace.here(path) {
        Some(file) => cx.open_with_system(&file),
        None => open_from_another(workplace, path, None, window, cx),
    }
}

/// The same for a file on another computer. What is not a text gets a copy here.
fn open_from_another(
    workplace: &Workplace,
    path: &str,
    lines: Option<RangeInclusive<usize>>,
    window: &mut Window,
    cx: &mut App,
) {
    let ask = Ask::ReadFile { folder: workplace.folder.clone(), path: path.to_owned() };
    let read = hands::ask::<FileThere>(workplace.computer, ask, cx);
    let name = hands::name(path).to_string();
    let opens = is_result(path);
    let window = window.window_handle();
    cx.spawn(async move |cx| {
        let data = match read.await {
            Ok(FileThere { data, .. }) => data.0,
            Err(why) => return cx.update(|cx| say(why, cx)),
        };
        if !opens && let Some(text) = text_of(data.clone()) {
            let view = Exactly::default();
            let _ = window.update(cx, |_, window, cx| show_file(view, name, text, lines, window, cx));
            return;
        }
        let copied = cx.background_spawn(async move { copy(&name, &data) }).await;
        cx.update(|cx| match copied {
            Ok(file) if opens => cx.open_with_system(&file),
            Ok(file) => cx.reveal_path(&file),
            Err(error) => say(error.to_string().into(), cx),
        });
    })
    .detach();
}

fn say(why: SharedString, cx: &mut App) {
    Assistant::listening(cx).update(cx, |assistant, cx| assistant.fails(why, cx));
}

/// Every copy has a folder of its own, so that it keeps its name.
fn copy(name: &str, data: &[u8]) -> std::io::Result<PathBuf> {
    let folder = std::env::temp_dir().join("private-home-hub").join(Uuid::new_v4().to_string());
    std::fs::create_dir_all(&folder)?;
    let file = folder.join(name);
    std::fs::write(&file, data)?;
    Ok(file)
}

fn text_of(data: Vec<u8>) -> Option<String> {
    let is_short = data.len() as u64 <= LONGEST;
    String::from_utf8(data).ok().filter(|text| is_short && !text.contains('\0'))
}

fn show_file(
    view: Exactly,
    name: String,
    text: String,
    lines: Option<RangeInclusive<usize>>,
    window: &mut Window,
    cx: &mut App,
) {
    let title = name.clone();
    let make = move |window: &mut Window, cx: &mut App| {
        let code = Code::file(&name, text);
        let state = editor(&code, window, cx);
        if let Some(lines) = lines {
            let place = Position::new(lines.start().saturating_sub(1) as u32, 0);
            state.update(cx, |state, cx| {
                state.set_cursor_position(place, window, cx);
                state.create_line_decorations_collection(Rc::new(Marked(lines)), cx);
            });
        }
        cx.new(|_| Exactly { parts: vec![(name.into(), code, state)], ..view })
    };
    open_beside(title, px(960.), make, window, cx);
}

/// The lines that an answer is about, counted from 1.
struct Marked(RangeInclusive<usize>);

impl LineDecorationProvider for Marked {
    fn line_decorations(&self, rows: Range<usize>, cx: &App) -> Vec<LineDecoration> {
        let color = cx.style().colors.accent.opacity(0.16);
        let marked = rows.filter(|row| self.0.contains(&(row + 1)));
        marked.map(|row| LineDecoration::new(row).with_background(color)).collect()
    }
}

pub fn editor(code: &Code, window: &mut Window, cx: &mut App) -> Entity<EditorState> {
    cx.new(|cx| {
        let state = EditorState::new(window, cx).soft_wrap(true);
        // Other numbers than those of the file would be wrong.
        let state = state.line_number(code.language.is_some() && code.first_line == 1);
        let state = state.language(code.language.clone().unwrap_or_default());
        let state = state.tab_size(TabSize { tab_size: code.indentation(), hard_tabs: false });
        // Lines for each level of what a command prints would mean nothing.
        let state = state.indent_guides(code.language.is_some());
        let mut state = state.default_value(SharedString::from(code.text.clone()));
        if code.is_json() {
            state.set_highlighter_factory(json::highlighter(), cx);
        }
        state
    })
}

/// High enough for the longest of these texts, but never higher than what fits on every screen. So the window keeps its size
/// when somebody goes from one to the other.
pub fn height<'a>(all: impl Iterator<Item = &'a Code>, cx: &App) -> Pixels {
    let lines = |code: &Code| code.text.lines().map(|line| 1 + line.chars().count() / 110).sum::<usize>();
    let most = all.map(lines).max().unwrap_or_default();
    (cx.style().metrics.code.line * (most as f32 + 1.)).clamp(px(120.), px(520.))
}

pub fn draw(state: &Entity<EditorState>, height: Pixels, cx: &App) -> Div {
    let style = cx.style();
    let editor = Editor::new(state)
        .readonly(true)
        .appearance(false)
        .bordered(false)
        // With as little around it as there can be, so that a marked line goes from edge to edge.
        .xsmall()
        .h(height)
        .text_code(&style);
    div().rounded(px(10.)).overflow_hidden().bg(style.colors.code).py(px(12.)).child(editor)
}

impl Render for Exactly {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pick = cx.entity().downgrade();
        let names = (self.parts.len() > 1).then(|| {
            let names = self.parts.iter().map(|(name, ..)| name.clone().into()).collect::<Vec<SharedString>>();
            Segmented::of("parts", names, self.shown, move |at, _, cx| {
                let picked = pick.update(cx, |this, cx| {
                    (this.shown, this.is_copied) = (at, false);
                    cx.notify();
                });
                let _ = picked;
            })
        });
        let copy = Button::new("copy-all", if self.is_copied { "Copied" } else { "Copy" })
            .icon(if self.is_copied { Icon::Check } else { Icon::Copy })
            .on_click(cx.listener(|this, _, _, cx| {
                let Some((_, code, _)) = this.parts.get(this.shown) else { return };
                cx.write_to_clipboard(ClipboardItem::new_string(code.text.to_string()));
                this.is_copied = true;
                cx.notify();
            }));
        let folder = self.file.clone().map(|(file, _)| {
            Button::new("folder", "Show in folder").icon(Icon::Folder).on_click(move |_, _, cx| cx.reveal_path(&file))
        });
        let program = self.program.zip(self.file.clone()).map(|(program, (file, line))| {
            Button::new("program", format!("Open in {}", program.name)).icon(Icon::Apart).on_click(move |_, _, cx| {
                if let Err(error) = program.open(&file, line) {
                    tracing::warn!("{} couldn't be started: {error}", program.name);
                    cx.reveal_path(&file);
                }
            })
        });
        let left = div().flex().gap(px(8.)).children(names).children(program).children(folder);
        let editor = self
            .parts
            .get(self.shown)
            .map(|(.., state)| draw(state, height(self.parts.iter().map(|(_, code, _)| code), cx), cx));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .children(code::draw_values(&self.given, cx))
            .children(editor)
            .child(div().flex().items_center().justify_between().child(left).child(copy))
    }
}
