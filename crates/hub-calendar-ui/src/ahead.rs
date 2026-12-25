//! Keeps what is on in the coming year on this computer, for when the hub cannot be reached.

use std::time::Duration;

use gpui_kit::{App, Context, Task};
use hub_app::{Account, keep, on_change, online};

use crate::TOPICS;

/// The app has other things to do when somebody has just come in, and many changes in a row are one.
const SOON: Duration = Duration::from_secs(30);
/// The year moves on, also when nobody changes anything.
const LATER: Duration = Duration::from_secs(12 * 60 * 60);

struct Ahead {
    /// Whether the next copy comes soon.
    is_due: bool,
    _copies: Task<()>,
}

pub fn start(cx: &mut App) {
    keep(cx, |cx| {
        on_change(cx, TOPICS, |this: &mut Ahead, cx| {
            if !this.is_due {
                *this = Ahead::copy_soon(cx);
            }
        });
        Ahead::copy_soon(cx)
    });
}

impl Ahead {
    fn copy_soon(cx: &mut Context<Self>) -> Self {
        let copies = cx.spawn(async move |this, cx| {
            let mut wait = SOON;
            loop {
                cx.background_executor().timer(wait).await;
                let copy = this.update(cx, |this, cx| {
                    this.is_due = false;
                    let session = Account::session(cx);
                    online(cx, async move { session.copy_agenda().await })
                });
                let Ok(copy) = copy else { return };
                if let Err(error) = copy.await {
                    tracing::debug!(%error, "the calendar could not be copied");
                }
                wait = LATER;
            }
        });
        Self { is_due: true, _copies: copies }
    }
}
