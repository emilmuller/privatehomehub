use hub_protocol::{
    day::Day,
    notices::{Notice, NoticeKind, PressNotice, Pressed, TakeBack, WantNotices, WaveOff},
};
use reqwest::Method;

use crate::{Error, Session, calendar::here};

impl Session {
    /// The day of whoever is signed in. `clock_24` says how they write times.
    pub async fn day(&self, clock_24: bool) -> Result<Day, Error> {
        self.get(&format!("{}&clock_24={clock_24}", here("/day"))).await
    }

    /// What the hub noticed for whoever is signed in, the most important first.
    pub async fn notices(&self) -> Result<Vec<Notice>, Error> {
        self.get(&here("/notices")).await
    }

    /// Does what a button on a notice offers.
    pub async fn press_notice(&self, press: &PressNotice) -> Result<Pressed, Error> {
        self.post(&here("/notices/press"), press).await
    }

    /// Takes back what [`press_notice`](Self::press_notice) did.
    pub async fn take_back_press(&self, back: &TakeBack) -> Result<(), Error> {
        self.send(Method::POST, &here("/notices/take-back"), |request| request.json(back)).await.map(drop)
    }

    pub async fn wave_off_notice(&self, id: &str) -> Result<(), Error> {
        let which = WaveOff { id: id.into() };
        self.send(Method::POST, &here("/notices/wave-off"), |request| request.json(&which)).await.map(drop)
    }

    pub async fn bring_back_notice(&self, id: &str) -> Result<(), Error> {
        let which = WaveOff { id: id.into() };
        self.send(Method::POST, &here("/notices/bring-back"), |request| request.json(&which)).await.map(drop)
    }

    /// The sorts of notices that this person has had an opinion about.
    pub async fn notice_kinds(&self) -> Result<Vec<NoticeKind>, Error> {
        self.get("/notices/kinds").await
    }

    pub async fn want_notices(&self, want: &WantNotices) -> Result<(), Error> {
        self.send(Method::PUT, "/notices/kinds", |request| request.json(want)).await.map(drop)
    }
}
