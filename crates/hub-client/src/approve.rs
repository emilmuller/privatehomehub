//! Letting a browser in that shows a code, see [`hub_approval`]. The browser's side is in [`crate::browser`].

use hub_approval::{Allowed, Request};
use hub_protocol::SignedIn;
use hub_reach::{Reach, Relays, public_relays};

use crate::{Error, Session};

impl Session {
    /// Finds the browser that shows this code.
    pub async fn find_browser(&self, code: &str) -> Result<Request, Error> {
        let mut relays = public_relays();
        let own = self.hub().road.place().map(|place| place.relays).unwrap_or_default();
        relays.extend(own.into_iter().filter(|own| !public_relays().contains(own)));
        Ok(Request::find(code, &Reach::Internet { relays: Relays::Own(relays).into(), port: 0 }).await?)
    }

    /// Signs this person in there. The hub ends that by itself soon after the page is closed.
    pub async fn allow_browser(&self, browser: Request) -> Result<(), Error> {
        let signed_in: SignedIn = self.post("/auth/browser", browser.device()).await?;
        let device = signed_in.me.device_id;
        let account_key = self.account_key().as_bytes().to_vec().into();
        let hub = self.hub();
        let told = match hub.road.place() {
            Some(place) => {
                let allowed = Allowed { hub: hub.key(), place, signed_in, account_key };
                browser.allow(&allowed).await.map_err(Error::from)
            }
            None => Err(Error::Unreachable),
        };
        if told.is_err() {
            self.sign_out_device(device).await?;
        }
        told
    }
}
