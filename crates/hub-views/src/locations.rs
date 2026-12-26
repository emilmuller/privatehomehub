//! People who share their live location: who does, where they are in words, and for how much longer.

use hub_map::{SURE, Spot};
use hub_messenger::{Address, ChatView, MemberRole, Message, Position, Sharing, View};
use hub_words::{Region, capital};
use jiff::{SignedDuration, Timestamp, ZonedDateTime};
use uuid::Uuid;

use crate::chat::first_name;

/// Somebody who has not been heard of for so long may be somewhere else by now.
const OLD: SignedDuration = SignedDuration::from_mins(3);
/// In metres. Closer than that they are at home.
const AT_HOME: f64 = 70.;
/// In metres a second. Slower than that nobody is on their way.
const ON_THE_WAY: f64 = 2.5;

/// For how long somebody can share it, in minutes. After the last one comes `No time limit`.
pub const STEPS: [i64; 16] = [15, 30, 45, 60, 90, 120, 180, 240, 360, 480, 720, 1440, 2880, 4320, 7200, 10_080];
/// What most people want, one click away.
pub const USUAL: [(&str, usize); 4] = [("15 min", 0), ("1 hour", 3), ("8 hours", 9), ("No time limit", STEPS.len())];

/// Such as `1 hour 30 minutes`.
pub fn length(minutes: i64) -> String {
    let some = |count: i64, one: &str| match count {
        0 => None,
        1 => Some(format!("1 {one}")),
        _ => Some(format!("{count} {one}s")),
    };
    let (days, hours, minutes) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
    let parts = [some(days, "day"), some(hours, "hour"), some(minutes, "minute")];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" ")
}

/// The time something ends, with its day if that is not today.
pub fn end(until: Timestamp, now: &ZonedDateTime, region: &Region) -> String {
    let until = until.to_zoned_datetime(now.time_zone().clone());
    let time = region.time(until.time());
    if until.date() == now.date() { time } else { format!("{} {time}", until.strftime("%A")) }
}

/// How long it still goes on, in few words.
pub fn left(until: Option<Timestamp>, now: &ZonedDateTime, region: &Region) -> String {
    let Some(until) = until else { return "Live".into() };
    let minutes = (until.duration_since(now.timestamp()).as_secs() + 59) / 60;
    match minutes {
        ..=1 => "1 min left".into(),
        2..60 => format!("{minutes} min left"),
        _ => format!("Until {}", end(until, now, region)),
    }
}

/// When the last of these ends. `None` if one of them has no end.
pub fn last_end(shared: &[Sharing]) -> Option<Timestamp> {
    let ends: Option<Vec<Timestamp>> = shared.iter().map(|sharing| sharing.until).collect();
    ends?.into_iter().max()
}

/// One person who shares where they are.
#[derive(Debug, Clone, PartialEq)]
pub struct Sharer {
    pub address: Address,
    pub person: Option<Uuid>,
    pub name: String,
    pub is_me: bool,
    pub position: Option<Position>,
    /// In every chat where they do. The one with the newest position comes first.
    pub sharing: Vec<Sharing>,
}

impl Sharer {
    pub fn new(message: &Message, sharing: &Sharing, position: Option<Position>) -> Self {
        Self {
            address: sharing.from,
            person: message.person,
            name: message.name.clone(),
            is_me: message.is_mine,
            position,
            sharing: vec![sharing.clone()],
        }
    }

    /// Everybody whom whoever looks can see now. They come first themselves. `position` knows where somebody is, by
    /// what they share.
    pub fn all(view: &View, now: Timestamp, position: impl Fn(Uuid) -> Option<Position>) -> Vec<Self> {
        let mut all: Vec<Self> = Vec::new();
        for (_, message, sharing) in view.sharing(now).filter(|(_, _, sharing)| sharing.can_see) {
            let new = Self::new(message, sharing, position(sharing.id));
            let Some(known) = all.iter_mut().find(|known| known.address == new.address) else {
                all.push(new);
                continue;
            };
            if new.position.map(|position| position.at) > known.position.map(|position| position.at) {
                known.position = new.position;
                known.sharing.splice(0..0, new.sharing);
            } else {
                known.sharing.extend(new.sharing);
            }
        }
        all.sort_by_key(|sharer| (!sharer.is_me, sharer.name.to_lowercase()));
        all
    }

    /// What a list and a map call them.
    pub fn called(&self) -> &str {
        if self.is_me { "You" } else { first_name(&self.name) }
    }

    pub fn left(&self, now: &ZonedDateTime, region: &Region) -> String {
        left(last_end(&self.sharing), now, region)
    }

    pub fn spot(&self) -> Option<Spot> {
        self.position.map(|position| Spot { latitude: position.latitude, longitude: position.longitude })
    }

    /// Whether they may be somewhere else by now.
    pub fn is_old(&self, now: Timestamp) -> bool {
        self.position.is_some_and(|position| now.duration_since(position.at).abs() > OLD)
    }

    /// Where they are, the way people say it. `name_of` knows what a place is called, once its part of the map is there.
    /// It also gets how far they may be from there.
    pub fn words(
        &self,
        home: Option<Spot>,
        name_of: impl FnOnce(Spot, f64) -> Option<String>,
        now: &ZonedDateTime,
        region: &Region,
    ) -> String {
        let (Some(position), Some(spot)) = (self.position, self.spot()) else {
            return "Waiting for location…".into();
        };
        // Computers often only know it from the Wi-Fi around them.
        let unsure = position.accuracy.unwrap_or(0.);
        let is_home = home.is_some_and(|home| home.distance(spot) < AT_HOME + unsure.min(100.));
        let place = match is_home {
            true if unsure < SURE => Some("At home".into()),
            true => Some("Near home".into()),
            false => name_of(spot, unsure),
        };
        let within = (unsure >= SURE).then(|| match unsure {
            _ if region.counts_in_miles() => format!("accurate to {}", region.distance(unsure)),
            ..950. => format!("accurate to {:.0} m", (unsure / 100.).ceil() * 100.),
            _ => format!("accurate to {:.0} km", (unsure / 1000.).ceil()),
        });
        let is_old = self.is_old(now.timestamp());
        let more = match position.speed.filter(|speed| *speed > ON_THE_WAY && !is_old) {
            Some(speed) => Some(region.speed(speed)),
            None => is_old.then(|| format!("updated {}", region.ago(position.at, now))),
        };
        let parts: Vec<String> = place.into_iter().chain(within).chain(more).collect();
        // The map still looks up what the place is called.
        if parts.is_empty() { "Live".into() } else { capital(&parts.join(" · ")) }
    }
}

/// The first of those words, for where there is little room.
pub fn in_short(words: &str) -> &str {
    words.split([',', '·']).next().unwrap_or(words).trim()
}

/// Those who came into the chat after somebody began to share. They don't see it until they are let in.
pub fn came_later<'a>(chat: &'a ChatView, sharing: &Sharing) -> Vec<(Address, &'a str)> {
    let people = chat.members.iter().filter(|member| member.role != MemberRole::Ai);
    let people = people.filter(|member| !sharing.seen_by.contains(&member.address));
    people.map(|member| (member.address, first_name(&member.name))).collect()
}

#[cfg(test)]
mod tests {
    use hub_protocol::HubKey;

    use super::*;

    fn now() -> ZonedDateTime {
        "2026-12-23T22:00[Europe/Oslo]".parse().unwrap()
    }

    fn norway() -> Region {
        Region::from_locale("nb-NO")
    }

    #[test]
    fn lengths_are_said_in_whole_words() {
        assert_eq!(
            [15, 60, 90, 480, 1440, 10_080].map(length),
            ["15 minutes", "1 hour", "1 hour 30 minutes", "8 hours", "1 day", "7 days"]
        );
    }

    #[test]
    fn an_end_on_another_day_says_which() {
        let until = |minutes| Some(now().timestamp() + SignedDuration::from_mins(minutes));
        let left = |until| left(until, &now(), &norway());
        assert_eq!(left(None), "Live");
        assert_eq!(left(until(0)), "1 min left");
        assert_eq!(left(until(59)), "59 min left");
        assert_eq!(left(until(60)), "Until 23:00");
        assert_eq!(left(until(180)), "Until Thursday 01:00");
    }

    #[test]
    fn where_somebody_is_takes_few_words() {
        let position = |away: f64, accuracy, speed, minutes| Position {
            latitude: 60. + away,
            longitude: 10.,
            accuracy: Some(accuracy),
            heading: None,
            speed,
            at: now().timestamp() - SignedDuration::from_mins(minutes),
        };
        let words = |position, region: &Region| {
            let sharer = Sharer {
                address: Address { home: HubKey([0; 32]), account: Uuid::nil() },
                person: None,
                name: "Kari Nordmann".into(),
                is_me: false,
                position,
                sharing: vec![],
            };
            let home = Spot { latitude: 60., longitude: 10. };
            sharer.words(Some(home), |_, _| Some("Storgata, Oslo".into()), &now(), region)
        };
        let norway = norway();
        assert_eq!(words(None, &norway), "Waiting for location…");
        assert_eq!(words(Some(position(0., 10., None, 0)), &norway), "At home");
        assert_eq!(words(Some(position(0., 400., None, 0)), &norway), "Near home · accurate to 400 m");
        let on_the_way = position(0.1, 10., Some(20.), 1);
        assert_eq!(words(Some(on_the_way), &norway), "Storgata, Oslo · 72 km/h");
        assert_eq!(words(Some(on_the_way), &Region::from_locale("en-US")), "Storgata, Oslo · 45 mph");
        assert_eq!(words(Some(position(0.1, 10., Some(20.), 9)), &norway), "Storgata, Oslo · updated 9 minutes ago");
        assert_eq!(in_short("Storgata, Oslo · 72 km/h"), "Storgata");
    }
}
