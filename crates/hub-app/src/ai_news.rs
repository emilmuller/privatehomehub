use gpui_kit::{Context, EventEmitter};
use hub_client::protocol::ai::AiEvent;

use crate::{Account, follow, keep, run_with};

/// What happens with the assistant. All parts of the app hear it over one line to the hub.
struct AiNews;

impl EventEmitter<AiEvent> for AiNews {}

/// Runs `then` with everything that happens with the assistant, for as long as the view is there. [`AiEvent::Reload`] says
/// that something may have been missed.
pub fn on_ai_news<V: 'static>(cx: &mut Context<V>, mut then: impl FnMut(&mut V, &AiEvent, &mut Context<V>) + 'static) {
    let news = keep(cx, |cx| {
        let mut events = follow(cx, Account::session(cx).ai().events());
        let hears = cx.spawn(async move |this, cx| {
            while let Some(event) = events.recv().await {
                if this.update(cx, |_: &mut AiNews, cx| cx.emit(event)).is_err() {
                    break;
                }
            }
        });
        run_with(hears, cx);
        AiNews
    });
    cx.subscribe(&news, move |this, _, event, cx| then(this, event, cx)).detach();
}
