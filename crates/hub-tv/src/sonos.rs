//! Speakers of Sonos. Several of them can play the same together. One in the group leads then, and only it can be told to
//! play or stop, while each has a volume of its own.

use roxmltree::Document;
use url::Url;

use crate::{
    Can, Found, Order, Plays, Problem, Result, State,
    player::Link,
    refused,
    renderer::Transport,
    strange,
    upnp::{Description, Item, News, Service, Values, mute, set_volume, volume},
};

/// The list that people make in the app of Sonos.
const FAVORITES: &str = "FV:2";
const TV: &str = "TV";
/// Models that are connected with a TV.
const AT_A_TV: [&str; 6] = ["arc", "beam", "ray", "playbar", "playbase", "amp"];

/// A station, playlist or album that somebody has chosen.
#[derive(Debug, Clone, PartialEq)]
struct Favorite {
    name: String,
    address: String,
    about: String,
}

struct Speaker {
    id: String,
    description: Description,
    sound: Service,
    favorites: Vec<Favorite>,
    has_tv: bool,
}

/// Who plays together with a speaker.
#[derive(Debug, Clone, Default, PartialEq)]
struct Group {
    /// The one that leads, if that's another one.
    leads: Option<String>,
    with: Vec<String>,
}

pub(crate) async fn live(found: &Found, link: &mut Link) -> Result<()> {
    let address = found.description.as_deref().ok_or_else(|| strange("It doesn't describe itself"))?;
    let description = Description::get(address).await?;
    let sound = description.service("RenderingControl").cloned().ok_or_else(|| strange("It has no volume"))?;
    let model = description.model.to_lowercase();
    let mut speaker = Speaker {
        id: description.id.clone(),
        has_tv: AT_A_TV.iter().any(|name| model.split_whitespace().any(|word| word == *name)),
        favorites: Vec::new(),
        sound,
        description,
    };
    let names = ["RenderingControl", "AVTransport", "ZoneGroupTopology", "ContentDirectory"];
    let services: Vec<&Service> = names.iter().filter_map(|name| speaker.description.service(name)).collect();
    let news = News::of(&link.ear, &services);
    drop(services);
    loop {
        speaker.favorites = speaker.read_favorites().await;
        let (group, state) = speaker.look().await?;
        link.say(state);
        tokio::select! {
            () = news.wait() => {}
            asked = link.next() => {
                let Some((order, done)) = asked else { return Ok(()) };
                let did = speaker.carry_out(&group, order).await;
                let is_gone = matches!(did, Err(Problem::Silent | Problem::Lost));
                done.is(did);
                if is_gone {
                    return Err(Problem::Silent);
                }
            }
        }
    }
}

impl Speaker {
    fn service(&self, name: &str) -> Result<&Service> {
        self.description.service(name).ok_or_else(|| strange(format!("{name} is missing")))
    }

    /// What plays, of this speaker or of the one that leads.
    fn transport(&self, group: &Group) -> Result<Transport> {
        let own = self.service("AVTransport")?;
        let Some(leads) = &group.leads else { return Ok(Transport(own.clone())) };
        let place = Url::parse(leads).map_err(strange)?;
        let there = |path: &str| {
            let path = Url::parse(path).map(|url| url.path().to_owned()).unwrap_or_default();
            place.join(&path).map(String::from).map_err(strange)
        };
        Ok(Transport(Service { kind: own.kind.clone(), control: there(&own.control)?, events: there(&own.events)? }))
    }

    async fn look(&self) -> Result<(Group, State)> {
        let topology = self.service("ZoneGroupTopology")?.call("GetZoneGroupState", &[]).await?;
        let group = group(topology.get("ZoneGroupState").map_or("", String::as_str), &self.id);
        let (volume, is_muted) = volume(&self.sound).await?;
        let mut state = State { volume, is_muted, with: group.with.clone(), ..State::default() };
        state.can = vec![Can::Volume, Can::Mute, Can::Show];
        let transport = self.transport(&group)?;
        let position = transport.playing(&mut state).await?;
        self.on_air(&transport, &position, &mut state).await;
        // While nothing is playing, there may still be something to go on with.
        let can = transport.0.say("GetCurrentTransportActions", &[]).await.unwrap_or_default();
        let can = can.get("Actions").map_or("", String::as_str);
        let can = |action: &str| can.split(',').any(|one| one.trim() == action);
        if can("Play") {
            state.can.push(Can::Play);
        }
        if state.plays == Plays::Playing && (can("Pause") || can("Stop")) {
            state.can.push(Can::Pause);
        }
        let others = [("Next", Can::Next), ("Previous", Can::Previous)];
        state.can.extend(others.iter().filter(|(action, _)| can(action)).map(|(_, can)| *can));
        state.sources = self.favorites.iter().map(|one| one.name.clone()).collect();
        if self.has_tv {
            state.sources.insert(0, TV.into());
        }
        if !state.sources.is_empty() {
            state.can.push(Can::Source);
        }
        Ok((group, state))
    }

    /// Radio says something else than music from an album.
    async fn on_air(&self, transport: &Transport, position: &Values, state: &mut State) {
        let text = |name: &str| position.get(name).map_or("", String::as_str);
        let address = text("TrackURI");
        if address.starts_with("x-sonos-htastream:") {
            (state.title, state.source) = (None, Some(TV.into()));
            return;
        }
        if address.starts_with("x-rincon-stream:") {
            (state.title, state.source) = (None, Some("Line-in".into()));
            return;
        }
        // Music has a length.
        if state.plays == Plays::Nothing || !["", "0:00:00", "NOT_IMPLEMENTED"].contains(&text("TrackDuration")) {
            return;
        }
        let Ok(media) = transport.0.say("GetMediaInfo", &[]).await else { return };
        let station = Item::read(media.get("CurrentURIMetaData").map_or("", String::as_str)).title;
        let item = Item::read(text("TrackMetaData"));
        let now = item.on_air.as_deref().and_then(song);
        (state.title, state.by) = now.map_or_else(
            // Without a song, a station often only repeats its address here.
            || (station.clone().or(state.title.take()), None),
            |(title, by)| (Some(title), by.or_else(|| station.clone())),
        );
        state.source = station.filter(|station| self.favorites.iter().any(|one| one.name == *station));
    }

    async fn read_favorites(&self) -> Vec<Favorite> {
        let Ok(list) = self.service("ContentDirectory") else { return Vec::new() };
        let what = [
            ("ObjectID", FAVORITES),
            ("BrowseFlag", "BrowseDirectChildren"),
            ("Filter", "*"),
            ("StartingIndex", "0"),
            ("RequestedCount", "100"),
            ("SortCriteria", ""),
        ];
        match list.call("Browse", &what).await {
            Ok(answer) => favorites(answer.get("Result").map_or("", String::as_str)),
            // The last ones are better than none.
            Err(_) => self.favorites.clone(),
        }
    }

    async fn carry_out(&self, group: &Group, order: Order) -> Result<()> {
        let transport = self.transport(group)?;
        match order {
            Order::Volume(volume) => set_volume(&self.sound, volume).await,
            Order::Mute(is_muted) => mute(&self.sound, is_muted).await,
            Order::Play => transport.play().await,
            // A radio station can't wait.
            Order::Pause => match transport.tell("Pause").await {
                Err(Problem::Refused(_)) => transport.tell("Stop").await,
                done => done,
            },
            Order::Stop => transport.tell("Stop").await,
            Order::Next => transport.tell("Next").await,
            Order::Previous => transport.tell("Previous").await,
            Order::Show(medium) => transport.show(&medium).await,
            Order::Source(source) if source == TV && self.has_tv => {
                transport.play_from(&format!("x-sonos-htastream:{}:spdif", self.id), "").await
            }
            Order::Source(source) => {
                let favorite = self.favorites.iter().find(|one| one.name == source);
                let Some(one) = favorite else { return refused(format!("{source} isn't a favorite in Sonos")) };
                self.play_favorite(&transport, group, one).await
            }
            Order::Ask | Order::Code(_) => Ok(()),
            _ => refused("It can't do this"),
        }
    }

    /// An album or a playlist goes into the queue first. A station plays as it is.
    async fn play_favorite(&self, transport: &Transport, group: &Group, one: &Favorite) -> Result<()> {
        if !one.address.starts_with("x-rincon-cpcontainer:") {
            return transport.play_from(&one.address, &one.about).await;
        }
        transport.tell("RemoveAllTracksFromQueue").await?;
        let add = [
            ("EnqueuedURI", &*one.address),
            ("EnqueuedURIMetaData", &*one.about),
            ("DesiredFirstTrackNumberEnqueued", "0"),
            ("EnqueueAsNext", "0"),
        ];
        transport.0.say("AddURIToQueue", &add).await?;
        let leads = match &group.leads {
            Some(place) => Description::get(place).await?.id,
            None => self.id.clone(),
        };
        transport.play_from(&format!("x-rincon-queue:{leads}#0"), "").await
    }
}

/// Finds the group of a speaker. What belongs to a pair or to a TV as its second speaker isn't shown to people.
fn group(xml: &str, id: &str) -> Group {
    let Ok(document) = Document::parse(xml) else { return Group::default() };
    let groups = document.descendants().filter(|node| node.tag_name().name() == "ZoneGroup");
    for group in groups {
        let members: Vec<_> = group.children().filter(|node| node.tag_name().name() == "ZoneGroupMember").collect();
        if members.iter().all(|one| one.attribute("UUID") != Some(id)) {
            continue;
        }
        let leads = group.attribute("Coordinator").filter(|leads| *leads != id);
        let leads = leads.and_then(|leads| members.iter().find(|one| one.attribute("UUID") == Some(leads)));
        let others = members.iter().filter(|one| one.attribute("UUID") != Some(id));
        let seen = others.filter(|one| one.attribute("Invisible") != Some("1"));
        return Group {
            leads: leads.and_then(|one| one.attribute("Location")).map(str::to_owned),
            with: seen.filter_map(|one| one.attribute("ZoneName")).map(str::to_owned).collect(),
        };
    }
    Group::default()
}

/// Whether people see this speaker in the app of Sonos, or only the other one of the pair.
pub(crate) async fn is_seen(description: &Description) -> bool {
    let Some(topology) = description.service("ZoneGroupTopology") else { return false };
    let Ok(answer) = topology.call("GetZoneGroupState", &[]).await else { return true };
    !is_hidden(answer.get("ZoneGroupState").map_or("", String::as_str), &description.id)
}

fn is_hidden(xml: &str, id: &str) -> bool {
    let Ok(document) = Document::parse(xml) else { return false };
    let one = document.descendants().find(|node| node.attribute("UUID") == Some(id));
    one.is_some_and(|one| one.attribute("Invisible") == Some("1") || one.tag_name().name() == "Satellite")
}

/// The song and who plays it, in one of the two ways in which stations say that.
fn song(on_air: &str) -> Option<(String, Option<String>)> {
    if on_air.contains("TYPE=SNG|") {
        let tag = |name: &str| {
            let found = on_air.split('|').find_map(|part| part.strip_prefix(name)?.strip_prefix(' '))?;
            Some(found.trim().to_owned()).filter(|text| !text.is_empty())
        };
        return Some((tag("TITLE")?, tag("ARTIST")));
    }
    let (by, title) = on_air.split_once(" - ")?;
    Some((title.trim().into(), Some(by.trim().into())))
}

fn favorites(xml: &str) -> Vec<Favorite> {
    let Ok(document) = Document::parse(xml) else { return Vec::new() };
    let items = document.descendants().filter(|node| node.tag_name().name() == "item");
    let all = items.filter_map(|item| {
        let text = |name: &str| {
            let found = item.children().find(|node| node.tag_name().name() == name)?;
            found.text().map(str::trim).filter(|text| !text.is_empty()).map(str::to_owned)
        };
        // Some are only a way to a place in the app of Sonos.
        Some(Favorite { name: text("title")?, address: text("res")?, about: text("resMD").unwrap_or_default() })
    });
    let mut all: Vec<Favorite> = all.collect();
    // Each is chosen by its name.
    let mut names = std::collections::BTreeSet::new();
    all.retain(|one| names.insert(one.name.clone()));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = r#"<ZoneGroupState><ZoneGroups>
        <ZoneGroup Coordinator="RINCON_A" ID="1">
          <ZoneGroupMember UUID="RINCON_A" ZoneName="Kitchen" Location="http://192.168.1.5:1400/xml/device_description.xml"/>
          <ZoneGroupMember UUID="RINCON_B" ZoneName="Office" Location="http://192.168.1.6:1400/xml/device_description.xml"/>
          <ZoneGroupMember UUID="RINCON_C" ZoneName="Office" Location="http://192.168.1.7:1400/x.xml" Invisible="1"/>
        </ZoneGroup>
        <ZoneGroup Coordinator="RINCON_D" ID="2"><ZoneGroupMember UUID="RINCON_D" ZoneName="Hall" Location="x"/></ZoneGroup>
        </ZoneGroups></ZoneGroupState>"#;

    #[test]
    fn one_speaker_leads_the_others() {
        let kitchen = group(HOME, "RINCON_A");
        assert_eq!(kitchen, Group { leads: None, with: vec!["Office".into()] });
        let office = group(HOME, "RINCON_B");
        assert_eq!(office.leads.as_deref(), Some("http://192.168.1.5:1400/xml/device_description.xml"));
        assert_eq!(office.with, ["Kitchen"]);
        assert_eq!(group(HOME, "RINCON_D"), Group::default());
        assert!(is_hidden(HOME, "RINCON_C") && !is_hidden(HOME, "RINCON_B"));
    }

    #[test]
    fn stations_say_what_is_on_air() {
        assert_eq!(song("The Example - Morning"), Some(("Morning".into(), Some("The Example".into()))));
        let other = "BR P|TYPE=SNG|TITLE Morning|ARTIST The Example|ALBUM ";
        assert_eq!(song(other), Some(("Morning".into(), Some("The Example".into()))));
        assert_eq!(song("News"), None);
    }

    #[test]
    fn favorites_that_cannot_play_are_left_out() {
        let xml = r#"<DIDL-Lite xmlns:dc="a" xmlns:r="b" xmlns="c">
            <item id="FV:2/1"><dc:title>Radio Example</dc:title><res>x-sonosapi-stream:s1?sid=303</res>
              <r:resMD>&lt;DIDL-Lite/&gt;</r:resMD></item>
            <item id="FV:2/2"><dc:title>A shortcut</dc:title></item></DIDL-Lite>"#;
        let all = favorites(xml);
        assert_eq!(all.len(), 1);
        assert_eq!((&*all[0].name, &*all[0].about), ("Radio Example", "<DIDL-Lite/>"));
    }
}
