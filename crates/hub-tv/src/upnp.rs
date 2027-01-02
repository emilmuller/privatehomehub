//! UPnP: how TVs and speakers of most brands describe themselves, are told something and say that something is new.

use std::{
    collections::BTreeMap,
    fmt::Write,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use hyper::Method;
use roxmltree::{Document, Node};
use tokio::{
    sync::Notify,
    time::{sleep, timeout},
};
use url::Url;

use crate::{
    Ear, Plays, Problem, Result,
    http::{Lasts, ask, get},
    refused, strange,
};

/// A device says for so long that something is new, and is asked to go on after half of it.
const LISTENS: Duration = Duration::from_secs(300);
/// Somebody turns the volume up at the speaker, and the app follows. So often a device is asked that says nothing itself.
const ASK_OFTEN: Duration = Duration::from_secs(3);
/// So often one is asked that does, in case it has forgotten to.
const ASK_RARELY: Duration = Duration::from_secs(60);
/// A turn at a knob is many news.
const SETTLES: Duration = Duration::from_millis(60);

/// What a device says about itself.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Description {
    /// Such as `urn:schemas-upnp-org:device:MediaRenderer:1`.
    pub kind: String,
    pub name: String,
    /// The room that a speaker of Sonos is in, which is what people call it.
    pub room: Option<String>,
    pub maker: String,
    pub model: String,
    pub id: String,
    pub services: Vec<Service>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Service {
    /// Such as `urn:schemas-upnp-org:service:RenderingControl:1`.
    pub kind: String,
    pub control: String,
    pub events: String,
}

fn text(node: Node, name: &str) -> Option<String> {
    let found = node.children().find(|child| child.tag_name().name() == name)?;
    found.text().map(|text| text.trim().to_owned()).filter(|text| !text.is_empty())
}

impl Description {
    pub async fn get(address: &str) -> Result<Self> {
        let answer = get(address).await?;
        if !answer.status.is_success() {
            return Err(strange(answer.status));
        }
        Self::read(&answer.text(), address)
    }

    pub fn read(xml: &str, address: &str) -> Result<Self> {
        let document = Document::parse(xml).map_err(strange)?;
        let root = document.root_element();
        let own = Url::parse(address).map_err(strange)?;
        // A device only speaks for itself, and can't send anybody to another one.
        let is_own = |url: &Url| url.host() == own.host() && url.scheme() == "http";
        let base = text(root, "URLBase").and_then(|base| Url::parse(&base).ok()).filter(is_own);
        let base = base.unwrap_or_else(|| own.clone());
        let device = root.children().find(|child| child.has_tag_name_of("device"));
        let device = device.ok_or_else(|| strange("It doesn't describe a device"))?;
        let services = device.descendants().filter(|node| node.has_tag_name_of("service"));
        let services = services.filter_map(|node| {
            let place = |name| base.join(&text(node, name)?).ok().filter(is_own).map(String::from);
            Some(Service {
                kind: text(node, "serviceType")?,
                control: place("controlURL")?,
                events: place("eventSubURL").unwrap_or_default(),
            })
        });
        let say = |name| text(device, name).unwrap_or_default();
        Ok(Self {
            kind: say("deviceType"),
            name: say("friendlyName"),
            room: text(device, "roomName"),
            maker: say("manufacturer"),
            model: say("modelName"),
            id: say("UDN").trim_start_matches("uuid:").to_owned(),
            services: services.collect(),
        })
    }

    /// The service with this name, such as `AVTransport`, in whatever version.
    pub fn service(&self, name: &str) -> Option<&Service> {
        self.services.iter().find(|service| service.kind.split(':').rev().nth(1) == Some(name))
    }
}

trait Tag {
    fn has_tag_name_of(&self, name: &str) -> bool;
}

/// Without its namespace, because makers write that in several ways.
impl Tag for Node<'_, '_> {
    fn has_tag_name_of(&self, name: &str) -> bool {
        self.tag_name().name() == name
    }
}

pub(crate) fn escaped(text: &str) -> String {
    let mut safe = String::with_capacity(text.len());
    for letter in text.chars() {
        match letter {
            '&' => safe.push_str("&amp;"),
            '<' => safe.push_str("&lt;"),
            '>' => safe.push_str("&gt;"),
            '"' => safe.push_str("&quot;"),
            letter => safe.push(letter),
        }
    }
    safe
}

/// What a device answered, by the names of the values.
pub(crate) type Values = BTreeMap<String, String>;

impl Service {
    /// Has the device do `action`.
    pub async fn call(&self, action: &str, with: &[(&str, &str)]) -> Result<Values> {
        let mut inside = String::new();
        for (name, value) in with {
            let _ = write!(inside, "<{name}>{}</{name}>", escaped(value));
        }
        let kind = &self.kind;
        let body = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
             <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
             s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>\
             <u:{action} xmlns:u=\"{kind}\">{inside}</u:{action}></s:Body></s:Envelope>"
        );
        let action_is = format!("\"{kind}#{action}\"");
        let headers = [("content-type", "text/xml; charset=\"utf-8\""), ("soapaction", &*action_is)];
        let answer = ask(Method::POST, &self.control, &headers, body).await?;
        if answer.status.is_success() {
            return answered(&answer.text(), action);
        }
        let code = fault(&answer.text());
        tracing::debug!(action, code, status = %answer.status, "A device refused");
        refused(match code {
            Some(701 | 711) => "It can't do this with what is playing".into(),
            Some(714 | 716) => "It can't play this".into(),
            Some(718) => "It's still starting. Try again in a moment.".into(),
            Some(800) => "Another speaker in the group controls this".into(),
            Some(code) => format!("It refused (error {code})"),
            None => format!("It refused ({})", answer.status),
        })
    }

    /// The same for what is about the only thing that there is, which every action of TVs and speakers wants to hear.
    pub async fn say(&self, action: &str, with: &[(&str, &str)]) -> Result<Values> {
        let all: Vec<_> = [("InstanceID", "0")].into_iter().chain(with.iter().copied()).collect();
        self.call(action, &all).await
    }
}

fn answered(xml: &str, action: &str) -> Result<Values> {
    let document = Document::parse(xml).map_err(strange)?;
    let answer = document.descendants().find(|node| node.tag_name().name() == format!("{action}Response"));
    let answer = answer.ok_or_else(|| strange(format!("There is no answer to {action}")))?;
    let values = answer.children().filter(Node::is_element);
    Ok(values.map(|node| (node.tag_name().name().into(), node.text().unwrap_or_default().to_owned())).collect())
}

fn fault(xml: &str) -> Option<u32> {
    let document = Document::parse(xml).ok()?;
    let code = document.descendants().find(|node| node.has_tag_name_of("errorCode"))?;
    code.text()?.trim().parse().ok()
}

/// Hears when something is new with a device, and otherwise says now and then that it's time to ask.
pub(crate) struct News {
    new: Arc<Notify>,
    /// The device says when something is new.
    says: Arc<AtomicBool>,
    _asks: Vec<Lasts>,
}

impl News {
    pub fn of(ear: &Arc<Ear>, services: &[&Service]) -> Self {
        let (new, says) = (Arc::new(Notify::new()), Arc::new(AtomicBool::new(false)));
        let asks = services.iter().map(|service| {
            let service = (*service).clone();
            Lasts(tokio::spawn(follow(ear.clone(), service, new.clone(), says.clone())).abort_handle())
        });
        Self { _asks: asks.collect(), new, says }
    }

    /// Returns when it's time to ask the device how it is.
    pub async fn wait(&self) {
        let longest = if self.says.load(Ordering::Relaxed) { ASK_RARELY } else { ASK_OFTEN };
        if timeout(longest, self.new.notified()).await.is_ok() {
            sleep(SETTLES).await;
        }
    }
}

/// Has a device say when something is new with this service, for as long as somebody wants to know.
async fn follow(ear: Arc<Ear>, service: Service, new: Arc<Notify>, says: Arc<AtomicBool>) {
    let Some(device) = Url::parse(&service.events).ok().and_then(|url| url.host_str()?.parse().ok()) else { return };
    let Some((own, heard)) = ear.listen(device).await else { return };
    let (own, longest) = (format!("<{own}>"), format!("Second-{}", LISTENS.as_secs()));
    let mut number: Option<String> = None;
    loop {
        let headers = match &number {
            Some(number) => vec![("sid", number.as_str()), ("timeout", &longest)],
            None => vec![("callback", own.as_str()), ("nt", "upnp:event"), ("timeout", &longest)],
        };
        let asked = Method::from_bytes(b"SUBSCRIBE").expect("it's a word");
        let answer = ask(asked, &service.events, &headers, String::new()).await;
        number = match answer {
            Ok(answer) if answer.status.is_success() => {
                let given = answer.headers.get("sid").and_then(|sid| sid.to_str().ok()).map(str::to_owned);
                given.or(number)
            }
            _ => None,
        };
        let wait = if number.is_some() { LISTENS / 2 } else { ASK_RARELY };
        let hear = async {
            loop {
                heard.notified().await;
                // It can reach us, which a firewall may prevent.
                says.store(true, Ordering::Relaxed);
                new.notify_one();
            }
        };
        let _ = timeout(wait, hear).await;
    }
}

/// What a device says about something that it plays (DIDL-Lite).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Item {
    pub title: Option<String>,
    pub by: Option<String>,
    pub album: Option<String>,
    pub picture: Option<String>,
    /// What a radio station says is on right now.
    pub on_air: Option<String>,
}

impl Item {
    pub fn read(xml: &str) -> Self {
        // Instead of an empty one, some say this.
        if xml.is_empty() || xml == "NOT_IMPLEMENTED" {
            return Self::default();
        }
        let Ok(document) = Document::parse(xml) else { return Self::default() };
        let say = |name: &str| {
            let found = document.descendants().find(|node| node.has_tag_name_of(name))?;
            found.text().map(|text| text.trim().to_owned()).filter(|text| !text.is_empty())
        };
        Self {
            title: say("title"),
            by: say("creator").or_else(|| say("artist")),
            album: say("album"),
            picture: say("albumArtURI"),
            on_air: say("streamContent"),
        }
    }
}

/// The volume of a device, which works in the same way for all of them.
pub(crate) async fn volume(of: &Service) -> Result<(Option<f64>, Option<bool>)> {
    const MASTER: [(&str, &str); 1] = [("Channel", "Master")];
    let volume = of.say("GetVolume", &MASTER).await?;
    let volume = volume.get("CurrentVolume").and_then(|volume| volume.parse().ok());
    // Not every TV knows whether it's muted.
    let is_muted = match of.say("GetMute", &MASTER).await {
        Ok(says) => says.get("CurrentMute").map(|is| is == "1" || is.eq_ignore_ascii_case("true")),
        Err(Problem::Silent) => return Err(Problem::Silent),
        Err(_) => None,
    };
    Ok((volume, is_muted))
}

pub(crate) async fn set_volume(of: &Service, volume: f64) -> Result<()> {
    let volume = format!("{:.0}", volume.clamp(0., 100.));
    of.say("SetVolume", &[("Channel", "Master"), ("DesiredVolume", &volume)]).await.map(drop)
}

pub(crate) async fn mute(of: &Service, is_muted: bool) -> Result<()> {
    let is_muted = if is_muted { "1" } else { "0" };
    of.say("SetMute", &[("Channel", "Master"), ("DesiredMute", is_muted)]).await.map(drop)
}

pub(crate) fn plays(says: &Values) -> Plays {
    match says.get("CurrentTransportState").map(String::as_str) {
        Some("PLAYING" | "TRANSITIONING") => Plays::Playing,
        Some("PAUSED_PLAYBACK") => Plays::Paused,
        _ => Plays::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_description_says_what_a_device_can_do() {
        let xml = r#"<?xml version="1.0"?>
            <root xmlns="urn:schemas-upnp-org:device-1-0"><device>
              <deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType>
              <friendlyName>[TV] Living room</friendlyName><manufacturer>Example &amp; Sons</manufacturer>
              <modelName>QX65</modelName><UDN>uuid:0b2a</UDN>
              <serviceList>
                <service><serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType>
                  <controlURL>/upnp/control/RenderingControl1</controlURL><eventSubURL>upnp/event/Rendering</eventSubURL>
                </service>
                <service><serviceType>urn:schemas-upnp-org:service:AVTransport:2</serviceType>
                  <controlURL>/upnp/control/AVTransport1</controlURL><eventSubURL>/a</eventSubURL></service>
              </serviceList></device></root>"#;
        let description = Description::read(xml, "http://192.168.1.20:9197/dmr").unwrap();
        assert_eq!((&*description.maker, &*description.id), ("Example & Sons", "0b2a"));
        let volume = description.service("RenderingControl").unwrap();
        assert_eq!(volume.control, "http://192.168.1.20:9197/upnp/control/RenderingControl1");
        assert_eq!(volume.events, "http://192.168.1.20:9197/upnp/event/Rendering");
        assert!(description.service("AVTransport").is_some());
        assert!(description.service("ConnectionManager").is_none());
        // It can't have anybody ask somebody else.
        let elsewhere = xml.replace("/upnp/control/RenderingControl1", "http://192.168.1.1/reboot");
        let description = Description::read(&elsewhere, "http://192.168.1.20:9197/dmr").unwrap();
        assert!(description.service("RenderingControl").is_none());
    }

    #[test]
    fn answers_and_refusals_are_read() {
        let xml = r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body>
            <u:GetVolumeResponse xmlns:u="urn:x"><CurrentVolume>17</CurrentVolume></u:GetVolumeResponse>
            </s:Body></s:Envelope>"#;
        assert_eq!(answered(xml, "GetVolume").unwrap()["CurrentVolume"], "17");
        assert!(answered(xml, "GetMute").is_err());
        let refusal = r#"<s:Envelope xmlns:s="x"><s:Body><s:Fault><detail><UPnPError xmlns="y">
            <errorCode>701</errorCode></UPnPError></detail></s:Fault></s:Body></s:Envelope>"#;
        assert_eq!(fault(refusal), Some(701));
    }

    #[test]
    fn what_is_playing_has_a_title() {
        let xml = r#"<DIDL-Lite xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:upnp" xmlns="urn:didl">
            <item><dc:title>Morning &amp; night</dc:title><dc:creator>The Example</dc:creator>
            <upnp:album>First</upnp:album><upnp:albumArtURI>/getaa?s=1&amp;u=x</upnp:albumArtURI></item></DIDL-Lite>"#;
        let item = Item::read(xml);
        assert_eq!(item.title.as_deref(), Some("Morning & night"));
        assert_eq!(item.picture.as_deref(), Some("/getaa?s=1&u=x"));
        assert_eq!(Item::read("NOT_IMPLEMENTED"), Item::default());
    }
}
