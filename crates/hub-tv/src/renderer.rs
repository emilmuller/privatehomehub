//! TVs and speakers that understand UPnP, whoever has made them.

use std::sync::Arc;

use url::Url;

use crate::{
    Can, Ear, Found, Medium, Order, Plays, Problem, Result, State,
    player::Link,
    refused, strange,
    upnp::{Description, Item, News, Service, Values, escaped, mute, plays, set_volume, volume},
};

/// The part of a device that plays something, which is the same for all of them.
#[derive(Debug, Clone)]
pub(crate) struct Transport(pub Service);

impl Transport {
    /// What is playing.
    pub async fn playing(&self, state: &mut State) -> Result<Values> {
        let now = self.0.say("GetTransportInfo", &[]).await?;
        state.plays = plays(&now);
        if state.plays == Plays::Nothing {
            return Ok(Values::new());
        }
        let position = self.0.say("GetPositionInfo", &[]).await?;
        let item = Item::read(position.get("TrackMetaData").map_or("", String::as_str));
        (state.title, state.by, state.album) = (item.title, item.by, item.album);
        state.picture = item.picture.and_then(|picture| self.at(&picture));
        Ok(position)
    }

    /// The whole address of something that is on the device itself.
    fn at(&self, path: &str) -> Option<String> {
        Url::parse(&self.0.control).ok()?.join(path).ok().map(String::from)
    }

    pub async fn show(&self, medium: &Medium) -> Result<()> {
        let Medium { address, kind, title, picture } = medium;
        let class = match kind.split('/').next() {
            Some("image") => "object.item.imageItem.photo",
            Some("video") => "object.item.videoItem",
            _ => "object.item.audioItem.musicTrack",
        };
        let picture = picture.as_ref().map_or(String::new(), |picture| {
            format!("<upnp:albumArtURI>{}</upnp:albumArtURI>", escaped(picture))
        });
        let about = format!(
            "<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" \
             xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\">\
             <item id=\"1\" parentID=\"0\" restricted=\"1\"><dc:title>{}</dc:title><upnp:class>{class}</upnp:class>\
             {picture}<res protocolInfo=\"http-get:*:{kind}:*\">{}</res></item></DIDL-Lite>",
            escaped(title),
            escaped(address),
        );
        self.play_from(address, &about).await
    }

    pub async fn play_from(&self, address: &str, about: &str) -> Result<()> {
        let what = [("CurrentURI", address), ("CurrentURIMetaData", about)];
        self.0.say("SetAVTransportURI", &what).await?;
        self.play().await
    }

    pub async fn play(&self) -> Result<()> {
        self.0.say("Play", &[("Speed", "1")]).await.map(drop)
    }

    pub async fn tell(&self, action: &str) -> Result<()> {
        self.0.say(action, &[]).await.map(drop)
    }
}

pub(crate) async fn live(found: &Found, link: &mut Link) -> Result<()> {
    let description = found.description.as_deref().ok_or_else(|| strange("It doesn't describe itself"))?;
    let description = Description::get(description).await?;
    let sound = description.service("RenderingControl").cloned();
    let transport = description.service("AVTransport").cloned().map(Transport);
    let sound = sound.ok_or_else(|| strange("It has no volume"))?;
    let parts: Vec<&Service> = [Some(&sound), transport.as_ref().map(|one| &one.0)].into_iter().flatten().collect();
    let ear: Arc<Ear> = link.ear.clone();
    let news = News::of(&ear, &parts);
    loop {
        link.say(look(&sound, transport.as_ref()).await?);
        tokio::select! {
            () = news.wait() => {}
            asked = link.next() => {
                let Some((order, done)) = asked else { return Ok(()) };
                let did = carry_out(&sound, transport.as_ref(), order).await;
                let is_gone = matches!(did, Err(Problem::Silent | Problem::Lost));
                done.is(did);
                if is_gone {
                    return Err(Problem::Silent);
                }
            }
        }
    }
}

async fn look(sound: &Service, transport: Option<&Transport>) -> Result<State> {
    let (volume, is_muted) = volume(sound).await?;
    let mut state = State { volume, is_muted, can: vec![Can::Volume], ..State::default() };
    if is_muted.is_some() {
        state.can.push(Can::Mute);
    }
    if let Some(transport) = transport {
        state.can.push(Can::Show);
        // A TV that shows something else has no answer to that, and that's fine.
        match transport.playing(&mut state).await {
            Err(Problem::Silent) => return Err(Problem::Silent),
            _ if state.plays != Plays::Nothing => state.can.extend([Can::Play, Can::Pause, Can::Stop]),
            _ => {}
        }
    }
    Ok(state)
}

async fn carry_out(sound: &Service, transport: Option<&Transport>, order: Order) -> Result<()> {
    let plays = || transport.ok_or_else(|| Problem::Refused("It can't do this".into()));
    match order {
        Order::Volume(volume) => set_volume(sound, volume).await,
        Order::Mute(is_muted) => mute(sound, is_muted).await,
        Order::Play => plays()?.play().await,
        Order::Pause => plays()?.tell("Pause").await,
        Order::Stop => plays()?.tell("Stop").await,
        Order::Show(medium) => plays()?.show(&medium).await,
        Order::Ask | Order::Code(_) => Ok(()),
        _ => refused("It can't do this"),
    }
}
