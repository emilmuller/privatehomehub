//! Taking things back, the same way everywhere: Ctrl+Z works for as long as somebody is signed in, one step after the
//! other. When something is gone, a line at the bottom of the window offers the same. The line also says when something
//! that takes a single click did not work, or went wrong later.

use std::{collections::HashMap, rc::Rc, time::Duration};

use gpui_kit::{AnyElement, App, Global, Pixels, SharedString, Task, Window, WindowId, px};
use hub_client::{Error, Session};
use hub_ui::{Button, Icon, passing, shortcut};
use uuid::Uuid;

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
    offers: Offers,
    _passes: Task<()>,
}

/// What somebody can do about it right there.
#[derive(Clone)]
enum Offers {
    Nothing,
    Undo,
    /// Shows what it is about.
    Open(Rc<dyn Fn(&mut App)>),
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
    say(words.into(), Offers::Undo, cx);
}

/// The same for something that somebody deleted and that Activity keeps for a while. `change` is the one that deleted it.
pub fn can_restore(words: &str, change: Uuid, cx: &mut App) {
    let restore = move |session: Session| async move { session.undo_change(change).await.map(drop) };
    gone(format!("{words}. You can restore it in Activity for 30 days"), restore, cx);
}

/// Says that something did not work, for what has no place of its own to say it. `what` is a sentence.
pub fn did_not_work(what: &str, error: &Error, cx: &mut App) {
    let why = failure(error, cx);
    say(format!("{what} {why}").into(), Offers::Nothing, cx);
}

/// Says that something went wrong which somebody thinks is done. `open` shows it.
pub fn went_wrong(words: impl Into<SharedString>, open: impl Fn(&mut App) + 'static, cx: &mut App) {
    say(words.into(), Offers::Open(Rc::new(open)), cx);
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
            cx.update(|cx| did_not_work("Couldn't undo.", &error, cx));
        }
    })
    .detach();
}

/// Whether there is anything to take back.
pub fn is_anything_done(cx: &App) -> bool {
    cx.try_global::<Done>().is_some_and(|done| !done.steps.is_empty())
}

pub(crate) fn forget(cx: &mut App) {
    cx.set_global(Done::default());
}

fn say(words: SharedString, offers: Offers, cx: &mut App) {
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
    done.line = Some(Line { window, id: done.count, words, offers, _passes: passes });
    cx.refresh_windows();
}

/// What is so far from the bottom of windows stays in view, such as the apps on Home.
#[derive(Default)]
struct Clear(HashMap<WindowId, Pixels>);

impl Global for Clear {}

/// Keeps the line off what a window has at its bottom.
pub fn keep_clear(height: Pixels, window: &Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    if cx.try_global::<Clear>().and_then(|clear| clear.0.get(&id)) != Some(&height) {
        cx.default_global::<Clear>().0.insert(id, height);
    }
}

/// The line, in the window where somebody did it.
pub(crate) fn line(window: &Window, cx: &App) -> Option<AnyElement> {
    let line = cx.try_global::<Done>()?.line.as_ref()?;
    if line.window != window.window_handle().window_id() {
        return None;
    }
    let button = match line.offers.clone() {
        Offers::Nothing => None,
        Offers::Undo => {
            let button = Button::new("undo", "Undo").icon(Icon::Undo).hint(shortcut("Ctrl+Z"));
            Some(button.on_click(|_, _, cx| undo(cx)))
        }
        Offers::Open(open) => Some(Button::new("open", "Open").on_click(move |_, _, cx| {
            cx.default_global::<Done>().line = None;
            open(cx);
        })),
    };
    let clear = cx.try_global::<Clear>().and_then(|clear| clear.0.get(&line.window)).copied().unwrap_or(px(28.));
    Some(passing(("undo-line", line.id), line.words.clone(), button, clear + px(12.), cx))
}
