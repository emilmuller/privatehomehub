//! A second look before something goes out to others. The assistant says if it doesn't fit those who are about to see it,
//! such as a note for the family that would go to other homes as well.

use std::{cell::Cell, rc::Rc, time::Duration};

use futures::future::{Either, select};
use gpui_kit::{App, SharedString, Window};
use hub_client::protocol::{
    Audience,
    access::{AboutToShare, AfterDoubt, Better, Doubt, Reach},
};
use hub_ui::Sure;

use crate::{Account, OtherHomes, online_aside, seen_by, words::and};

/// Nobody waits longer than this for something that is most likely fine.
const PATIENCE: Duration = Duration::from_secs(3);

/// How something is shared, once that is clear.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settled {
    pub reach: Reach,
    /// Set if they would rather do this with it, by the id in [`AboutToShare::instead`].
    pub instead: Option<String>,
}

/// Lets the assistant look at what somebody is about to share, and asks them if it doesn't seem right. `go` hears how to
/// share it, which is at once if it fits, or if nobody can tell. If they go back to it, `go` hears nothing.
pub fn before_sharing(
    what: AboutToShare,
    window: &mut Window,
    cx: &mut App,
    go: impl FnOnce(Settled, &mut Window, &mut App) + 'static,
) {
    let as_it_was = Settled { reach: what.reach.clone(), instead: None };
    if what.reach == Reach::at_home(Audience::Private) {
        return go(as_it_was, window, cx);
    }
    let session = Account::session(cx);
    let asked = {
        let what = what.clone();
        online_aside(cx, async move { session.check_sharing(&what).await })
    };
    let from = window.window_handle();
    cx.spawn(async move |cx| {
        let patience = cx.background_executor().timer(PATIENCE);
        let doubt = match select(asked, patience).await {
            Either::Left((Ok(checked), _)) => checked.doubt,
            Either::Left((Err(error), _)) => {
                tracing::debug!(%error, "nobody had a second look at what is shared");
                None
            }
            Either::Right(_) => None,
        };
        let _ = from.update(cx, |_, window, cx| match doubt {
            None => go(as_it_was, window, cx),
            Some(doubt) => ask(what, doubt, window, cx, go),
        });
    })
    .detach();
}

fn ask(
    what: AboutToShare,
    doubt: Doubt,
    window: &mut Window,
    cx: &mut App,
    go: impl FnOnce(Settled, &mut Window, &mut App) + 'static,
) {
    let (title, better) = (question(&what.reach, cx), button(&what, &doubt.better, cx));
    let settled = match doubt.better {
        Better::Reach(reach) => Settled { reach, instead: None },
        Better::Instead { id } => Settled { reach: what.reach.clone(), instead: Some(id) },
    };
    let as_it_was = Settled { reach: what.reach, instead: None };
    let (go, from, id) = (Rc::new(Cell::new(Some(go))), window.window_handle(), doubt.id);
    let answer = move |settled: Settled, chose: AfterDoubt| {
        let go = go.clone();
        move |cx: &mut App| {
            let Some(go) = go.take() else { return };
            let session = Account::session(cx);
            online_aside(cx, async move {
                if let Err(error) = session.answer_doubt(id, chose).await {
                    tracing::debug!(%error, "the assistant did not hear what was right");
                }
            })
            .detach();
            let _ = from.update(cx, |_, window, cx| go(settled.clone(), window, cx));
        }
    };
    let yes = (better, answer(settled, AfterDoubt::Better));
    let no = ("Share anyway", answer(as_it_was, AfterDoubt::AsItWas));
    Sure::either(title, doubt.reason, yes, no, window, cx);
}

/// Names of homes, as long as there are only a few.
fn homes(reach: &Reach, cx: &App) -> Option<String> {
    match reach.homes.len() {
        0 => None,
        1..=2 => and(reach.homes.iter().map(|home| OtherHomes::name(*home, cx))),
        many => Some(format!("{many} other homes")),
    }
}

fn question(reach: &Reach, cx: &App) -> SharedString {
    match (homes(reach, cx), reach.audience) {
        _ if reach.by_link => "Share with anyone who has the link?".into(),
        (Some(homes), _) => format!("Share with {homes}?"),
        (None, Audience::Home) => "Share with everyone at home?".into(),
        (None, audience) => format!("Share with {}?", seen_by(audience, cx)),
    }
    .into()
}

/// What to do instead, on the button.
fn button(what: &AboutToShare, better: &Better, cx: &App) -> SharedString {
    match better {
        Better::Instead { id } => {
            let label = what.instead.iter().find(|instead| instead.id == *id).map(|instead| instead.label.clone());
            label.unwrap_or_else(|| "Change".into())
        }
        Better::Reach(reach) => match (homes(reach, cx), reach.audience) {
            (Some(homes), _) => format!("Share only with {homes}"),
            (None, Audience::Home) => "Share only at home".into(),
            (None, Audience::Private) => "Keep private".into(),
            (None, group) => format!("Share only with {}", seen_by(group, cx)),
        },
    }
    .into()
}
