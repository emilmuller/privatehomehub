//! People who are not signed in and keep a connection open, or something of theirs waiting here. Anybody on the internet can
//! do that, so there is an end to it, and nobody takes the room of all the others.

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv6Addr, SocketAddr},
    sync::Arc,
};

use axum::http::HeaderMap;
use parking_lot::Mutex;

/// Where somebody is, as far as it tells who tries again and again. Something that leads here from the internet runs on
/// this computer or on another device at home, and adds whom it speaks for at the end. What comes before that is what they
/// say themselves. Whoever is in front of this takes the header away from everybody else at home.
pub fn place(from: SocketAddr, headers: &HeaderMap) -> IpAddr {
    let forwarded = || {
        let last = headers.get_all("x-forwarded-for").iter().next_back()?.to_str().ok()?;
        last.rsplit(',').next()?.trim().parse().ok()
    };
    let is_near = match from.ip().to_canonical() {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local(),
    };
    let place = if is_near { forwarded().unwrap_or(from.ip()) } else { from.ip() };
    match place.to_canonical() {
        // Everybody has at least so many of these addresses.
        IpAddr::V6(ip) => Ipv6Addr::from_bits(ip.to_bits() & !u128::from(u64::MAX)).into(),
        ip => ip,
    }
}

/// How many of them there are. Cheap to clone.
#[derive(Clone)]
pub struct Visitors(Arc<Inner>);

struct Inner {
    most: usize,
    most_from_one_place: usize,
    there: Mutex<HashMap<IpAddr, usize>>,
}

/// Somebody is there for as long as this exists.
pub struct Visit(Visitors, IpAddr);

impl Visitors {
    pub fn new(most: usize, most_from_one_place: usize) -> Self {
        Self(Arc::new(Inner { most, most_from_one_place, there: Mutex::default() }))
    }

    /// Returns nothing if there are too many already.
    pub fn enter(&self, place: IpAddr) -> Option<Visit> {
        let mut all = self.0.there.lock();
        if all.values().sum::<usize>() >= self.0.most {
            return None;
        }
        let there = all.entry(place).or_default();
        if *there >= self.0.most_from_one_place {
            return None;
        }
        *there += 1;
        Some(Visit(self.clone(), place))
    }
}

impl Drop for Visit {
    fn drop(&mut self) {
        let mut all = self.0.0.there.lock();
        if let Some(there) = all.get_mut(&self.1) {
            *there -= 1;
            if *there == 0 {
                all.remove(&self.1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderName;

    use super::*;

    #[test]
    fn somebody_is_where_the_last_one_on_the_way_says() {
        let here = "127.0.0.1:99".parse().unwrap();
        let of = |said: &str| {
            let headers = HeaderMap::from_iter([(HeaderName::from_static("x-forwarded-for"), said.parse().unwrap())]);
            place(here, &headers).to_string()
        };
        assert_eq!(of("203.0.113.9"), "203.0.113.9");
        assert_eq!(of("10.0.0.1, 203.0.113.9"), "203.0.113.9");
        assert_eq!(of("2001:db8:1:2:3:4:5:6"), "2001:db8:1:2::");
        assert_eq!(of("nonsense"), "127.0.0.1");
        assert_eq!(place("203.0.113.9:99".parse().unwrap(), &HeaderMap::new()).to_string(), "203.0.113.9");
        let said = HeaderMap::from_iter([(HeaderName::from_static("x-forwarded-for"), "10.9.9.9".parse().unwrap())]);
        assert_eq!(place("203.0.113.9:99".parse().unwrap(), &said).to_string(), "203.0.113.9");
    }

    #[test]
    fn nobody_takes_all_the_room() {
        let visitors = Visitors::new(64, 8);
        let place = |last: u8| IpAddr::from([203, 0, 113, last]);
        let one: Vec<_> = (0..20).filter_map(|_| visitors.enter(place(1))).collect();
        assert_eq!(one.len(), 8);
        let others: Vec<_> = (2..200).filter_map(|last| visitors.enter(place(last))).collect();
        assert_eq!(one.len() + others.len(), 64);
        drop((one, others));
        assert!(visitors.0.there.lock().is_empty());
    }
}
