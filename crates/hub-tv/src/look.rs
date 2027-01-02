//! Finds TVs and speakers in the network at home. Some say by themselves that they are there (DNS-SD over multicast DNS),
//! others answer when somebody asks around (SSDP), and many do both.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use futures::{StreamExt, stream::FuturesUnordered};
use mdns_sd::{ResolvedService, ServiceDaemon, ServiceEvent};
use tokio::{
    net::UdpSocket,
    sync::{Notify, watch},
    time::{Instant, sleep_until, timeout_at},
};
use url::Url;

use crate::{
    Found, Way, samsung, sonos,
    upnp::Description,
    wake::adapter_at,
};

const CAST: &str = "_googlecast._tcp.local.";
/// TVs of Samsung, and speakers of Sonos.
const OTHERS: [&str; 2] = ["_samsungmsf._tcp.local.", "_sonos._tcp.local."];

/// Everybody who listens there is asked.
const ALL_DEVICES: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(239, 255, 255, 250)), 1900);
const WANTED: [&str; 2] = ["urn:schemas-upnp-org:device:MediaRenderer:1", "urn:schemas-upnp-org:device:ZonePlayer:1"];
const ASK_EVERY: Duration = Duration::from_secs(5 * 60);
/// They take their time, so that they don't all answer at once.
const ANSWER_WITHIN: Duration = Duration::from_secs(4);

/// Who is there, by their ids.
pub type Around = BTreeMap<String, Found>;

/// Looks around for as long as somebody wants to know. `now` has it ask everybody right away. Nobody is ever taken out
/// again, because a TV that is off isn't gone.
pub fn look_around(now: Arc<Notify>) -> watch::Receiver<Around> {
    let (says, there) = watch::channel(Around::new());
    tokio::spawn(async move {
        tokio::select! {
            () = says.closed() => {}
            () = look(&says, &now) => {}
        }
    });
    there
}

/// Where a device is that says what it is at this address.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Lead {
    Samsung(SocketAddr),
    Described(String),
}

async fn look(says: &watch::Sender<Around>, now: &Notify) {
    let daemon = ServiceDaemon::new().inspect_err(|error| tracing::warn!(%error, "Can't hear who is there")).ok();
    let (heard, mut hears) = tokio::sync::mpsc::unbounded_channel();
    if let Some(daemon) = &daemon {
        for kind in OTHERS.into_iter().chain([CAST]) {
            let Ok(events) = daemon.browse(kind) else { continue };
            let heard = heard.clone();
            tokio::spawn(async move {
                while let Ok(event) = events.recv_async().await {
                    if heard.send(event).is_err() {
                        return;
                    }
                }
            });
        }
    }
    let (mut ask, mut known) = (Instant::now(), HashMap::<Lead, Instant>::new());
    let mut visits = FuturesUnordered::new();
    loop {
        let mut leads: Vec<Lead> = Vec::new();
        tokio::select! {
            Some(event) = hears.recv() => if let ServiceEvent::ServiceResolved(service) = event {
                match service.ty_domain == CAST {
                    true => cast(&service).into_iter().for_each(|found| add(says, found)),
                    false => leads.extend(lead(&service)),
                }
            },
            () = now.notified() => ask = Instant::now(),
            () = sleep_until(ask) => {
                ask = Instant::now() + ASK_EVERY;
                leads = ask_around().await.into_iter().map(Lead::Described).collect();
                known.retain(|_, since| since.elapsed() < ASK_EVERY / 2);
            }
            Some((lead, found)) = visits.next(), if !visits.is_empty() => match found {
                Some(found) => add(says, found),
                // It may say more the next time.
                None => drop(known.remove(&lead)),
            },
        }
        for lead in leads {
            // Some say the same thing many times.
            if known.insert(lead.clone(), Instant::now()).is_none_or(|last| last.elapsed() > ANSWER_WITHIN) {
                visits.push(async move {
                    let found = visit(&lead).await;
                    (lead, found)
                });
            }
        }
    }
}

fn add(says: &watch::Sender<Around>, found: Found) {
    says.send_if_modified(|around| {
        // Two ways to the same device, and only the better one counts. What has several parts has the same way to each.
        let is_same = |one: &Found| one.address.ip() == found.address.ip() && one.way != found.way;
        if around.values().any(|one| is_same(one) && worth(one.way) > worth(found.way)) {
            return false;
        }
        around.retain(|_, one| !is_same(one) || worth(one.way) > worth(found.way));
        tracing::debug!(name = found.name, way = ?found.way, model = found.model, address = %found.address, "Found a player");
        around.insert(found.id.clone(), found);
        // Also if it's the same as before, because it has just said that it's there.
        true
    });
}

/// How much can be done with a device in this way.
fn worth(way: Way) -> u8 {
    match way {
        Way::Samsung | Way::Sonos => 2,
        Way::Cast => 1,
        Way::Renderer | Way::Other => 0,
    }
}

fn address_of(service: &ResolvedService) -> Option<IpAddr> {
    // These devices all have this kind, and not all of them answer at the other one.
    service.addresses.iter().map(mdns_sd::ScopedIp::to_ip_addr).find(IpAddr::is_ipv4)
}

fn cast(service: &ResolvedService) -> Option<Found> {
    let text = |name: &str| service.get_property_val_str(name).map(str::trim).filter(|text| !text.is_empty());
    let (id, model) = (text("id")?, text("md").unwrap_or("Google Cast").to_owned());
    // Many others build Cast into what they make, and don't say who they are.
    let is_by_google = ["Chromecast", "Google", "Nest"].iter().any(|name| model.starts_with(name));
    // The first bit says that it has a picture.
    let has_picture = text("ca").and_then(|all| all.parse::<u32>().ok()).is_none_or(|all| all & 1 != 0);
    Some(Found {
        id: format!("cast/{id}"),
        way: Way::Cast,
        name: text("fn").unwrap_or(&model).to_owned(),
        maker: if is_by_google { "Google".into() } else { String::new() },
        is_tv: has_picture,
        model,
        address: SocketAddr::new(address_of(service)?, service.port),
        description: None,
        adapters: Vec::new(),
    })
}

fn lead(service: &ResolvedService) -> Option<Lead> {
    let address = address_of(service)?;
    if let Some(place) = service.get_property_val_str("location") {
        return Some(Lead::Described(place.to_owned()));
    }
    Some(Lead::Samsung(SocketAddr::new(address, samsung::PORT)))
}

/// Everybody who understands UPnP says where they describe themselves.
async fn ask_around() -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let Ok(socket) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await else { return found };
    for _ in 0..2 {
        for wanted in WANTED {
            let question = format!(
                "M-SEARCH * HTTP/1.1\r\nHOST: {ALL_DEVICES}\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {wanted}\r\n\r\n"
            );
            let _ = socket.send_to(question.as_bytes(), ALL_DEVICES).await;
        }
    }
    let (until, mut bytes) = (Instant::now() + ANSWER_WITHIN, vec![0; 4096]);
    while let Ok(heard) = timeout_at(until, socket.recv_from(&mut bytes)).await {
        // Windows says here that nobody has listened to an earlier message.
        let Ok((length, from)) = heard else { continue };
        found.extend(place_in(&String::from_utf8_lossy(&bytes[..length]), from.ip()));
    }
    found
}

/// Where the one who says this describes itself, if it only speaks for itself.
fn place_in(answer: &str, from: IpAddr) -> Option<String> {
    let place = answer.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.trim().eq_ignore_ascii_case("location").then(|| value.trim().to_owned())
    })?;
    let url = Url::parse(&place).ok()?;
    (url.host_str()?.parse() == Ok(from) && url.scheme() == "http").then_some(place)
}

/// Asks one that is there what it is.
async fn visit(lead: &Lead) -> Option<Found> {
    match lead {
        Lead::Samsung(address) => tv_of_samsung(*address, None).await,
        Lead::Described(place) => described(place).await,
    }
}

async fn described(place: &str) -> Option<Found> {
    let description = Description::get(place).await.ok()?;
    let url = Url::parse(place).ok()?;
    let address = SocketAddr::new(url.host_str()?.parse().ok()?, url.port_or_known_default()?);
    if description.maker.to_lowercase().contains("samsung") {
        let place_of_tv = SocketAddr::new(address.ip(), samsung::PORT);
        if let Some(tv) = tv_of_samsung(place_of_tv, Some(place.to_owned())).await {
            return Some(tv);
        }
    }
    let is_sonos = description.kind.contains(":ZonePlayer:") || description.id.starts_with("RINCON_");
    if is_sonos && !sonos::is_seen(&description).await {
        return None;
    }
    // What can't even change its volume is something else.
    description.service("RenderingControl")?;
    let of_maker = |model: &str| model.trim_start_matches(&*description.maker).trim_start_matches(',').trim().to_owned();
    let (way, name, maker) = match is_sonos {
        true => (Way::Sonos, description.room.clone().unwrap_or_else(|| description.name.clone()), "Sonos".to_owned()),
        false => (Way::Renderer, description.name.clone(), description.maker.clone()),
    };
    let id = format!("{}/{}", if is_sonos { "sonos" } else { "renderer" }, description.id);
    let is_tv = !is_sonos && is_called_tv(&[&description.name, &description.model]);
    let model = if is_sonos { description.model.trim_start_matches("Sonos ").to_owned() } else { of_maker(&description.model) };
    Some(Found { id, way, name, maker, model, is_tv, address, description: Some(place.to_owned()), adapters: Vec::new() })
}

/// UPnP has the same type for TVs and speakers, so only the name says it.
fn is_called_tv(names: &[&str]) -> bool {
    let has = |name: &str| {
        let name = name.to_lowercase();
        name.split(|letter: char| !letter.is_alphanumeric()).any(|word| ["tv", "bravia", "webos", "viera"].contains(&word))
    };
    names.iter().any(|name| has(name))
}

async fn tv_of_samsung(address: SocketAddr, description: Option<String>) -> Option<Found> {
    let about = samsung::about(address).await.ok()?;
    // The name begins with what it is, such as `[TV] Samsung Q7 Series (65)`.
    let name = about.name.trim_start_matches("[TV]").trim().to_owned();
    let mut adapters: Vec<String> = adapter_at(address.ip()).into_iter().collect();
    adapters.extend(about.adapter.filter(|one| adapters.iter().all(|known| !known.eq_ignore_ascii_case(one))));
    Some(Found {
        id: format!("samsung/{}", about.id),
        way: Way::Samsung,
        name: if name.is_empty() { "TV".into() } else { name },
        maker: "Samsung".into(),
        model: about.model,
        is_tv: true,
        address,
        description,
        adapters,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whoever_answers_speaks_only_for_itself() {
        let answer = "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=1800\r\nLocation: http://192.168.1.20:9197/dmr\r\n\r\n";
        assert_eq!(place_in(answer, [192, 168, 1, 20].into()).as_deref(), Some("http://192.168.1.20:9197/dmr"));
        assert_eq!(place_in(answer, [192, 168, 1, 21].into()), None, "it sends us to somebody else");
        assert_eq!(place_in("HTTP/1.1 200 OK\r\n\r\n", [192, 168, 1, 20].into()), None);
    }

    #[test]
    fn a_tv_is_called_one() {
        assert!(is_called_tv(&["[LG] webOS TV OLED55"]) && is_called_tv(&["BRAVIA 4K"]));
        assert!(!is_called_tv(&["Kitchen speaker", "Activity"]));
    }

    #[test]
    fn the_better_way_to_a_device_counts() {
        let (says, there) = watch::channel(Around::new());
        let one = |id: &str, way| Found {
            id: id.into(),
            way,
            name: String::new(),
            maker: String::new(),
            model: String::new(),
            is_tv: false,
            address: "192.168.1.20:80".parse().unwrap(),
            description: None,
            adapters: Vec::new(),
        };
        add(&says, one("renderer/1", Way::Renderer));
        add(&says, one("samsung/1", Way::Samsung));
        add(&says, one("renderer/1", Way::Renderer));
        assert_eq!(there.borrow().keys().collect::<Vec<_>>(), ["samsung/1"]);
    }
}
