//! Shows people the browser of the AI while it uses it.

use std::time::Duration;

use futures::Stream;
use hub_browser::{Sight, View};
use hub_protocol::ai::browser::{BrowserNews, pack_news, pack_picture};
use tokio::sync::broadcast::{Receiver, error::RecvError};

/// A page at rest sends nothing. Something comes at least this often anyway, so that nobody on the way hangs up.
const QUIET: Duration = Duration::from_secs(15);

enum Heard {
    New(Sight),
    /// Nothing for a while.
    Nothing,
    End,
}

/// Everything that there is to see from now on, packed as [`Glimpse`](hub_protocol::ai::browser::Glimpse)s.
pub fn watch(view: View) -> impl Stream<Item = Vec<u8>> + Send + use<> {
    let sights = view.sights();
    // Films until nobody looks any more.
    tokio::spawn(async move { view.film().await });
    futures::stream::unfold(Some((sights, None)), |state| async move {
        let (mut sights, waits) = state?;
        let heard = match waits {
            Some(sight) => Heard::New(sight),
            None => next(&mut sights).await,
        };
        match heard {
            Heard::End => Some((pack_news(&BrowserNews::Gone), None)),
            Heard::Nothing => Some((pack_news(&BrowserNews::Unknown), Some((sights, None)))),
            Heard::New(Sight::Frame(mut picture)) => {
                // Whoever has a slow connection sees fewer pictures, and not old ones.
                let mut waits = None;
                while let (None, Ok(sight)) = (&waits, sights.try_recv()) {
                    match sight {
                        Sight::Frame(newer) => picture = newer,
                        other => waits = Some(other),
                    }
                }
                Some((pack_picture(&picture), Some((sights, waits))))
            }
            Heard::New(sight) => Some((pack(sight), Some((sights, None)))),
        }
    })
}

async fn next(sights: &mut Receiver<Sight>) -> Heard {
    loop {
        return match tokio::time::timeout(QUIET, sights.recv()).await {
            Ok(Ok(sight)) => Heard::New(sight),
            Ok(Err(RecvError::Closed)) => Heard::End,
            Ok(Err(RecvError::Lagged(_))) => continue,
            Err(_) => Heard::Nothing,
        };
    }
}

fn pack(sight: Sight) -> Vec<u8> {
    let news = match sight {
        Sight::Frame(picture) => return pack_picture(&picture),
        Sight::Size(size) => BrowserNews::Size { width: size.width, height: size.height },
        Sight::Page { address, title } => BrowserNews::Page { address, title },
        Sight::Pointer((x, y)) => BrowserNews::Pointer { x, y },
        Sight::Gone => BrowserNews::Gone,
    };
    pack_news(&news)
}
