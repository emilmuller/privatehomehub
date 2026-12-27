//! Shows people the browser of the AI while it uses it.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use futures::Stream;
use hub_browser::{Browsers, Progress, Sight, View};
use hub_protocol::ai::browser::{BrowserNews, SignInState, pack_news, pack_picture};
use tokio::sync::broadcast::{Receiver, error::RecvError};
use uuid::Uuid;

/// A page at rest sends nothing. Something comes at least this often anyway, so that nobody on the way hangs up.
const QUIET: Duration = Duration::from_secs(15);
/// How often to look whether another page is in front now.
const LOOK: Duration = Duration::from_millis(500);

enum Heard {
    New(Sight),
    /// Nothing for a while.
    Nothing,
    End,
}

struct Watching {
    browsers: Browsers,
    /// What the page is open for, such as a conversation.
    id: Uuid,
    view: View,
    sights: Receiver<Sight>,
    /// Came while an older picture was left out.
    waits: Option<Sight>,
    told: Instant,
}

/// Everything that there is to see from now on, packed as [`Glimpse`](hub_protocol::ai::browser::Glimpse)s. It ends when
/// another page is in front, and whoever asks again gets to see that one.
pub fn watch(browsers: Browsers, id: Uuid, view: View) -> impl Stream<Item = Vec<u8>> + Send + use<> {
    let sights = view.sights();
    let films = view.clone();
    // Films until nobody looks any more.
    tokio::spawn(async move { films.film().await });
    let watching = Watching { browsers, id, view, sights, waits: None, told: Instant::now() };
    futures::stream::unfold(Some(watching), |watching| async move {
        let mut watching = watching?;
        let packed = match watching.next().await {
            Heard::End => return Some((pack_news(&BrowserNews::Gone), None)),
            Heard::Nothing => pack_news(&BrowserNews::Unknown),
            Heard::New(Sight::Frame(picture)) => pack_picture(&watching.newest(picture)),
            Heard::New(sight) => pack(sight),
        };
        watching.told = Instant::now();
        Some((packed, Some(watching)))
    })
}

impl Watching {
    async fn next(&mut self) -> Heard {
        if let Some(sight) = self.waits.take() {
            return Heard::New(sight);
        }
        loop {
            match tokio::time::timeout(LOOK, self.sights.recv()).await {
                Ok(Ok(sight)) => return Heard::New(sight),
                Ok(Err(RecvError::Closed)) => return Heard::End,
                Ok(Err(RecvError::Lagged(_))) => {}
                Err(_) if !self.is_in_front().await => return Heard::End,
                Err(_) if self.told.elapsed() > QUIET => return Heard::Nothing,
                Err(_) => {}
            }
        }
    }

    async fn is_in_front(&self) -> bool {
        self.browsers.view(self.id).await.is_some_and(|view| view.is_same(&self.view))
    }

    /// Whoever has a slow connection sees fewer pictures, and not old ones.
    fn newest(&mut self, mut picture: Arc<Vec<u8>>) -> Arc<Vec<u8>> {
        while let (None, Ok(sight)) = (&self.waits, self.sights.try_recv()) {
            match sight {
                Sight::Frame(newer) => picture = newer,
                other => self.waits = Some(other),
            }
        }
        picture
    }
}

fn pack(sight: Sight) -> Vec<u8> {
    let news = match sight {
        Sight::Frame(picture) => return pack_picture(&picture),
        Sight::Size(size) => BrowserNews::Size { width: size.width, height: size.height },
        Sight::Page { address, title } => BrowserNews::Page { address, title },
        Sight::Pointer((x, y)) => BrowserNews::Pointer { x, y },
        Sight::SignIn(progress) => BrowserNews::SignIn {
            is: match progress {
                Progress::ByHand => SignInState::ByHand,
                Progress::Goes => SignInState::Goes,
                Progress::Theirs => SignInState::Theirs,
                Progress::Waits => SignInState::Waits,
                Progress::Done => SignInState::Done,
            },
        },
        Sight::Passkey(ask) => BrowserNews::Passkey { ask },
        Sight::Gone => BrowserNews::Gone,
    };
    pack_news(&news)
}
