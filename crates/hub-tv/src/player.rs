//! One TV or speaker that the hub stays connected with.

use std::{sync::Arc, time::Duration};

use tokio::{
    sync::{mpsc, oneshot, watch},
    time::{Instant, timeout_at},
};

use crate::{
    Ear, Found, Order, Problem, Result, Says, Secret, State, Way, android, cast, http::Lasts, lg::Lg, refused, renderer,
    samsung::Samsung, sonos, tv,
};

/// Presses of a button that wait for each other. Whoever holds one down gets ahead of the device otherwise.
const MOST_WAITING: usize = 16;
/// The times between two tries with a device that is gone. It usually says by itself when it's back.
const FIRST: Duration = Duration::from_secs(2);
const LONGEST: Duration = Duration::from_secs(60);

/// Who wants to know how it went.
pub(crate) struct Done(oneshot::Sender<Result<()>>);

impl Done {
    pub fn is(self, done: Result<()>) {
        let _ = self.0.send(done);
    }
}

/// The side of a device that the ways to it see.
pub(crate) struct Link {
    pub ear: Arc<Ear>,
    pub secret: Option<Secret>,
    orders: mpsc::Receiver<(Order, Done)>,
    says: mpsc::UnboundedSender<Says>,
    last: Option<State>,
}

impl Link {
    /// The next order, or none if nobody needs the device any more.
    pub async fn next(&mut self) -> Option<(Order, Done)> {
        self.orders.recv().await
    }

    /// The device is like this now.
    pub fn say(&mut self, state: State) {
        if self.last.as_ref() != Some(&state) {
            self.last = Some(state.clone());
            let _ = self.says.send(Says::State(state));
        }
    }

    /// Somebody has allowed this home, or not any more.
    pub fn keep(&mut self, secret: Option<Secret>) {
        if self.secret != secret {
            self.secret.clone_from(&secret);
            let _ = self.says.send(Says::Secret(secret));
        }
    }

    fn gone(&mut self, problem: &Problem) {
        if self.last.take().is_some() {
            let _ = self.says.send(Says::Gone(problem.to_string()));
        }
    }
}

/// Stays connected with a device for as long as it exists.
#[derive(Debug)]
pub struct Player {
    orders: mpsc::Sender<(Order, Done)>,
    at: watch::Sender<Found>,
    _lives: Lasts,
}

impl Player {
    /// `secret` is what the device gave when somebody allowed this home. What it says comes out of the other end.
    pub fn new(found: Found, secret: Option<Secret>, ear: Arc<Ear>) -> (Self, mpsc::UnboundedReceiver<Says>) {
        let (orders, asked) = mpsc::channel(MOST_WAITING);
        let (says, heard) = mpsc::unbounded_channel();
        let (at, found) = watch::channel(found);
        let link = Link { ear, secret, orders: asked, says, last: None };
        let lives = Lasts(tokio::spawn(live(found, link)).abort_handle());
        (Self { orders, at, _lives: lives }, heard)
    }

    /// Has it do something. Returns when it has said that it does it.
    pub fn order(&self, order: Order) -> impl Future<Output = Result<(), Problem>> + Send + 'static + use<> {
        let (done, did) = oneshot::channel();
        // Right now, so that several come in the order in which somebody wanted them.
        let sent = self.orders.try_send((order, Done(done)));
        async move {
            match sent {
                Ok(()) => did.await.unwrap_or(Err(Problem::Lost)),
                Err(mpsc::error::TrySendError::Full(_)) => refused("It's still busy with what it was told before"),
                Err(mpsc::error::TrySendError::Closed(_)) => Err(Problem::Lost),
            }
        }
    }

    /// It has just said that it's there, perhaps at another address.
    pub fn is_at(&self, found: Found) {
        self.at.send_replace(found);
    }

    pub fn found(&self) -> Found {
        self.at.borrow().clone()
    }
}

async fn live(mut at: watch::Receiver<Found>, mut link: Link) {
    let mut wait = FIRST;
    loop {
        let found = at.borrow_and_update().clone();
        let begun = Instant::now();
        let ended = match found.way {
            Way::Samsung => tv::live::<Samsung>(&mut at, &mut link).await,
            Way::Lg => tv::live::<Lg>(&mut at, &mut link).await,
            Way::Android => android::live(&mut at, &mut link).await,
            Way::Cast => cast::live(&found, &mut link).await,
            Way::Sonos => sonos::live(&found, &mut link).await,
            Way::Renderer => renderer::live(&found, &mut link).await,
            Way::Other => refused("This version of the hub can't connect with it"),
        };
        let Err(problem) = ended else { return };
        tracing::debug!(name = found.name, %problem, "A player is gone");
        link.gone(&problem);
        wait = if begun.elapsed() > LONGEST { FIRST } else { (wait * 2).min(LONGEST) };
        let until = Instant::now() + wait;
        loop {
            tokio::select! {
                order = timeout_at(until, link.next()) => match order {
                    // Somebody wants something, so it's worth a try right away. The next one may find it there.
                    Ok(Some((_, done))) => done.is(Err(Problem::Silent)),
                    Ok(None) => return,
                    Err(_) => break,
                },
                seen = at.changed() => match seen {
                    Ok(()) => break,
                    Err(_) => return,
                }
            }
        }
    }
}
