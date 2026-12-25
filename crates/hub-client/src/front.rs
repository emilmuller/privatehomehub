use hub_protocol::front::{HomeAutomatic, HomeOpened, HomePage, HomeThing, HomeWish};
use reqwest::Method;

use crate::{Error, Session, calendar::here};

impl Session {
    /// What is on Home for whoever is signed in. `clock_24` says how they write times.
    pub async fn home_page(&self, clock_24: bool) -> Result<HomePage, Error> {
        self.get(&format!("{}&clock_24={clock_24}", here("/home/page"))).await
    }

    /// Says what they want of a thing there. Answers with what they wanted before, which undoes it.
    pub async fn want_on_home(&self, wish: &HomeWish) -> Result<HomeWish, Error> {
        Ok(self.send(Method::PUT, "/home/page/wish", |request| request.json(wish)).await?.json().await?)
    }

    /// Whether Home follows what is going on.
    pub async fn set_home_automatic(&self, automatic: bool) -> Result<(), Error> {
        let new = HomeAutomatic { automatic };
        self.send(Method::PUT, &here("/home/page/automatic"), |request| request.json(&new)).await.map(drop)
    }

    /// Tells that they opened something, wherever they did so.
    pub async fn opened_on_home(&self, thing: &HomeThing) -> Result<(), Error> {
        let opened = HomeOpened { thing: thing.clone() };
        self.send(Method::POST, &here("/home/page/opened"), |request| request.json(&opened)).await.map(drop)
    }
}
