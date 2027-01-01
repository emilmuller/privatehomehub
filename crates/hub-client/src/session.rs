use std::{
    path::PathBuf,
    pin::pin,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use futures::{
    Stream,
    future::{Either, select},
};
use hub_crypto::{account::AccountKey, away::AwayKey, device::DeviceKey, locker::Locker, password::Registration};
use hub_passkey::Authenticator;
use hub_protocol::{
    AllowWeather, Bytes, Carers, ChangePlace, ChangeRole, ChooseRelay, CodeFinish, CodeStart, CodeStarted, Device,
    FindPlaces, FromAnywhere, HubKey, InviteCreated, Location, MapArea, MapPlace, Me, NewDeviceName, NewHubName,
    NewInvite, NewPasswordFinish, NewPasswordStart, NewPasswordStarted, NewPerson, NewRelay, NewRestorePoint, Outside,
    PasswordState, Person, PersonPicture, PersonSummary, PhotosThere, Place, PlaceShown, ProblemCode, RemoteAccess,
    RestorePoint, Role, SavePlace, SavedPlace, ShowPlace, ShownIn, SignedIn, StartByItself, WallPhoto,
    chats::Address,
    children::{AnswerChild, ChildArea, ChildPermissions, ChildRule, SetChildRule},
    emergency::EMERGENCY_HEADER,
    weather::Forecast,
    web_address::{AddressFrom, ChooseAddress, WebAddressSetup},
};
use jiff::Timestamp;
use reqwest::{Method, RequestBuilder, Response};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::{sync::watch, task::spawn_blocking};
use uuid::Uuid;

use crate::{
    Error, Hub,
    copies::{Copies, Question},
    hub::{read, slow, url},
    line::Line,
    password::is_strong,
    road::Whereabouts,
};

/// A signed-in user on this device. Cheap to clone.
#[derive(Clone)]
pub struct Session(
    Arc<Inner>,
    /// What the hub answered before, for when it cannot be reached.
    Option<Arc<Copies>>,
    /// Whose things it reads instead of those of whoever is signed in, see [`Self::in_an_emergency`].
    Option<Uuid>,
);

/// The name under which the copies remember what the hub says about itself.
const HUB: &str = "hub";

struct Inner {
    line: Line,
    account_key: AccountKey,
    username: String,
    /// The account key, sealed with the code that gets in on this device, if there is one.
    code: Mutex<Option<Bytes>>,
    /// The passkey that they use on this device, if they do.
    passkey: Mutex<Option<Bytes>>,
    /// Whether the hub cannot be reached, as far as somebody has [listened](Session::changes_and_silences).
    is_silent: watch::Sender<bool>,
}

/// What an app stores about a user of this device. Contains secrets, so it belongs in the system's credential store.
///
/// Kept small: Windows allows 2560 bytes.
#[derive(Clone, Serialize, Deserialize)]
pub struct SavedSession {
    addresses: Vec<String>,
    /// Where the hub is found when this device is not at home, if its owner wants that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    place: Option<Place>,
    hub_key: HubKey,
    username: String,
    /// By this the hub recognises the device when the same user signs in again.
    device_key: Bytes,
    /// Missing when it takes the password or the code to get in.
    open: Option<Open>,
    /// The account key, sealed with the code. It takes the hub as well to open it, which only allows a few tries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    code: Option<Bytes>,
    /// The passkey that they use here. Naming it spares them the question which one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    passkey: Option<Bytes>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Open {
    token: String,
    account_key: Bytes,
}

impl SavedSession {
    pub fn username(&self) -> &str {
        &self.username
    }

    pub fn address(&self) -> Option<&str> {
        self.addresses.first().map(String::as_str)
    }

    /// Whether it gets in without the password.
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Whether a code gets in, in place of the password.
    pub fn has_code(&self) -> bool {
        self.code.is_some()
    }

    /// Whether the hub sees both as the same sign-in. A new one of the same device ends the one before.
    pub fn is_same(&self, other: &Self) -> bool {
        let token = |saved: &Self| saved.open.as_ref().map(|open| open.token.clone());
        self.hub_key == other.hub_key && token(self) == token(other)
    }

    /// Leaves out the code, for whoever does not want it any more.
    pub fn without_code(self) -> Self {
        Self { code: None, ..self }
    }

    /// The same after their passkey was refused.
    pub fn without_passkey(self) -> Self {
        Self { passkey: None, ..self }
    }

    /// Leaves out everything that gets in without the password or the code.
    pub fn locked(self) -> Self {
        Self { open: None, ..self }
    }

    pub fn hub_key(&self) -> HubKey {
        self.hub_key
    }

    /// Whether they have used a passkey here.
    pub fn has_passkey(&self) -> bool {
        self.passkey.is_some()
    }

    pub(crate) fn passkey(&self) -> Option<&Bytes> {
        self.passkey.as_ref()
    }

    pub(crate) fn code(&self) -> Option<&Bytes> {
        self.code.as_ref()
    }

    pub(crate) fn whereabouts(&self) -> Result<Whereabouts, Error> {
        let name = AwayKey::of_device(&self.device_key()?);
        Ok(Whereabouts { addresses: self.addresses.clone(), place: self.place.clone(), name: Some(name) })
    }

    pub(crate) fn device_key(&self) -> Result<DeviceKey, Error> {
        DeviceKey::from_bytes(&self.device_key.0).map_err(|_| Error::Protocol)
    }
}

fn copies(account_key: &AccountKey, folder: PathBuf) -> Copies {
    Copies::open(folder, &account_key.derive("saved copies"))
}

/// A credential store does not take much. The hub tells the rest once it is found.
fn small(mut place: Place) -> Place {
    place.addresses.truncate(6);
    place
}

/// How somebody who is signed in shows that it is them, before something about signing in changes.
pub enum ItIsMe {
    Password(String),
    /// Whatever asks them for one of their passkeys.
    Passkey(Arc<dyn Authenticator>),
    /// For somebody who forgot their password. It is used up if they choose another one with it.
    RecoveryCode(String),
}

impl Session {
    /// `code` is what [`choose_code`](Self::choose_code) has left on this device, perhaps some time ago.
    pub(crate) fn new(
        hub: Hub,
        signed_in: SignedIn,
        device_key: DeviceKey,
        account_key: AccountKey,
        code: Option<Bytes>,
    ) -> Self {
        hub.road.follow();
        let inner = Inner {
            line: Line::new(hub, signed_in.token, device_key),
            account_key,
            username: signed_in.me.username,
            code: Mutex::new(code.filter(|_| signed_in.has_code)),
            passkey: Mutex::default(),
            is_silent: watch::Sender::default(),
        };
        Self(Arc::new(inner), None, None)
    }

    pub fn save(&self) -> SavedSession {
        let inner = &self.0;
        let (road, account_key) = (&inner.line.hub().road, inner.account_key.as_bytes().to_vec().into());
        SavedSession {
            addresses: road.addresses(),
            place: road.place().map(small),
            hub_key: road.key(),
            username: inner.username.clone(),
            device_key: inner.line.device_key().as_bytes().to_vec().into(),
            open: Some(Open { token: inner.line.token().into(), account_key }),
            code: self.code().clone(),
            passkey: self.passkey().clone(),
        }
    }

    fn code(&self) -> MutexGuard<'_, Option<Bytes>> {
        self.0.code.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn passkey(&self) -> MutexGuard<'_, Option<Bytes>> {
        self.0.passkey.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Remembers which one it was, unless its name is too long for a credential store.
    pub(crate) fn uses_passkey(&self, credential_id: &Bytes) {
        *self.passkey() = Some(credential_id.clone()).filter(|id| id.0.len() <= 256);
    }

    pub(crate) fn forget_passkey_here(&self) {
        *self.passkey() = None;
    }

    pub(crate) fn uses_passkey_of(&self, saved: &SavedSession) {
        *self.passkey() = saved.passkey.clone();
    }

    /// The passkey that they use on this device. [`save`](Self::save) has something new to say when it changes.
    pub fn passkey_here(&self) -> Option<Bytes> {
        self.passkey().clone()
    }

    /// Reaches the hub again. The next request shows whether it still accepts this device.
    ///
    /// Only for what [is open](SavedSession::is_open). Otherwise see [`Hub::sign_in_again`].
    pub async fn restore(saved: SavedSession) -> Result<Self, Error> {
        let hub = Hub::reach(saved.whereabouts()?, saved.hub_key).await?;
        let session = Self::with_hub(saved, hub)?;
        session.hub().road.follow();
        Ok(session)
    }

    /// The same while the hub cannot be reached, with what is in the folder of its [copies](Self::with_copies). `None` if
    /// there is not enough. Whoever [listens](Self::changes_and_silences) hears when the hub is there again.
    ///
    /// Also only for what [is open](SavedSession::is_open).
    pub fn restore_offline(saved: SavedSession, folder: PathBuf) -> Option<Self> {
        let account_key = AccountKey::from_bytes(&saved.open.as_ref()?.account_key.0).ok()?;
        let copies = copies(&account_key, folder);
        let hub = Hub::remembered(saved.whereabouts().ok()?, saved.hub_key, copies.remembered(HUB)?).ok()?;
        let Self(inner, ..) = Self::with_hub(saved, hub).ok()?;
        let road = inner.line.hub().road.clone();
        road.follow();
        inner.is_silent.send_replace(true);
        // It may be there after all, only not where it was the last time.
        hub_tasks::spawn(async move { road.look().await.map(drop) });
        Some(Self(inner, Some(copies.into()), None))
    }

    fn with_hub(saved: SavedSession, hub: Hub) -> Result<Self, Error> {
        let device_key = saved.device_key()?;
        let open = saved.open.ok_or(Error::Protocol)?;
        let inner = Inner {
            line: Line::new(hub, open.token, device_key),
            account_key: AccountKey::from_bytes(&open.account_key.0).map_err(|_| Error::Protocol)?,
            username: saved.username,
            code: Mutex::new(saved.code),
            passkey: Mutex::new(saved.passkey),
            is_silent: watch::Sender::default(),
        };
        Ok(Self(Arc::new(inner), None, None))
    }

    /// The same session for a person who looks at things. It keeps a sealed copy of what the hub answers in `folder`, and
    /// answers with that while the hub cannot be reached.
    pub fn with_copies(&self, folder: PathBuf) -> Self {
        let copies = Arc::new(copies(self.account_key(), folder));
        let (session, hub) = (Self(self.0.clone(), Some(copies.clone()), None), self.clone());
        std::thread::spawn(move || {
            if let Err(error) = copies.tidy() {
                tracing::warn!(%error, "old copies could not be removed");
            }
            if !hub.is_silent() {
                copies.remember(HUB, hub.hub().info());
            }
        });
        session
    }

    /// The same session for a program that has to know how things are now, so that no answer is better than an old one.
    pub fn without_copies(&self) -> Self {
        Self(self.0.clone(), None, self.2)
    }

    /// The same session, but it reads what is private to `person`, who has chosen whoever is signed in for emergencies.
    /// The hub only answers what goes into a copy of it, and only once they have access.
    pub fn in_an_emergency(&self, person: Uuid) -> Self {
        Self(self.0.clone(), None, Some(person))
    }

    /// When this device got the newest of its copies from the hub. Reads on the disk.
    pub fn copied_at(&self) -> Option<Timestamp> {
        self.1.as_ref()?.newest()
    }

    /// Whether the hub cannot be reached, as far as somebody [listens](Self::changes_and_silences).
    pub fn is_silent(&self) -> bool {
        *self.0.is_silent.borrow()
    }

    pub(crate) fn heard(&self, is_there: bool) {
        self.0.is_silent.send_if_modified(|is_silent| std::mem::replace(is_silent, !is_there) == is_there);
    }

    pub(crate) fn line(&self) -> &Line {
        &self.0.line
    }

    /// Says whenever [`save`](Self::save) has something else to say than before.
    pub fn worth_saving(&self) -> impl Stream<Item = ()> + Send + use<> {
        futures::stream::unfold(self.hub().road.learned(), |mut learned| async move {
            learned.changed().await.ok()?;
            Some(((), learned))
        })
    }

    /// Who gets to the hub when they are not at home.
    pub async fn from_anywhere(&self) -> Result<RemoteAccess, Error> {
        self.get("/hub/away").await
    }

    /// Only for administrators.
    pub async fn set_from_anywhere(&self, who: FromAnywhere) -> Result<(), Error> {
        self.send(Method::PUT, "/hub/away", |request| request.json(&who)).await.map(drop)
    }

    /// How to set up a relay of one's own. Only for administrators.
    pub async fn new_relay(&self) -> Result<NewRelay, Error> {
        self.get("/hub/relay").await
    }

    /// Has the hub use the relay at this address, or the public ones without any. It looks first whether that responds.
    /// Only for administrators.
    pub async fn choose_relay(&self, address: Option<String>) -> Result<(), Error> {
        let choice = ChooseRelay { address };
        self.send(Method::PUT, "/hub/relay", |request| request.json(&choice)).await.map(drop)
    }

    /// The address that leads to the hub from the internet, and how far it is. Only for administrators.
    pub async fn web_address(&self) -> Result<WebAddressSetup, Error> {
        self.get("/hub/web-address").await
    }

    /// Has the hub use another address, or none. Only for administrators.
    pub async fn choose_web_address(&self, from: Option<AddressFrom>) -> Result<(), Error> {
        let choice = ChooseAddress { from };
        self.send(Method::PUT, "/hub/web-address", |request| request.json(&choice)).await.map(drop)
    }

    /// Has the hub look right now whether the address leads there. Only for administrators.
    pub async fn look_at_web_address(&self) -> Result<(), Error> {
        self.send(Method::POST, "/hub/web-address/look", |request| request).await.map(drop)
    }

    pub fn hub(&self) -> &Hub {
        self.0.line.hub()
    }

    pub fn username(&self) -> &str {
        &self.0.username
    }

    /// The root of this user's end-to-end encryption.
    pub fn account_key(&self) -> &AccountKey {
        &self.0.account_key
    }

    /// Seals what a device keeps for this user, so that nobody else who uses it can read it. `purpose` says what it is.
    pub fn locker(&self, purpose: &str) -> Locker {
        Locker::new(&self.account_key().derive(purpose))
    }

    pub async fn me(&self) -> Result<Me, Error> {
        let me: Me = self.get("/me").await?;
        self.hub().road.learn_addresses(&me.addresses);
        Ok(me)
    }

    pub async fn sign_out(&self) -> Result<(), Error> {
        self.send(Method::POST, "/auth/sign-out", |request| request).await.map(drop)
    }

    /// Ends this session, but the device stays one of theirs. The code or a passkey gets in again. See
    /// [`Hub::sign_in_with_code`] and [`Hub::sign_in_with_passkey`].
    pub async fn lock(&self) -> Result<(), Error> {
        self.send(Method::POST, "/auth/lock", |request| request).await.map(drop)
    }

    /// Whether a code gets in on this device.
    pub fn has_code(&self) -> bool {
        self.code().is_some()
    }

    /// From now on this short code gets in on this device as well. Nobody can guess it from what is on the device,
    /// because every try takes the hub, and it only allows a few. [`save`](Self::save) has something new to say then.
    pub async fn choose_code(&self, code: &str) -> Result<(), Error> {
        let (registration, request) = Registration::start(code).map_err(|_| Error::Protocol)?;
        let started: CodeStarted = self.post("/auth/code/start", &CodeStart { request: request.into() }).await?;
        let result = slow(move || registration.finish(&started.response.0)).await?;
        let finish = CodeFinish { upload: result.upload.into() };
        self.send(Method::POST, "/auth/code/finish", |request| request.json(&finish)).await?;
        *self.code() = Some(self.account_key().wrap(&result.export_key).into());
        Ok(())
    }

    pub async fn password_state(&self) -> Result<PasswordState, Error> {
        self.get("/auth/password").await
    }

    /// Only the password gets in again from now on.
    pub async fn forget_code(&self) -> Result<(), Error> {
        self.send(Method::DELETE, "/auth/code", |request| request).await?;
        *self.code() = None;
        Ok(())
    }

    /// Chooses another password. Everything else that gets in stays, unless the others are to be signed out: then only
    /// this device does. Browsers are signed out in any case.
    pub async fn change_password(&self, by: ItIsMe, new: &str, sign_out_others: bool) -> Result<(), Error> {
        // First, so that nobody waits for the rest if it is wrong.
        let proof = self.proof(by).await?;
        let (registration, request) = Registration::start(new).map_err(|_| Error::Protocol)?;
        let request = NewPasswordStart { request: request.into() };
        let started: NewPasswordStarted = self.post("/auth/password/start", &request).await?;
        let result = slow(move || registration.finish(&started.response.0)).await?;
        let finish = NewPasswordFinish {
            proof,
            upload: result.upload.into(),
            wrapped_account_key: self.account_key().wrap(&result.export_key).into(),
            sign_out_others,
            is_strong: is_strong(new, &[self.username()]),
        };
        let sent = self.send(Method::POST, "/auth/password/finish", |request| request.json(&finish)).await;
        sent.map(drop).map_err(Error::about_code)
    }

    pub async fn devices(&self) -> Result<Vec<Device>, Error> {
        self.get("/devices").await
    }

    /// The name stays when that device signs in again.
    pub async fn rename_device(&self, id: Uuid, name: &str) -> Result<(), Error> {
        let name = NewDeviceName { name: name.into() };
        self.send(Method::PUT, &format!("/devices/{id}/name"), |request| request.json(&name)).await.map(drop)
    }

    pub async fn sign_out_device(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/devices/{id}"), |request| request).await.map(drop)
    }

    pub async fn people(&self) -> Result<Vec<PersonSummary>, Error> {
        self.get("/people").await
    }

    pub async fn add_person(&self, name: &str) -> Result<Person, Error> {
        self.post("/people", &NewPerson { name: name.into() }).await
    }

    /// A piece of the map of the world. Whoever wants to see a street gets the whole city, so that nobody learns which
    /// street it is.
    pub async fn map_piece(&self, piece: hub_map::Piece) -> Result<bytes::Bytes, Error> {
        let path = format!("/map/{}/{}/{}", piece.level, piece.x, piece.y);
        Ok(self.send(Method::GET, &path, |request| request).await?.bytes().await?)
    }

    /// The addresses and businesses in one of the squares of [`hub_map::Town::LEVEL`]. They come all at once for the same
    /// reason. `None` if what came is broken.
    pub async fn map_town(&self, square: hub_map::Tile) -> Result<Option<hub_map::Town>, Error> {
        let path = format!("/map/towns/{}/{}", square.x, square.y);
        let packed = self.send(Method::GET, &path, |request| request).await?.bytes().await?;
        Ok(hub_tasks::spawn_blocking(move || hub_map::Town::unpack(&packed)).await.ok().flatten())
    }

    /// Addresses, businesses and towns, the best first. `latitude` and `longitude` are where somebody looks now.
    pub async fn search_map(&self, words: &str, latitude: f64, longitude: f64) -> Result<Vec<MapPlace>, Error> {
        let (latitude, longitude) = (latitude.to_string(), longitude.to_string());
        let query = [("words", words), ("latitude", &latitude), ("longitude", &longitude)];
        read(self.send(Method::GET, "/map/search", |request| request.query(&query)).await?).await
    }

    /// What is at a place: the business with this name, or the nearest address if there is none.
    pub async fn look_at_map(&self, spot: hub_map::Spot, name: &str) -> Result<MapPlace, Error> {
        let (latitude, longitude) = (spot.latitude.to_string(), spot.longitude.to_string());
        let query = [("latitude", latitude.as_str()), ("longitude", &longitude), ("name", name)];
        read(self.send(Method::GET, "/map/at", |request| request.query(&query)).await?).await
    }

    /// Where the places are that people wrote down for something, in the same order.
    pub async fn find_places(&self, places: &FindPlaces) -> Result<Vec<Option<MapPlace>>, Error> {
        read(self.send(Method::POST, "/map/find", |request| request.json(places)).await?).await
    }

    /// The places that the family saved, and those only this person can see.
    pub async fn saved_places(&self) -> Result<Vec<SavedPlace>, Error> {
        self.get("/places").await
    }

    pub async fn save_place(&self, place: &SavePlace) -> Result<SavedPlace, Error> {
        read(self.send(Method::POST, "/places", |request| request.json(place)).await?).await
    }

    /// Shows somewhere on Earth in the world clock or in Weather. The hub saves it if it is not a saved place yet.
    pub async fn show_location(&self, show: &ShowPlace) -> Result<PlaceShown, Error> {
        read(self.send(Method::POST, "/places/shown", |request| request.json(show)).await?).await
    }

    /// Where this person sees a saved place besides the map.
    pub async fn show_place(&self, id: Uuid, shown_in: ShownIn) -> Result<(), Error> {
        self.send(Method::PUT, &format!("/places/{id}/shown"), |request| request.json(&shown_in)).await.map(drop)
    }

    pub async fn change_place(&self, id: Uuid, change: &ChangePlace) -> Result<(), Error> {
        self.send(Method::PUT, &format!("/places/{id}"), |request| request.json(change)).await.map(drop)
    }

    pub async fn remove_place(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/places/{id}"), |request| request).await.map(drop)
    }

    /// Groups of photos in a part of the map.
    pub async fn photos_on_map(&self, area: &MapArea) -> Result<Vec<PhotosThere>, Error> {
        read(self.send(Method::GET, "/photos/map", |request| request.query(area)).await?).await
    }

    /// The newest photos in one of these groups.
    pub async fn photos_from(&self, area: &MapArea) -> Result<Vec<WallPhoto>, Error> {
        read(self.send(Method::GET, "/photos/map/all", |request| request.query(area)).await?).await
    }

    /// Everybody can change their own name, and the name of those they look after.
    pub async fn rename_person(&self, person: Uuid, name: &str) -> Result<(), Error> {
        let new = NewPerson { name: name.into() };
        self.send(Method::PUT, &format!("/people/{person}/name"), |request| request.json(&new)).await.map(drop)
    }

    /// Takes somebody without an account out of the hub, with everything it knows about them.
    pub async fn remove_person(&self, person: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/people/{person}"), |request| request).await.map(drop)
    }

    /// Says who looks after a child, or somebody without an account.
    pub async fn look_after(&self, person: Uuid, carers: Vec<Uuid>) -> Result<(), Error> {
        let new = Carers { people: carers };
        self.send(Method::PUT, &format!("/people/{person}/carers"), |request| request.json(&new)).await.map(drop)
    }

    /// The account of a child is like any other from now on. Only for those who look after them.
    pub async fn hand_over(&self, person: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/people/{person}/carers"), |request| request).await.map(drop)
    }

    /// What a child needs permission for, and what it has asked for. For the child and those who look after them.
    pub async fn child_permissions(&self, person: Uuid) -> Result<ChildPermissions, Error> {
        self.get(&format!("/people/{person}/permissions")).await
    }

    /// Only for those who look after them.
    pub async fn set_child_rule(&self, person: Uuid, area: ChildArea, rule: ChildRule) -> Result<(), Error> {
        let area = serde_json::to_value(area).map_err(|_| Error::Protocol)?;
        let path = format!("/people/{person}/permissions/{}", area.as_str().unwrap_or_default());
        self.send(Method::PUT, &path, |request| request.json(&SetChildRule { rule })).await.map(drop)
    }

    /// Allows or denies what a child has asked for, or changes the answer. Only for those who look after them.
    pub async fn answer_child(&self, person: Uuid, request: Uuid, is_allowed: bool) -> Result<(), Error> {
        let path = format!("/people/{person}/requests/{request}");
        self.send(Method::POST, &path, |request| request.json(&AnswerChild { is_allowed })).await.map(drop)
    }

    /// A child doesn't want any more what it has asked for.
    pub async fn withdraw_request(&self, person: Uuid, request: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/people/{person}/requests/{request}"), |request| request).await.map(drop)
    }

    /// A child asks for permission to chat with these people.
    pub async fn ask_for_contacts(&self, people: &[Address]) -> Result<(), Error> {
        self.send(Method::POST, "/chats/contacts/ask", |request| request.json(people)).await.map(drop)
    }

    /// Makes a link with which a child chooses a new password. Only for those who look after them.
    pub async fn password_link(&self, person: Uuid) -> Result<InviteCreated, Error> {
        self.post(&format!("/people/{person}/password-link"), &()).await
    }

    /// Where a child is signed in. Only for those who look after them.
    pub async fn devices_of(&self, person: Uuid) -> Result<Vec<Device>, Error> {
        self.get(&format!("/people/{person}/devices")).await
    }

    pub async fn sign_out_device_of(&self, person: Uuid, device: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/people/{person}/devices/{device}"), |request| request).await.map(drop)
    }

    /// Makes somebody an administrator, or a member again. Only the owner can.
    pub async fn change_role(&self, person: Uuid, role: Role) -> Result<(), Error> {
        let change = ChangeRole { role };
        self.send(Method::PUT, &format!("/people/{person}/role"), |request| request.json(&change)).await.map(drop)
    }

    /// Nobody can sign in to the account of this person any more, until somebody restores it. Only for administrators.
    pub async fn remove_account(&self, person: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/people/{person}/account"), |request| request).await.map(drop)
    }

    pub async fn restore_account(&self, person: Uuid) -> Result<(), Error> {
        self.send(Method::POST, &format!("/people/{person}/account/restore"), |request| request).await.map(drop)
    }

    /// Deletes an account that was removed 30 days ago or more, with everything that nobody else can see.
    pub async fn delete_account(&self, person: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/people/{person}/account/permanently"), |request| request).await.map(drop)
    }

    /// Who has a picture.
    pub async fn pictures(&self) -> Result<Vec<PersonPicture>, Error> {
        self.get("/people/pictures").await
    }

    /// The picture of a person, a square JPEG.
    pub async fn picture(&self, person: Uuid) -> Result<Vec<u8>, Error> {
        let response = self.send(Method::GET, &format!("/people/{person}/picture"), |request| request).await?;
        Ok(response.bytes().await?.into())
    }

    /// Everybody chooses their own, and whoever looks after somebody without an account chooses for them.
    pub async fn choose_picture(&self, person: Uuid, picture: Vec<u8>) -> Result<(), Error> {
        let picture = bytes::Bytes::from(picture);
        self.send(Method::PUT, &format!("/people/{person}/picture"), |request| request.body(picture.clone())).await?;
        Ok(())
    }

    pub async fn remove_picture(&self, person: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/people/{person}/picture"), |request| request).await?;
        Ok(())
    }

    /// Makes a link with which this person can create an account. Whoever looks after a child goes on doing that.
    pub async fn invite(&self, person: Uuid, is_child: bool) -> Result<InviteCreated, Error> {
        self.post(&format!("/people/{person}/invite"), &NewInvite { is_child }).await
    }

    /// Where the family lives, once the owner has said so.
    pub async fn location(&self) -> Result<Option<Location>, Error> {
        self.get("/home/location").await
    }

    pub async fn set_location(&self, location: &Location) -> Result<(), Error> {
        self.send(Method::PUT, "/home/location", |request| request.json(location)).await.map(drop)
    }

    /// The weather where the family lives, if the owner wants the hub to ask for it.
    pub async fn outside(&self) -> Result<Outside, Error> {
        self.get("/home/weather").await
    }

    /// What it is and will be like at a place in degrees north and east, or at home. `None` when the owner does not want
    /// the hub to ask, when nobody has said where home is, or when the weather service does not answer.
    pub async fn forecast(&self, place: Option<(f64, f64)>) -> Result<Option<Forecast>, Error> {
        let place = place.map(|(latitude, longitude)| [("latitude", latitude), ("longitude", longitude)]);
        read(self.send(Method::GET, "/weather", |request| request.query(&place)).await?).await
    }

    pub async fn allow_weather(&self, allowed: bool) -> Result<(), Error> {
        self.send(Method::PUT, "/home/weather", |request| request.json(&AllowWeather { allowed })).await.map(drop)
    }

    /// Looks up an address, or what is at coordinates such as `59.91, 10.75`.
    pub async fn find_locations(&self, words: &str) -> Result<Vec<Location>, Error> {
        let query = [("search", words)];
        read(self.send(Method::GET, "/locations", |request| request.query(&query)).await?).await
    }

    /// Whether the hub starts with its computer. Only administrators may know, and `None` means that it cannot.
    pub async fn starts_by_itself(&self) -> Result<Option<StartByItself>, Error> {
        self.get("/hub/start-by-itself").await
    }

    pub async fn start_by_itself(&self, on: bool) -> Result<(), Error> {
        let setting = StartByItself { on, needs_administrator: false };
        self.send(Method::PUT, "/hub/start-by-itself", |request| request.json(&setting)).await.map(drop)
    }

    pub async fn rename_hub(&self, name: &str) -> Result<(), Error> {
        let name = NewHubName { name: name.into() };
        self.send(Method::PUT, "/hub/name", |request| request.json(&name)).await.map(drop)
    }

    /// The AI of the home, as the family calls it.
    pub async fn assistant(&self) -> Result<Person, Error> {
        self.get("/assistant").await
    }

    pub async fn name_assistant(&self, name: &str) -> Result<(), Error> {
        let new = NewPerson { name: name.into() };
        self.send(Method::PUT, "/assistant/name", |request| request.json(&new)).await.map(drop)
    }

    pub async fn restore_points(&self) -> Result<Vec<RestorePoint>, Error> {
        self.get("/restore-points").await
    }

    pub async fn create_restore_point(&self, label: &str) -> Result<RestorePoint, Error> {
        self.post("/restore-points", &NewRestorePoint { label: label.into() }).await
    }

    pub async fn delete_restore_point(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/restore-points/{id}"), |request| request).await.map(drop)
    }

    /// Goes back to a restore point. Returns the one that now holds the version it replaced.
    pub async fn go_back_to(&self, restore_point: Uuid) -> Result<RestorePoint, Error> {
        self.post(&format!("/restore-points/{restore_point}/restore"), &()).await
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, Error> {
        read(self.send(Method::GET, path, |request| request).await?).await
    }

    pub async fn post<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize) -> Result<T, Error> {
        read(self.send(Method::POST, path, |request| request.json(body)).await?).await
    }

    pub async fn put<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize) -> Result<T, Error> {
        read(self.send(Method::PUT, path, |request| request.json(body)).await?).await
    }

    /// Sends a signed request and returns the reply if it is a success.
    ///
    /// `build` adds the body and may be called twice: when the hub's nonce has changed, the request is signed and sent
    /// again. That happens at most after a pause of five minutes or when the hub was restarted.
    pub async fn send(
        &self,
        method: Method,
        path: &str,
        build: impl Fn(RequestBuilder) -> RequestBuilder,
    ) -> Result<Response, Error> {
        let question = || Question::new(self.asked(path, &build)?.url(), None);
        let question = self.1.as_ref().filter(|_| method == Method::GET).and_then(|_| question());
        self.or_copy(question, self.send_sized(false, method, path, &build)).await
    }

    /// Asks something that does not fit into an address. It changes nothing on the hub, so the answer may be a copy.
    pub(crate) async fn ask<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize) -> Result<T, Error> {
        let build = |request: RequestBuilder| request.json(body);
        let question = || {
            let asked = self.asked(path, &build)?;
            Question::new(asked.url(), asked.body()?.as_bytes())
        };
        let question = self.1.as_ref().and_then(|_| question());
        read(self.or_copy(question, self.send_sized(false, Method::POST, path, build)).await?).await
    }

    /// The question as it goes to the hub, without a signature.
    fn asked(&self, path: &str, build: impl Fn(RequestBuilder) -> RequestBuilder) -> Option<reqwest::Request> {
        let (http, _) = self.hub().road.now(false);
        build(http.get(url("hub", path))).build().ok()
    }

    /// Keeps the answer, or takes the one that was kept when the hub cannot be reached.
    async fn or_copy(
        &self,
        question: Option<Question>,
        answer: impl Future<Output = Result<Response, Error>>,
    ) -> Result<Response, Error> {
        let (Some(question), Some(copies)) = (question, &self.1) else { return answer.await };
        let question = Arc::new(question);
        let whole = async {
            let answer = answer.await?;
            let (status, headers) = (answer.status(), answer.headers().clone());
            let body = answer.bytes().await?;
            let (question, copies, kept) = (question.clone(), copies.clone(), body.clone());
            spawn_blocking(move || copies.keep(&question, &kept));
            let mut answer = http::Response::new(body);
            (*answer.status_mut(), *answer.headers_mut()) = (status, headers);
            Ok(answer.into())
        };
        let answer = self.unless_silent(whole, |copies| {
            let question = question.clone();
            move || Some(http::Response::new(copies.read(&question)?).into())
        });
        let answer = answer.await;
        // Such as when somebody else deleted it, or does not share it any more.
        if let Err(Error::Refused(problem)) = &answer
            && matches!(problem.code, ProblemCode::NotFound | ProblemCode::NotAllowed)
        {
            let copies = copies.clone();
            spawn_blocking(move || copies.forget(&question));
        }
        answer
    }

    /// What the hub answers, or what `read` finds among the copies when the hub cannot be reached.
    pub(crate) async fn unless_silent<T: Send + 'static, R: FnOnce() -> Option<T> + Send + 'static>(
        &self,
        answer: impl Future<Output = Result<T, Error>>,
        read: impl Fn(Arc<Copies>) -> R,
    ) -> Result<T, Error> {
        let Some(copies) = &self.1 else { return answer.await };
        let copy = async || spawn_blocking(read(copies.clone())).await.ok().flatten();
        let mut is_silent = self.0.is_silent.subscribe();
        let silence = async { is_silent.wait_for(|is_silent| *is_silent).await.map(drop) };
        // Nobody has to wait until a connection is given up when the hub is known to be gone.
        let answer = match select(pin!(answer), pin!(silence)).await {
            Either::Left((answer, _)) => answer,
            Either::Right((_, answer)) => match copy().await {
                Some(copy) => return Ok(copy),
                None => answer.await,
            },
        };
        match answer {
            Err(Error::Unreachable) => copy().await.ok_or(Error::Unreachable),
            answer => answer,
        }
    }

    /// Writes down for later what somebody may want to read while the hub cannot be reached, under a name of its own.
    pub(crate) fn copy<T: Serialize + Send + 'static>(&self, name: &'static str, value: T) {
        if let Some(copies) = self.1.clone() {
            spawn_blocking(move || copies.remember(name, &value));
        }
    }

    /// Something that stays as it is for as long as it has this name: the copy on this device, or else what `ask` brings,
    /// which stays here from then on.
    pub(crate) async fn kept<T: Serialize + DeserializeOwned + Clone + Send + 'static>(
        &self,
        name: String,
        ask: impl Future<Output = Result<T, Error>>,
    ) -> Result<T, Error> {
        let Some(copies) = self.1.clone() else { return ask.await };
        let (here, wanted) = (copies.clone(), name.clone());
        if let Ok(Some(kept)) = spawn_blocking(move || here.remembered(&wanted)).await {
            return Ok(kept);
        }
        let value = ask.await?;
        let kept = value.clone();
        spawn_blocking(move || copies.remember(&name, &kept));
        Ok(value)
    }

    /// The same for a photo and everything else that takes a while to come or go.
    pub(crate) async fn send_large(
        &self,
        method: Method,
        path: &str,
        build: impl Fn(RequestBuilder) -> RequestBuilder,
    ) -> Result<Response, Error> {
        self.send_sized(true, method, path, build).await
    }

    /// The same for a picture, which can also be looked at while the hub cannot be reached.
    pub(crate) async fn get_picture(&self, path: &str) -> Result<Response, Error> {
        let build = |request| request;
        let question = self.1.as_ref().and_then(|_| Question::new(self.asked(path, build)?.url(), None));
        self.or_copy(question, self.send_sized(true, Method::GET, path, build)).await
    }

    async fn send_sized(
        &self,
        is_large: bool,
        method: Method,
        path: &str,
        build: impl Fn(RequestBuilder) -> RequestBuilder,
    ) -> Result<Response, Error> {
        let build = |request: RequestBuilder| match self.2 {
            Some(person) => build(request).header(EMERGENCY_HEADER, person.to_string()),
            None => build(request),
        };
        self.0.line.send(is_large, method, path, build).await
    }
}
