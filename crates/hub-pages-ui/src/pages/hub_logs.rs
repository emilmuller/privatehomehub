//! What the programs of the hub have written down. Whoever looks after the hub often has no screen at it, and wants to
//! know why something didn't work.

use std::{cell::RefCell, ops::Range, rc::Rc, time::Duration};

use gpui_kit::component::{
    Sizable,
    input::{Editor, EditorState, InputEvent, InputState, LineDecoration, LineDecorationProvider},
};
use gpui_kit::prelude::*;
use gpui_kit::{App, ClipboardItem, Context, Entity, Pixels, SharedString, Task, Window, div, px};
use hub_app::{Account, Loaded, failure};
use hub_client::protocol::machine::{LogLevel, LogPage, LogPart, LogQuery};
use hub_ui::{ActiveStyle, Button, Field, Icon, Segmented, StyledText, open_one_beside, region};
use hub_views::machine::{LogText, log_name};
use jiff::ZonedDateTime;

const WIDTH: Pixels = px(960.);
const HEIGHT: Pixels = px(500.);
/// How often it looks for new lines.
const EVERY: Duration = Duration::from_secs(5);
/// While somebody types.
const PAUSE: Duration = Duration::from_millis(250);

pub fn open(parts: Vec<LogPart>, window: &mut Window, cx: &mut App) {
    let make = move |window: &mut Window, cx: &mut App| cx.new(|cx| HubLogs::new(parts, window, cx));
    open_one_beside("hub-logs", "Logs", WIDTH, make, window, cx);
}

struct HubLogs {
    parts: Vec<LogPart>,
    query: LogQuery,
    words: Entity<InputState>,
    page: Loaded<LogPage>,
    text: LogText,
    levels: Rc<Levels>,
    shown: Entity<EditorState>,
    is_copied: bool,
    /// Gets the earlier lines.
    earlier: Option<Task<()>>,
    looks: Task<()>,
}

/// Which rows are warnings and errors, for the editor that shows them.
#[derive(Default)]
struct Levels(RefCell<LogText>);

impl LineDecorationProvider for Levels {
    fn line_decorations(&self, rows: Range<usize>, cx: &App) -> Vec<LineDecoration> {
        let (log, colors) = (self.0.borrow(), &cx.style().colors);
        let marked = rows.filter_map(|row| {
            let color = match log.level_of(row)? {
                LogLevel::Error => colors.critical,
                _ => colors.waiting,
            };
            Some(LineDecoration::new(row).with_background(color.opacity(0.14)))
        });
        marked.collect()
    }
}

impl HubLogs {
    fn new(parts: Vec<LogPart>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let words = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        cx.subscribe_in(&words, window, |this, words, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::Change) {
                this.query.with = words.read(cx).value().trim().to_owned();
                this.look(PAUSE, window, cx);
            }
        })
        .detach();
        let levels = Rc::new(Levels::default());
        let shown = cx.new(|cx| {
            let state = EditorState::new(window, cx).soft_wrap(true).line_number(false).indent_guides(false);
            let mut state = state.scroll_beyond_last_line(Some(0));
            state.create_line_decorations_collection(levels.clone(), cx);
            state
        });
        let query = LogQuery { part: parts.first().copied().unwrap_or_default(), ..LogQuery::default() };
        let mut this = Self {
            parts,
            query,
            words,
            page: Loaded::Loading,
            text: LogText::default(),
            levels,
            shown,
            is_copied: false,
            earlier: None,
            looks: Task::ready(()),
        };
        this.look(Duration::ZERO, window, cx);
        this
    }

    /// Gets what somebody wants to see now, and what is new from then on.
    fn look(&mut self, pause: Duration, window: &mut Window, cx: &mut Context<Self>) {
        (self.earlier, self.is_copied) = (None, false);
        let (query, mut is_first) = (self.query.clone(), true);
        self.looks = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(pause).await;
            loop {
                let Ok(session) = cx.update(|_, cx| Account::session(cx)) else { return };
                let query = query.clone();
                let Ok(asked) =
                    this.update(cx, |_, cx| hub_app::online(cx, async move { session.hub_logs(&query).await }))
                else {
                    return;
                };
                let answer = asked.await;
                let taken = this.update_in(cx, |this, window, cx| {
                    match answer {
                        Ok(page) => this.take(page, is_first, window, cx),
                        Err(error) if is_first => this.page = Loaded::Failed(failure(&error, cx)),
                        // What is there stays there, and the next look may work again.
                        Err(_) => {}
                    }
                    cx.notify();
                });
                if taken.is_err() {
                    return;
                }
                is_first = false;
                cx.background_executor().timer(EVERY).await;
            }
        });
    }

    /// The newest lines. Earlier ones that somebody has asked for stay before them.
    fn take(&mut self, mut new: LogPage, is_first: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !is_first
            && let Loaded::Ready(old) = &self.page
            && let Some(first) = new.lines.first().map(|line| line.at)
        {
            let before = old.lines.iter().take_while(|line| line.at < first).cloned().collect::<Vec<_>>();
            if !before.is_empty() {
                new = LogPage { lines: [before, new.lines].concat(), has_earlier: old.has_earlier };
            }
        }
        let shown = self.shown.read(cx);
        let is_same = !is_first && matches!(&self.page, Loaded::Ready(old) if *old == new);
        // Somebody is about to copy something.
        if is_same || !is_first && !shown.selected_value().is_empty() {
            return;
        }
        let is_at_the_end = shown.visible_row_range().is_none_or(|rows| rows.end >= self.text.rows);
        let scroll = (!is_first && !is_at_the_end).then(|| shown.scroll_y_f64());
        self.page = Loaded::Ready(new);
        self.write(scroll, window, cx);
    }

    /// Shows the lines, and the newest one at the end unless somebody reads something else.
    fn write(&mut self, scroll: Option<f64>, window: &mut Window, cx: &mut Context<Self>) {
        let Loaded::Ready(page) = &self.page else { return };
        self.text = LogText::of(&page.lines, &ZonedDateTime::now(), &region());
        self.levels.0.replace(self.text.clone());
        let text = SharedString::from(self.text.text.clone());
        self.shown.update(cx, |shown, cx| {
            shown.set_value(text, window, cx);
            // It goes no further than there is something.
            shown.set_scroll_y_f64(scroll.unwrap_or(-1e9), cx);
        });
    }

    fn show_earlier(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Loaded::Ready(page) = &self.page else { return };
        let query = LogQuery { before: page.lines.first().map(|line| line.at), ..self.query.clone() };
        let session = Account::session(cx);
        let asked = hub_app::online(cx, async move { session.hub_logs(&query).await });
        self.earlier = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = asked.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.earlier = None;
                if let (Ok(earlier), Loaded::Ready(page)) = (answer, &mut this.page) {
                    page.has_earlier = earlier.has_earlier;
                    page.lines.splice(..0, earlier.lines);
                    // They begin with what somebody has just asked for.
                    this.write(Some(0.), window, cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// What the assistant is asked: about the lines that somebody has selected, or about everything that is shown.
    fn question(&self, cx: &App) -> String {
        let part = log_name(self.query.part);
        let chosen = self.shown.read(cx).selected_value();
        if !chosen.trim().is_empty() {
            return format!(
                "What do these lines from the logs (“{part}”) mean, and do I have to do anything?\n\n```\n{chosen}\n```"
            );
        }
        let with = match self.query.with.as_str() {
            "" => String::new(),
            with => format!(" Look at the lines with “{with}” first."),
        };
        format!("Read the logs of the last days (“{part}”). Is something wrong, why, and what can I do?{with}")
    }

    fn nothing(&self) -> &'static str {
        match (self.query.with.is_empty(), self.query.problems) {
            (false, _) => "No results",
            (true, true) => "No problems in the last 14 days",
            (true, false) => "Nothing yet",
        }
    }
}

impl Render for HubLogs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let (this, other) = (cx.entity().downgrade(), cx.entity().downgrade());
        let parts = (self.parts.len() > 1).then(|| {
            let names = self.parts.iter().map(|part| log_name(*part).into()).collect();
            let now = self.parts.iter().position(|part| *part == self.query.part).unwrap_or_default();
            Segmented::of("parts", names, now, move |at, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.query.part = this.parts[at];
                    this.look(Duration::ZERO, window, cx);
                    cx.notify();
                });
            })
        });
        let problems = Segmented::new("problems", &["Everything", "Problems"], self.query.problems.into(), {
            move |at, window, cx| {
                let _ = other.update(cx, |this, cx| {
                    this.query.problems = at == 1;
                    this.look(Duration::ZERO, window, cx);
                    cx.notify();
                });
            }
        });
        let search = div().flex_1().min_w(px(160.)).child(Field::new(&self.words, "Search").bare().icon(Icon::Search));
        let lines = match &self.page {
            Loaded::Ready(page) if page.lines.is_empty() => {
                let words = div().text_body(&style).text_color(style.colors.text_secondary).child(self.nothing());
                div().size_full().flex().items_center().justify_center().child(words).into_any_element()
            }
            Loaded::Ready(_) => Editor::new(&self.shown)
                .readonly(true)
                .appearance(false)
                .bordered(false)
                .xsmall()
                .h_full()
                .text_code(&style)
                .into_any_element(),
            waiting => waiting.show(cx, |_| div().into_any_element()),
        };
        let has_earlier = matches!(&self.page, Loaded::Ready(page) if page.has_earlier);
        let earlier = has_earlier.then(|| {
            let earlier = Button::new("earlier", "Show earlier").icon(Icon::Named("history"));
            let earlier = earlier.busy(self.earlier.is_some());
            earlier.on_click(cx.listener(|this, _, window, cx| this.show_earlier(window, cx)))
        });
        let copy = Button::new("copy-all", if self.is_copied { "Copied" } else { "Copy" })
            .icon(if self.is_copied { Icon::Check } else { Icon::Copy })
            .on_click(cx.listener(|this, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(this.text.text.clone()));
                this.is_copied = true;
                cx.notify();
            }));
        let ask = Button::new("ask", "Find the cause with AI").icon(Icon::Assistant).on_click(cx.listener(
            |this, _, _, cx| {
                let question = this.question(cx);
                hub_chat_ui::ask(question, cx);
            },
        ));
        let ground = div().h(HEIGHT).rounded(px(10.)).overflow_hidden().bg(style.colors.code).py(px(12.)).child(lines);
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(div().flex().flex_wrap().items_center().gap(px(10.)).children(parts).child(problems).child(search))
            .child(ground)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().children(earlier))
                    .child(div().flex().gap(px(10.)).child(ask).child(copy)),
            )
    }
}
