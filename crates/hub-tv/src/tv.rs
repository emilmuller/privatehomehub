//! What TVs of all brands with a remote control over the network have in common. Somebody has to allow this home on the
//! screen once. When such a TV is off, it doesn't answer, or says that it is off, and a packet wakes it.

use std::time::Duration;

use tokio::{
    sync::watch,
    time::{Instant, sleep, sleep_until},
};

use crate::{
    Can, Found, Order, Problem, Result, State,
    player::{Done, Link},
    refused,
};

pub(crate) const LOOK_EVERY: Duration = Duration::from_secs(10);
/// It doesn't hear right away when it has just been turned on.
const LISTENS_WITHIN: Duration = Duration::from_secs(20);

/// What somebody wanted while the TV was still off, and until when that is worth a try.
pub(crate) type Waiting = (Order, Done, Instant);

/// How one is that somebody has just looked at.
pub(crate) enum Look<T> {
    Off,
    /// On, but it doesn't listen to this home, or not yet.
    Deaf,
    Hears(T),
}

/// A connection with a TV of one brand.
pub(crate) trait Tv: Sized {
    /// Connects if the TV is on and if somebody has allowed it.
    async fn look(found: &Found, link: &mut Link) -> Look<Self>;
    /// Has the TV ask on its screen, and waits for what somebody there says.
    async fn ask(found: &Found, link: &mut Link) -> Result<()>;
    /// Returns when it's on.
    async fn turn_on(found: &Found, link: &mut Link) -> Result<()>;
    /// Goes on until the TV is gone, which is a problem, or until nobody needs it any more. `first` is what it was turned
    /// on for.
    async fn serve(self, link: &mut Link, first: Option<Waiting>) -> Result<()>;
}

/// Goes on for as long as somebody needs the TV.
pub(crate) async fn live<T: Tv>(at: &mut watch::Receiver<Found>, link: &mut Link) -> Result<()> {
    let mut waits: Option<Waiting> = None;
    loop {
        let found = at.borrow_and_update().clone();
        let is_on = match T::look(&found, link).await {
            Look::Hears(tv) => match tv.serve(link, waits.take()).await {
                Ok(()) => return Ok(()),
                Err(problem) => {
                    tracing::debug!(name = found.name, %problem, "The line to a TV has ended");
                    continue;
                }
            },
            Look::Deaf => true,
            Look::Off => false,
        };
        if let Some((_, done, _)) = waits.take_if(|(_, _, until)| !is_on || Instant::now() > *until) {
            done.is(Err(Problem::Silent));
        }
        if waits.is_some() {
            sleep(Duration::from_secs(1)).await;
            continue;
        }
        let needs_permission = link.secret.is_none();
        let can = if is_on { Vec::new() } else { vec![Can::On] };
        link.say(State { is_on: Some(is_on), needs_permission, can, ..State::default() });
        let until = Instant::now() + LOOK_EVERY;
        loop {
            tokio::select! {
                () = sleep_until(until) => break,
                // It has said that it's there again.
                _ = at.changed() => break,
                asked = link.next() => {
                    let Some((order, done)) = asked else { return Ok(()) };
                    match order {
                        Order::On => done.is(T::turn_on(&found, link).await),
                        Order::Off if !is_on => done.is(Ok(())),
                        // Whoever wants to see something wants the TV to be on for that.
                        Order::App(_) | Order::Source(_) | Order::Show(_) if !is_on && !needs_permission => {
                            match T::turn_on(&found, link).await {
                                Ok(()) => waits = Some((order, done, Instant::now() + LISTENS_WITHIN)),
                                Err(problem) => done.is(Err(problem)),
                            }
                        }
                        Order::Ask => done.is(T::ask(&found, link).await),
                        _ if needs_permission && is_on => {
                            done.is(refused("Someone has to allow this on the TV first"));
                            continue;
                        }
                        _ if !is_on => {
                            done.is(refused("The TV is off"));
                            continue;
                        }
                        // It was turned on a moment ago.
                        _ => waits = Some((order, done, Instant::now() + LISTENS_WITHIN)),
                    }
                    break;
                }
            }
        }
    }
}
