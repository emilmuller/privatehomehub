//! Programs that run on this device, as parts of what a program on the hub shows. What they want to do goes the same way
//! as a press on a button.

use std::{cell::RefCell, rc::Rc};

use futures::channel::oneshot;
use gpui_kit::{App, Context, Entity, SharedString, prelude::*};
use hub_client::protocol::screens::{Act, Keep, OnDevice, Touch, USE};
use hub_runner_ui::{Event, Runner};
use hub_sealed::Theme;
use hub_ui::ActiveStyle;

use crate::{
    Live,
    design::scheme,
    live::{ONLY_BY_HAND, Press},
};

type Answer = (bool, Option<String>);

/// Who hears what came of a press, apart from the person. It is gone without a word if they say no to a question.
#[derive(Clone, Default)]
pub(crate) struct Told(Option<Rc<RefCell<Option<oneshot::Sender<Answer>>>>>);

impl Told {
    fn new() -> (Self, oneshot::Receiver<Answer>) {
        let (sender, receiver) = oneshot::channel();
        (Self(Some(Rc::new(RefCell::new(Some(sender))))), receiver)
    }

    pub fn tell(&self, ok: bool, said: Option<&SharedString>) {
        if let Some(sender) = self.0.as_ref().and_then(|told| told.borrow_mut().take()) {
            // The program may be gone by now.
            let _ = sender.send((ok, said.map(ToString::to_string)));
        }
    }
}

/// So many problems are enough to find out what is wrong.
const MOST_PROBLEMS: usize = 5;

impl Live {
    /// The program that runs here, which goes on for as long as it is there.
    pub(crate) fn runner(&mut self, piece: &OnDevice, cx: &mut Context<Self>) -> Entity<Runner> {
        let round = self.round;
        if let Some((runner, seen)) = self.runners.get_mut(&piece.id) {
            *seen = round;
            let runner = runner.clone();
            runner.update(cx, |runner, cx| runner.update(piece, cx));
            return runner;
        }
        let owner = cx.weak_entity();
        let runner = cx.new(|cx| {
            let mut runner = Runner::new(piece.clone(), theme, cx);
            runner.belongs_to(&owner);
            runner
        });
        cx.subscribe(&runner, Self::heard).detach();
        self.runners.insert(piece.id.clone(), (runner.clone(), round));
        runner
    }

    fn heard(&mut self, runner: Entity<Runner>, event: &Event, cx: &mut Context<Self>) {
        match event {
            Event::Began => {
                self.problems.clear();
                cx.notify();
            }
            // What is around it has to make room.
            Event::Grown => cx.notify(),
            Event::Broke(problem) => {
                if self.problems.len() < MOST_PROBLEMS && !self.problems.contains(problem) {
                    self.problems.push(problem.clone());
                    cx.notify();
                }
            }
            Event::Keep(value) => self.keep(&runner, value.clone(), cx),
            Event::Act { number, act, values, by_hand, window } => {
                let number = *number;
                // What is in a file could be on its way to somebody else.
                let has_files = runner.read(cx).has_files() && !matches!(act, Act::Set { .. });
                if !by_hand && (has_files || self.concerns_somebody(act)) {
                    return runner.read(cx).done(number, false, Some(ONLY_BY_HAND.into()));
                }
                let (told, answer) = Told::new();
                let (act, values, is_by_itself) = (act.clone(), values.clone(), !by_hand);
                let label = Some(runner.read(cx).title().into());
                let this = cx.weak_entity();
                // The window may be drawing this at the moment.
                let window = *window;
                cx.defer(move |cx| {
                    let _ = window.update(cx, |_, window, cx| {
                        this.update(cx, |this, cx| {
                            this.press_with(&act, Press { label, undo: None, values, told, is_by_itself }, window, cx);
                        })
                    });
                });
                let runner = runner.downgrade();
                cx.spawn(async move |_, cx| {
                    let (ok, said) = answer.await.unwrap_or((false, Some("Canceled".into())));
                    let _ = runner.update(cx, |runner, _| runner.done(number, ok, said));
                })
                .detach();
            }
        }
    }

    /// Whether it leads somewhere, says something in the name of a person or asks them something. A program can't do that
    /// out of the blue.
    fn concerns_somebody(&self, act: &Act) -> bool {
        match act {
            Act::Run { action, confirm, shares, .. } => {
                action == USE || confirm.is_some() || shares.as_ref().is_some_and(|shares| self.asks(shares))
            }
            Act::Set { .. } => false,
            Act::Form(_)
            | Act::Ask(_)
            | Act::Screen(_)
            | Act::Link(_)
            | Act::LinkOf { .. }
            | Act::Open(_)
            | Act::Copy(_)
            | Act::Share { .. } => true,
        }
    }

    fn keep(&self, runner: &Entity<Runner>, value: String, cx: &mut Context<Self>) {
        let keep = Keep { program: runner.read(cx).id().to_owned(), value };
        let kept = self.send(Touch { keep: Some(keep), ..Touch::default() }, cx);
        cx.spawn(async move |_, _| {
            if let Err(error) = kept.await {
                tracing::warn!(%error, "the hub doesn't keep something for a program");
            }
        })
        .detach();
    }

    /// Forgets programs that are not there any more.
    pub(crate) fn sweep(&mut self) {
        let round = self.round;
        self.runners.retain(|_, (_, seen)| *seen == round);
    }
}

/// How the app looks now, for a program.
fn theme(cx: &App) -> Theme {
    let style = cx.style();
    Theme::new(&scheme(&style), style.metrics.body.size.as_f32(), cx.reduce_motion())
}
