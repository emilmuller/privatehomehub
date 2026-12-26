//! What goes on for a long time while people do other things, such as bringing a whole library of photos home. Home
//! shows it as one small ring, only for as long as there is something.

use std::{rc::Rc, time::Duration};

use gpui_kit::{App, Context, Global, SharedString};
use hub_tasks::Instant;

use crate::{About, Nudge, Says, nudge};

/// Whoever waits less than this is still there and sees that it is done.
const LONG: Duration = Duration::from_secs(3 * 60);

#[derive(Clone)]
pub struct Doing {
    /// Another one with the same id takes its place.
    pub id: &'static str,
    /// Such as `Bringing things along`.
    pub name: SharedString,
    /// How far it is, in words.
    pub words: SharedString,
    /// The same as a part of 1, if anybody knows.
    pub share: Option<f32>,
    /// The [`Section::id`](crate::Section::id) of where it happens.
    pub place: &'static str,
    /// Shows more about it.
    pub open: Rc<dyn Fn(&mut App)>,
}

#[derive(Default)]
struct All(Vec<(Doing, Instant)>);

impl Global for All {}

/// Everything that goes on, the oldest first.
pub fn all_doing(cx: &App) -> Vec<Doing> {
    cx.try_global::<All>().map(|all| all.0.iter().map(|(doing, _)| doing.clone()).collect()).unwrap_or_default()
}

/// Draws a view again whenever something begins, moves or ends.
pub fn on_doing<T: 'static>(cx: &mut Context<T>) {
    cx.observe_global::<All>(|_, cx| cx.notify()).detach();
}

/// The same for something that is not a view.
pub(crate) fn when_doing(then: fn(&mut App), cx: &mut App) {
    cx.observe_global::<All>(then).detach();
}

/// Less than this cannot be seen.
const STEP: f32 = 0.002;

/// Says that something goes on, or how far it is now. It can be called as often as you like.
pub fn now_doing(doing: Doing, cx: &mut App) {
    let looks_the_same = |other: &Doing| {
        let shares = (other.share.unwrap_or(-1.), doing.share.unwrap_or(-1.));
        other.id == doing.id && other.words == doing.words && (shares.0 - shares.1).abs() < STEP
    };
    if cx.try_global::<All>().is_some_and(|all| all.0.iter().any(|(other, _)| looks_the_same(other))) {
        return;
    }
    let all = &mut cx.default_global::<All>().0;
    match all.iter_mut().find(|(other, _)| other.id == doing.id) {
        Some((other, _)) => *other = doing,
        None => all.push((doing, Instant::now())),
    }
}

/// It has ended. `result` is for whoever has gone on to something else in the meantime: a title and a few words. Somebody
/// who looks at the app, or who only waited for a moment, is not bothered with it.
pub fn done_doing(id: &'static str, result: Option<(SharedString, SharedString)>, cx: &mut App) {
    if !all_doing(cx).iter().any(|doing| doing.id == id) {
        return;
    }
    let all = &mut cx.default_global::<All>().0;
    let Some(at) = all.iter().position(|(doing, _)| doing.id == id) else { return };
    let (doing, since) = all.remove(at);
    if let Some((title, words)) = result
        && since.elapsed() >= LONG
        && cx.active_window().is_none()
    {
        let says = Says::openly(title, words);
        nudge(Nudge { id: id.into(), about: About::App, says, open: doing.open, or: None, thing: None }, cx);
    }
}

pub(crate) fn forget(cx: &mut App) {
    if !all_doing(cx).is_empty() {
        cx.set_global(All::default());
    }
}
