//! The computers that the AI can work on, from both sides: what such a computer needs from the hub, and what an app asks
//! the other computers of the same person for.

use std::{path::Path, time::Duration};

use futures::Stream;
use hub_crypto::{
    arrival::{self, Number},
    away::AwayKey,
    device::{DeviceKey, DevicePublicKey},
};
use hub_protocol::{
    Audience, Bytes, File, HubInfo, HubKey, Place,
    ai::{
        computer::{ComputerNews, RunningCommand},
        computers::{
            Ask, ComputerCall, ComputerEvent, ComputerReady, ComputerResult, KeepFile, KnownComputer, OpenComputer,
            Told,
        },
    },
    arrival::{Arrival, Arrive, Arrived, ArrivingComputer, ChooseComputer, ChosenComputer, ShowNumber, WaitToArrive},
};
use reqwest::{Method, RequestBuilder};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::io::{AsyncWrite, AsyncWriteExt};
use uuid::Uuid;

use crate::{Ai, Error, Hub, Session, hub::this_device, line::Line, road::Whereabouts};

/// A computer that does what the AI wants there. The app has one, and it is all that the helper has: the hub lets that one
/// do nothing else.
#[derive(Clone)]
pub struct Worker {
    line: Line,
    /// Whom it works for, if that is somebody whom its owner lets use it.
    on_behalf_of: Option<Uuid>,
}

impl Session {
    /// Lets the AI work on the computer that this runs on.
    pub fn worker(&self) -> Worker {
        Worker::on(self.line().clone())
    }
}

impl Worker {
    fn on(line: Line) -> Self {
        Self { line, on_behalf_of: None }
    }

    /// The same computer when it works for somebody else at home, see [`ComputerEvent::OpenTo`].
    pub fn on_behalf_of(&self, person: Uuid) -> Self {
        Self { on_behalf_of: Some(person), ..self.clone() }
    }

    fn path(&self, path: &str) -> String {
        match self.on_behalf_of {
            Some(person) => format!("/ai/computer{path}?for={person}"),
            None => format!("/ai/computer{path}"),
        }
    }

    /// Everything this computer has to do, for as long as the stream is read. It connects again by itself and then says
    /// [`ComputerEvent::Connected`]. It ends when this computer is signed out.
    pub fn events(&self) -> impl Stream<Item = ComputerEvent> + Send + use<> {
        self.line.events(&self.path("/events"))
    }

    /// Says that this computer can work, and returns what is waiting for it.
    pub async fn ready(&self, ready: &ComputerReady) -> Result<Vec<ComputerCall>, Error> {
        self.post("/ready", ready).await
    }

    pub async fn result(&self, call: Uuid, result: &ComputerResult) -> Result<(), Error> {
        self.post(&format!("/calls/{call}"), result).await
    }

    /// Answers what the person has asked for in an app on another device.
    pub async fn tell(&self, ask: Uuid, told: &Told) -> Result<(), Error> {
        self.post(&format!("/asked/{ask}"), told).await
    }

    /// Says how a command is getting on.
    pub async fn runs(&self, command: &RunningCommand) -> Result<(), Error> {
        self.post("/commands", command).await
    }

    /// Something happened here that a conversation should know.
    pub async fn news(&self, conversation: Uuid, news: &ComputerNews) -> Result<(), Error> {
        self.post(&format!("/news/{conversation}"), news).await
    }

    /// Writes down a file that the hub has for this computer.
    pub async fn fetch(&self, parcel: Uuid, into: &mut (impl AsyncWrite + Unpin)) -> Result<(), Error> {
        let path = self.path(&format!("/parcels/{parcel}"));
        let mut response = self.line.send(true, Method::GET, &path, |request| request).await?;
        while let Some(bytes) = response.chunk().await? {
            into.write_all(&bytes).await?;
        }
        Ok(into.flush().await?)
    }

    /// Sends the file that the hub has asked for.
    pub async fn send(&self, parcel: Uuid, file: &Path) -> Result<(), Error> {
        let path = self.path(&format!("/parcels/{parcel}"));
        // It may have to be sent a second time, from the beginning.
        let open = || std::fs::File::open(file).map(tokio::fs::File::from_std);
        open()?;
        let build = |request: RequestBuilder| match open() {
            Ok(file) => request.body(file),
            Err(_) => request,
        };
        self.line.send(true, Method::PUT, &path, build).await.map(drop)
    }

    async fn post<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize) -> Result<T, Error> {
        self.line.post(&self.path(path), body).await
    }

    pub fn hub(&self) -> &Hub {
        self.line.hub()
    }

    /// This computer is nobody's any more.
    pub async fn sign_out(&self) -> Result<(), Error> {
        self.line.send(false, Method::POST, "/auth/sign-out", |request| request).await.map(drop)
    }

    /// Hears from the hub how to find it when this computer is not at home.
    pub async fn learn_way(&self) -> Result<(), Error> {
        self.line.learn_way().await
    }

    pub fn save(&self) -> SavedWorker {
        let road = &self.hub().road;
        SavedWorker {
            hub: self.hub().info().clone(),
            addresses: road.addresses(),
            place: road.place(),
            hub_key: road.key(),
            device_key: self.line.device_key().as_bytes().to_vec().into(),
            token: self.line.token().into(),
        }
    }

    /// Goes on without waiting for the hub, which may be off right now.
    pub fn restore(saved: SavedWorker) -> Result<Self, Error> {
        let device_key = DeviceKey::from_bytes(&saved.device_key.0).map_err(|_| Error::Protocol)?;
        let name = Some(AwayKey::of_device(&device_key));
        let whereabouts = Whereabouts { addresses: saved.addresses, place: saved.place, name };
        let hub = Hub::remembered(whereabouts, saved.hub_key, saved.hub)?;
        hub.road.follow();
        Ok(Self::on(Line::new(hub, saved.token, device_key)))
    }
}

/// What the helper keeps. Contains secrets, so nobody else who uses the computer may read it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedWorker {
    hub: HubInfo,
    addresses: Vec<String>,
    #[serde(default)]
    place: Option<Place>,
    hub_key: HubKey,
    device_key: Bytes,
    token: String,
}

/// A computer that asks a hub to be somebody's.
pub struct Arriving {
    hub: Hub,
    device_key: DeviceKey,
    number: Number,
    arrived: Arrived,
}

/// Somebody wants to have this computer.
pub struct Wanted {
    pub by: String,
    /// To type into their app.
    pub code: String,
}

impl Arriving {
    pub async fn at(hub: &Hub) -> Result<Self, Error> {
        let (device_key, number) = (DeviceKey::generate(), arrival::new_number());
        let arrive = Arrive {
            device: this_device(&device_key, &AwayKey::of_device(&device_key)),
            promise: arrival::promise(&device_key.public_key(), &number).to_vec().into(),
        };
        let arrived = hub.post("/computers/arrive", &arrive).await?;
        Ok(Self { hub: hub.clone(), device_key, number, arrived })
    }

    /// Waits until somebody has chosen it in an app. Nothing if it has to begin again.
    pub async fn wanted(&self) -> Result<Option<Wanted>, Error> {
        let Arrival::Chosen { by, number } = self.next(false).await? else { return Ok(None) };
        let theirs: Number = number.0.try_into().map_err(|_| Error::Protocol)?;
        // Only now, when the app cannot choose another number any more.
        let shown = ShowNumber { secret: self.arrived.secret.clone(), number: self.number.to_vec().into() };
        let () = self.hub.post(&format!("/computers/arrive/{}/number", self.arrived.id), &shown).await?;
        let code = arrival::code(&self.hub.key(), &self.device_key.public_key(), &self.number, &theirs);
        Ok(Some(Wanted { by, code }))
    }

    /// Waits until they have typed the code. Nothing if they have not, and it has to begin again.
    pub async fn allowed(self) -> Result<Option<Worker>, Error> {
        let Arrival::Allowed { token, hub: info, .. } = self.next(true).await? else { return Ok(None) };
        let hub = self.hub.known_as(AwayKey::of_device(&self.device_key)).await?;
        let line = Line::new(Hub { info, ..hub }, token, self.device_key);
        line.hub().road.follow();
        Ok(Some(Worker::on(line)))
    }

    async fn next(&self, is_chosen: bool) -> Result<Arrival, Error> {
        let wait = WaitToArrive { secret: self.arrived.secret.clone(), is_chosen };
        let path = format!("/computers/arrive/{}", self.arrived.id);
        let mut failures = 0;
        loop {
            match self.hub.post(&path, &wait).await {
                Ok(Arrival::Waiting) => failures = 0,
                Ok(Arrival::Chosen { .. }) if is_chosen => failures = 0,
                Err(Error::Unreachable) if failures < 5 => {
                    failures += 1;
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
                other => return other,
            }
        }
    }
}

/// A computer that somebody has chosen in an app, before they have typed its code.
pub struct Choosing {
    session: Session,
    id: Uuid,
    code: String,
}

impl Choosing {
    pub fn is_code(&self, typed: &str) -> bool {
        arrival::is_code(&self.code, typed)
    }

    /// The code was right, so from now on the computer is theirs.
    pub async fn allow(self) -> Result<(), Error> {
        self.session.post(&format!("/computers/arriving/{}/allow", self.id), &()).await
    }

    /// Lets go of it. The computer can be chosen again a moment later, with another code.
    pub async fn leave(self) -> Result<(), Error> {
        self.session
            .send(Method::DELETE, &format!("/computers/arriving/{}", self.id), |request| request)
            .await
            .map(drop)
    }
}

impl Session {
    /// Computers on the network that wait for somebody to say that they are theirs. They change with the topic
    /// [`ARRIVING`](hub_protocol::arrival::ARRIVING).
    pub async fn arriving_computers(&self) -> Result<Vec<ArrivingComputer>, Error> {
        self.get("/computers/arriving").await
    }

    /// Has it show its code.
    pub async fn choose_computer(&self, id: Uuid) -> Result<Choosing, Error> {
        let number = arrival::new_number();
        let choose = ChooseComputer { number: number.to_vec().into() };
        let chosen: ChosenComputer = self.post(&format!("/computers/arriving/{id}/choose"), &choose).await?;
        let key = DevicePublicKey::from_bytes(&chosen.public_key.0).map_err(|_| Error::Protocol)?;
        let theirs: Number = chosen.number.0.try_into().map_err(|_| Error::Protocol)?;
        if arrival::promise(&key, &theirs).as_slice() != chosen.promise.0 {
            return Err(Error::Protocol);
        }
        let code = arrival::code(&self.hub().key(), &key, &theirs, &number);
        Ok(Choosing { session: self.clone(), id, code })
    }
}

impl Ai {
    /// All computers that the AI can work on for this person. Those that are on come first.
    pub async fn computers(&self) -> Result<Vec<KnownComputer>, Error> {
        self.get("/computers").await
    }

    /// Asks another computer of this person for something. Each [`Ask`] says what it is answered with. The error says in
    /// words for people why it could not be done.
    pub async fn ask_computer<T: DeserializeOwned>(&self, computer: Uuid, ask: &Ask) -> Result<T, Error> {
        self.post(&format!("/computers/{computer}/ask"), ask).await
    }

    /// Chooses who else at home may use a computer of this person.
    pub async fn open_computer(&self, computer: Uuid, to: Audience) -> Result<(), Error> {
        self.with(Method::PUT, &format!("/computers/{computer}/open-to"), &OpenComputer { to }).await
    }

    /// Puts a file that the AI has made on a computer of this person among their own files on the hub.
    pub async fn keep_file(&self, computer: Uuid, file: &KeepFile) -> Result<File, Error> {
        self.post(&format!("/computers/{computer}/keep"), file).await
    }
}
