//! Tells the chats where this device is, for as long as somebody shares that.

use std::time::Duration;

use futures::{Stream, stream};
use hub_messenger::Position;
use jiff::Timestamp;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::Chats;

/// After this it asks the system again where it is, when it did not say.
const LOOK_AGAIN: Duration = Duration::from_secs(5);

/// `follow` begins to ask the system where this device is. That only happens while somebody shares it from here, and it
/// ends when nobody listens to it any more. This says why the system doesn't know it, or `None` when it does again.
pub fn say_where<P: Clone + PartialEq + Send + 'static>(
    chats: Chats,
    follow: impl Fn() -> UnboundedReceiver<Result<Position, P>> + Send + 'static,
) -> impl Stream<Item = Option<P>> + Send + 'static {
    let looking: Option<UnboundedReceiver<Result<Position, P>>> = None;
    let start = (chats.view(), chats, follow, looking, None);
    stream::unfold(start, async |(mut view, chats, follow, mut looking, before)| {
        loop {
            let now = Timestamp::now();
            let ends: Vec<Option<Timestamp>> = {
                let view = view.borrow_and_update();
                let from_here = view.sharing(now).filter(|(_, _, sharing)| sharing.is_from_here);
                from_here.map(|(_, _, sharing)| sharing.until).collect()
            };
            if ends.is_empty() {
                looking = None;
                if before.is_some() {
                    return Some((None, (view, chats, follow, looking, None)));
                }
                view.changed().await.ok()?;
                continue;
            }
            let found = looking.get_or_insert_with(&follow);
            let end = ends.into_iter().flatten().min();
            let rest = end.map_or(Duration::MAX, |end| end.duration_since(now).unsigned_abs());
            let problem = tokio::select! {
                changed = view.changed() => {
                    changed.ok()?;
                    continue;
                }
                () = tokio::time::sleep(rest) => continue,
                place = found.recv() => match place {
                    Some(Ok(position)) => {
                        chats.be_at(position);
                        None
                    }
                    Some(Err(problem)) => Some(problem),
                    // It gave up, and has said why. Somebody may allow it in the meantime.
                    None => {
                        looking = None;
                        tokio::time::sleep(LOOK_AGAIN).await;
                        continue;
                    }
                },
            };
            if problem != before {
                return Some((problem.clone(), (view, chats, follow, looking, problem)));
            }
        }
    })
}
