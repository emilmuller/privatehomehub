//! Apps that wait to be let in, and those that were a moment ago. Only in memory: it is over within minutes.

use std::{collections::HashMap, net::IpAddr};

use hub_crypto::secret::{new_code, new_secret, tidy_password};
use hub_protocol::apps::Allowed;
use hub_web::visitors::{Visit, Visitors};
use jiff::{SignedDuration, Timestamp};
use parking_lot::Mutex;
use uuid::Uuid;

/// Enough to find the phone, unlock it and type a code.
const PATIENCE: SignedDuration = SignedDuration::from_mins(10);
/// The app exchanges its authorization code right away.
const EXCHANGE: SignedDuration = SignedDuration::from_mins(1);
/// Anybody who reaches the hub can ask, so there is an end to it.
const MOST: usize = 1_000;
/// Somebody may try again a few times, and others at home are in the same place.
const MOST_FROM_ONE_PLACE: usize = 20;

/// What an app asked for, checked.
#[derive(Clone)]
pub struct Wish {
    pub client_id: String,
    pub name: String,
    pub website: String,
    pub redirect_uri: String,
    pub state: Option<String>,
    /// SHA-256 of a secret that only the app knows, so that a stolen authorization code is useless.
    pub challenge: String,
    pub wants: Allowed,
    /// Our address as the app knows it.
    pub issuer: String,
}

pub struct Waiting {
    pub wish: Wish,
    pub expires_at: Timestamp,
    /// The code as people type it, without dashes.
    code: String,
    /// Where the page goes next, once somebody has answered.
    goes_on: Option<String>,
    _visit: Visit,
}

/// Somebody said yes. The app gets its tokens for this.
pub struct Granted {
    pub client_id: String,
    pub name: String,
    pub redirect_uri: String,
    pub challenge: String,
    pub user_id: Uuid,
    pub allowed: Allowed,
    expires_at: Timestamp,
}

pub struct Requests {
    visitors: Visitors,
    /// By a secret that only the page knows.
    waiting: Mutex<HashMap<String, Waiting>>,
    /// By authorization code.
    granted: Mutex<HashMap<String, Granted>>,
}

impl Default for Requests {
    fn default() -> Self {
        let visitors = Visitors::new(MOST, MOST_FROM_ONE_PLACE);
        Self { visitors, waiting: Mutex::default(), granted: Mutex::default() }
    }
}

impl Requests {
    /// Returns the secret of the page and the code to show. Empty if too many are waiting already.
    pub fn add(&self, wish: Wish, place: IpAddr) -> Option<(String, String)> {
        let now = Timestamp::now();
        let mut waiting = self.waiting.lock();
        waiting.retain(|_, one| one.expires_at > now);
        let visit = self.visitors.enter(place)?;
        let (page, code) = (new_secret(), new_code());
        let one =
            Waiting { wish, expires_at: now + PATIENCE, code: tidy_password(&code), goes_on: None, _visit: visit };
        waiting.insert(page.clone(), one);
        Some((page, code))
    }

    /// What is waiting behind a code that somebody typed.
    pub fn look<T>(&self, code: &str, read: impl FnOnce(&Waiting) -> T) -> Option<T> {
        let (code, now) = (tidy_password(code), Timestamp::now());
        let waiting = self.waiting.lock();
        waiting.values().find(|one| one.code == code && one.goes_on.is_none() && one.expires_at > now).map(read)
    }

    /// Notes the answer, which works once. `goes_on` turns the authorization code, if any, into the next address.
    pub fn answer(
        &self,
        code: &str,
        user_id: Uuid,
        allowed: Option<Allowed>,
        goes_on: impl FnOnce(&Wish, Option<&str>) -> String,
    ) -> bool {
        let (code, now) = (tidy_password(code), Timestamp::now());
        let mut waiting = self.waiting.lock();
        let found = waiting.values_mut().find(|one| one.code == code && one.goes_on.is_none() && one.expires_at > now);
        let Some(one) = found else { return false };
        let authorization_code = allowed.map(|allowed| {
            let granted = Granted {
                client_id: one.wish.client_id.clone(),
                name: one.wish.name.clone(),
                redirect_uri: one.wish.redirect_uri.clone(),
                challenge: one.wish.challenge.clone(),
                user_id,
                allowed,
                expires_at: now + EXCHANGE,
            };
            let secret = new_secret();
            let mut list = self.granted.lock();
            list.retain(|_, granted| granted.expires_at > now);
            list.insert(secret.clone(), granted);
            secret
        });
        one.goes_on = Some(goes_on(&one.wish, authorization_code.as_deref()));
        true
    }

    /// For the page: nothing if it waited too long, otherwise where to go if there is an answer.
    pub fn progress(&self, page: &str) -> Option<Option<String>> {
        let waiting = self.waiting.lock();
        waiting.get(page).filter(|one| one.expires_at > Timestamp::now()).map(|one| one.goes_on.clone())
    }

    /// Takes the permission behind an authorization code. It works once, even if the rest of the request is wrong.
    pub fn redeem(&self, authorization_code: &str) -> Option<Granted> {
        self.granted.lock().remove(authorization_code).filter(|granted| granted.expires_at > Timestamp::now())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_keeps_the_apps_of_others_out() {
        let requests = Requests::default();
        let wish = || Wish {
            client_id: "https://app.example/client.json".into(),
            name: "App".into(),
            website: "app.example".into(),
            redirect_uri: "https://app.example/back".into(),
            state: None,
            challenge: String::new(),
            wants: Allowed::default(),
            issuer: "https://hub.example.com".into(),
        };
        let asks = |last: u8| requests.add(wish(), [203, 0, 113, last].into());
        assert_eq!((0..50).filter_map(|_| asks(1)).count(), MOST_FROM_ONE_PLACE);
        let (_, code) = asks(2).unwrap();
        assert!(requests.look(&code, |_| ()).is_some());
        // There is room again when they are over.
        requests.waiting.lock().values_mut().for_each(|one| one.expires_at = Timestamp::now());
        assert!(asks(1).is_some());
        assert_eq!(requests.waiting.lock().len(), 1);
    }
}
