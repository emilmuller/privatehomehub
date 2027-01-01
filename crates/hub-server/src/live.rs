use std::{convert::Infallible, time::Duration};

use axum::{
    Router,
    extract::State,
    response::sse::{Event, KeepAlive, Sse},
    routing::get,
};
use futures::Stream;
use hub_live::Live;
use hub_protocol::Changed;
use hub_vault::{DEVICES, Vault};
use hub_web::SignedIn;

use crate::app::App;

/// Said when somebody gets, renames, uses or loses a passkey.
pub const PASSKEYS: &str = "passkeys";
/// Said when somebody gets an account, and when the hub gets another name.
pub const ACCOUNTS: &str = "accounts";

/// Apps hang up when they hear nothing for twice as long, so that they notice when the hub is out of reach.
const STILL_HERE: Duration = Duration::from_secs(15);

pub fn router() -> Router<App> {
    Router::new().route("/live", get(changes))
}

/// Everything that changes, for as long as the app listens and its device is signed in.
async fn changes(
    State(live): State<Live>,
    State(vault): State<Vault>,
    me: SignedIn,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let mut listening = live.listen(me.user_id, Some(me.person_id));
    let device = me.device_id;
    let changes = async_stream::stream! {
        // The app does not know what it missed before this.
        yield Changed::EVERYTHING;
        while let Some(changed) = listening.next().await {
            let changed = match changed {
                hub_live::Changed::Everything => Changed::EVERYTHING,
                hub_live::Changed::Topics(topics) => {
                    Changed {
                        topics: Some(topics.iter().map(|topic| topic.to_string()).collect()),
                        measured: topics.measured().iter().map(|topic| topic.to_string()).collect(),
                    }
                }
            };
            // Signing out a device ends what it hears at once.
            if changed.concerns(&[DEVICES]) && !vault.is_signed_in(device).await.unwrap_or(false) {
                break;
            }
            yield changed;
        }
    };
    let events =
        futures::StreamExt::map(changes, |changed| Ok(Event::default().json_data(changed).unwrap_or_default()));
    Sse::new(events).keep_alive(KeepAlive::new().interval(STILL_HERE))
}
