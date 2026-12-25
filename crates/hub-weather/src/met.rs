//! Asks the services that the weather comes from: the Norwegian Meteorological Institute, which is behind Yr, and NOAA in
//! the United States for the sun. All of them are free, and want to be asked no more often than they have something new.

use std::time::Duration;

use hub_home::{Entry, Journal};
use jiff::{SignedDuration, Timestamp, fmt::rfc2822};
use reqwest::{
    Client, Response, StatusCode,
    header::{EXPIRES, HeaderName, IF_MODIFIED_SINCE, LAST_MODIFIED},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::area::Area;

/// Says what kind of program asks, as the services want to know, and nothing about whose home it is.
const NAME: &str = concat!("home-weather/", env!("CARGO_PKG_VERSION"));

/// Where the services are, without a slash at the end.
#[derive(Debug, Clone)]
pub struct Services {
    pub met: String,
    pub noaa: String,
}

impl Default for Services {
    fn default() -> Self {
        Self { met: "https://api.met.no/weatherapi".into(), noaa: "https://services.swpc.noaa.gov".into() }
    }
}

impl Services {
    /// One that answers for all of them, for trying things out.
    pub fn all_at(address: &str) -> Self {
        let address = address.trim_end_matches('/').to_owned();
        Self { met: address.clone(), noaa: address }
    }
}

pub struct Met {
    http: Client,
    pub services: Services,
    journal: Journal,
}

pub enum Answer<T> {
    New {
        what: T,
        last_modified: Option<String>,
        next: Option<Timestamp>,
    },
    /// Nothing has changed since the last time.
    Same {
        next: Option<Timestamp>,
    },
    /// It does not know this place.
    Nowhere,
    /// It does not want to be asked by us, or not so often.
    Refused(StatusCode),
}

/// Something that one of them said, and when to ask again.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Part<T> {
    #[serde(default = "Option::default")]
    pub value: Option<T>,
    #[serde(default)]
    last_modified: Option<String>,
    #[serde(default)]
    pub next: Timestamp,
}

impl<T> Default for Part<T> {
    fn default() -> Self {
        Self { value: None, last_modified: None, next: Timestamp::default() }
    }
}

/// After one of them did not answer.
const TRY_AGAIN: SignedDuration = SignedDuration::from_mins(5);
/// After one of them said no. Asking again soon would only make that worse.
const REFUSED: SignedDuration = SignedDuration::from_hours(3);
/// They hardly ever learn about another part of the world.
const NOWHERE: SignedDuration = SignedDuration::from_hours(24);

impl<T: PartialEq> Part<T> {
    /// Asks again if it is time to, and no sooner than after `least` once it has an answer. Says whether that is another one
    /// than before.
    pub async fn renew<R: DeserializeOwned>(
        &mut self,
        met: &Met,
        address: String,
        place: Option<Area>,
        least: SignedDuration,
        read: impl FnOnce(R) -> Option<T>,
    ) -> bool {
        let now = Timestamp::now();
        if self.next > now {
            return false;
        }
        let answer = met.ask::<R>(&address, place, self.last_modified.as_deref()).await;
        let later = |next| sensible(next, now, least);
        let problem = match &answer {
            Ok(Answer::Refused(_)) => Some(("The service rejected the request", now + REFUSED)),
            Err(_) => Some(("The service isn't responding", now + TRY_AGAIN)),
            Ok(_) => None,
        };
        met.say(&address, place, problem).await;
        match answer {
            Ok(Answer::New { what, last_modified, next }) => {
                let value = read(what);
                let is_new = value != self.value;
                *self = Self { value, last_modified, next: later(next) };
                return is_new;
            }
            Ok(Answer::Same { next }) => self.next = later(next),
            // What it said before stays until it is over.
            Ok(Answer::Nowhere) => self.next = now + NOWHERE,
            Ok(Answer::Refused(status)) => {
                tracing::warn!(%status, "A weather service rejected the request");
                self.next = now + REFUSED;
            }
            Err(error) => {
                // Without the address, which says where somebody is.
                tracing::warn!(error = %error.without_url(), "A weather service isn't responding");
                self.next = now + TRY_AGAIN;
            }
        }
        false
    }
}

impl Met {
    pub fn new(services: Services, journal: Journal) -> anyhow::Result<Self> {
        let http = Client::builder()
            .user_agent(NAME)
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .build()?;
        Ok(Self { http, services, journal })
    }

    /// Writes down that one of them was asked, and what it learned from that.
    async fn say(&self, address: &str, place: Option<Area>, problem: Option<(&str, Timestamp)>) {
        let is_met = address.starts_with(&self.services.met);
        let service = if is_met { "MET Norway (Yr)" } else { "NOAA" };
        let key = format!("weather:{service}");
        let said = match problem {
            None => Entry::hub(key, "Updated the weather"),
            Some((problem, next)) => Entry::hub(key, "Couldn't update the weather").failed(problem).next(next),
        };
        let what = match place {
            Some(_) => "The location of the forecast, rounded to about 1 km",
            None if is_met => "A request for weather warnings",
            None => "A request for solar activity",
        };
        let said = said.because("Someone viewed the weather in the last 24 hours").sent(service, what);
        self.journal.write(None, said.routine()).await;
    }

    pub async fn ask<T: DeserializeOwned>(
        &self,
        address: &str,
        place: Option<Area>,
        last_modified: Option<&str>,
    ) -> reqwest::Result<Answer<T>> {
        let mut request = self.http.get(address);
        if let Some(area) = place {
            let place = [("lat", format!("{:.2}", area.latitude())), ("lon", format!("{:.2}", area.longitude()))];
            request = request.query(&place);
        }
        if let Some(last) = last_modified {
            request = request.header(IF_MODIFIED_SINCE, last);
        }
        let response = request.send().await?;
        let next = header(&response, EXPIRES).and_then(|text| rfc2822::parse(&text).ok()).map(|at| at.timestamp());
        match response.status() {
            StatusCode::NOT_MODIFIED => return Ok(Answer::Same { next }),
            status @ (StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS) => return Ok(Answer::Refused(status)),
            StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND | StatusCode::UNPROCESSABLE_ENTITY if place.is_some() => {
                return Ok(Answer::Nowhere);
            }
            _ => {}
        }
        let response = response.error_for_status()?;
        let last_modified = header(&response, LAST_MODIFIED);
        Ok(Answer::New { what: response.json().await?, last_modified, next })
    }
}

fn header(response: &Response, name: HeaderName) -> Option<String> {
    Some(response.headers().get(name)?.to_str().ok()?.to_owned())
}

/// How long to wait when a service does not say, or says something odd.
fn sensible(next: Option<Timestamp>, now: Timestamp, least: SignedDuration) -> Timestamp {
    next.unwrap_or(now).clamp(now + least, now + least * 6)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_service_is_never_asked_too_often() {
        let now: Timestamp = "2026-12-23T10:00:00Z".parse().unwrap();
        let minutes = SignedDuration::from_mins;
        let after = |next| (sensible(next, now, minutes(10)).as_second() - now.as_second()) / 60;
        assert_eq!((after(None), after(Some(now))), (10, 10));
        assert_eq!((after(Some(now + minutes(31))), after(Some(now + minutes(600)))), (31, 60));
        // The way it says so.
        assert_eq!(rfc2822::parse("Wed, 23 Dec 2026 10:00:00 GMT").unwrap().timestamp(), now);
    }
}
