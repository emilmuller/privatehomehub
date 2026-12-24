//! Taking things back, the same way everywhere: Ctrl+Z works for as long as somebody is signed in, one step after the
//! other. When something is gone, a line at the bottom of the window offers the same. The line also says when something
//! that takes a single click did not work.

use std::time::Duration;

use gpui_kit::{AnyElement, App, Global, SharedString, Task, Window, WindowId};
use hub_client::{Error, Session};
use hub_ui::{Button, Icon, passing};

use crate::{Account, failure, online, windows::last_window};

/// How long the line stays.
const SHOWN: Duration = Duration::from_secs(8);
/// What somebody did longer ago they do not want to undo step by step.
const KEPT: usize = 50;

type Back = Box<dyn FnOnce(&mut App) -> Task<Result<(), Error>>>;

#[derive(Default)]
struct Done {
    /// The last one at the end.
    steps: Vec<Back>,
    line: Option<Line>,
    count: usize,
}

impl Global for Done {}

/// What the window says at the moment.
struct Line {
    window: WindowId,
    /// Counts them, so that each one moves into view.
    id: usize,
    words: SharedString,
    can_undo: bool,
    _passes: Task<()>,
}

/// Lets somebody take back what they just did. `back` asks the hub for that. Nothing is said about it, because they see
/// that it worked.
pub fn can_undo<F>(back: impl FnOnce(Session) -> F + 'static, cx: &mut App)
where
    F: Future<Output = Result<(), Error>> + Send + 'static,
{
    let back = |cx: &mut App| {
        let answer = online(cx, back(Account::session(cx)));
        cx.spawn(async move |_| answer.await)
    };
    let steps = &mut cx.default_global::<Done>().steps;
    steps.push(Box::new(back));
    if steps.len() > KEPT {
        drop(steps.remove(0));
    }
}

/// The same for something that is gone now and may be wanted back. This is the only thing worth a line of words.
pub fn gone<F>(words: impl Into<SharedString>, back: impl FnOnce(Session) -> F + 'static, cx: &mut App)
where
    F: Future<Output = Result<(), Error>> + Send + 'static,
{
    can_undo(back, cx);
    say(words.into(), true, cx);
}

/// Takes back what somebody did last.
pub fn undo(cx: &mut App) {
    let done = cx.default_global::<Done>();
    let Some(back) = done.steps.pop() else { return };
    done.line = None;
    let answer = back(cx);
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        if let Err(error) = answer.await {
            cx.update(|cx| did_not_work("Couldn't undo", &error, cx));
        }
    })
    .detach();
}

/// Has the hub do what somebody clicked on, and goes on with `then`, for example to let them undo it. If it does not
/// work, a line at the bottom of the window says so, because by then they may be on another page. `couldnt` begins it,
/// such as “Couldn't delete album”.
pub fn attempt<T, F>(
    couldnt: &'static str,
    call: impl FnOnce(Session) -> F,
    then: impl FnOnce(T, &mut App) + 'static,
    cx: &mut App,
) where
    T: Send + 'static,
    F: Future<Output = Result<T, Error>> + Send + 'static,
{
    let answer = online(cx, call(Account::session(cx)));
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| match answer {
            Ok(answer) => then(answer, cx),
            Err(error) => did_not_work(couldnt, &error, cx),
        });
    })
    .detach();
}

/// Says that at the bottom of the window.
pub fn did_not_work(couldnt: &str, error: &Error, cx: &mut App) {
    let why = failure(error, cx);
    say(format!("{couldnt}. {why}").into(), false, cx);
}

/// Whether there is anything to take back.
pub fn is_anything_done(cx: &App) -> bool {
    cx.try_global::<Done>().is_some_and(|done| !done.steps.is_empty())
}

pub(crate) fn forget(cx: &mut App) {
    cx.set_global(Done::default());
}

fn say(words: SharedString, can_undo: bool, cx: &mut App) {
    let Some(window) = last_window(cx) else { return };
    let passes = cx.spawn(async move |cx| {
        cx.background_executor().timer(SHOWN).await;
        cx.update(|cx| {
            cx.global_mut::<Done>().line = None;
            cx.refresh_windows();
        });
    });
    let done = cx.default_global::<Done>();
    done.count += 1;
    done.line = Some(Line { window, id: done.count, words, can_undo, _passes: passes });
    cx.refresh_windows();
}

/// The line, in the window where somebody did it.
pub(crate) fn line(window: &Window, cx: &App) -> Option<AnyElement> {
    let line = cx.try_global::<Done>()?.line.as_ref()?;
    if line.window != window.window_handle().window_id() {
        return None;
    }
    let button = line
        .can_undo
        .then(|| Button::new("undo", "Undo").icon(Icon::Undo).hint(undo_keys()).on_click(|_, _, cx| undo(cx)));
    Some(passing(("undo-line", line.id), line.words.clone(), button, cx))
}

fn undo_keys() -> &'static str {
    if cfg!(target_os = "macos") { "⌘Z" } else { "Ctrl+Z" }
}
