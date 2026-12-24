//! Calls on this device.
//!
//! `hub-call` knows how calls work, `hub-audio` and `hub-video` know microphones and cameras. This puts them together
//! with the network. An app holds a [`Caller`], tells it what the person wants, and draws the [`CallView`]s and
//! pictures that come out.
//!
//! - `engine` is the one thread that decides. Everything else sends it something.
//! - `sound` is about what is heard and `pictures` about what is seen, each on threads of their own.
//!
//! The microphone and the camera are only on while the person is in a call and wants them to be.

#[cfg(windows)]
mod dressing;
mod engine;
#[cfg_attr(not(windows), expect(dead_code, reason = "effects only come where there are cameras"))]
mod pace;
#[cfg(windows)]
mod pictures;
#[cfg(not(windows))]
#[path = "no_pictures.rs"]
mod pictures;
#[cfg_attr(not(windows), expect(dead_code, reason = "pictures only come where there are cameras"))]
mod sizing;
mod sound;
mod tones;

use std::{
    collections::HashMap,
    net::IpAddr,
    path::PathBuf,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering::Relaxed},
        mpsc,
    },
    time::Duration,
};

use hub_call::relay::Wish;

pub use hub_audio::{Choice, microphones, speakers};
pub use hub_call::{
    keys::{Kind, Part},
    ring::{Ending, From, Giving, Stage},
};
pub use hub_looks::{Behind, Look, Scene};
pub use hub_video::{Image, Offer};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, watch};
use uuid::Uuid;
use zeroize::Zeroizing;

use engine::{Engine, Input};

/// What calls need from the chat they happen in. Nothing here may wait.
pub trait Chats: Send + 'static {
    /// Tells all devices in the chat something, sealed. The others give it to [`Caller::hear`].
    fn signal(&self, chat: Uuid, data: Vec<u8>);
    /// The key to a call and the epoch it belongs to, or `None` if this device is not in the chat.
    fn key(&self, chat: Uuid, call: Uuid) -> Option<(u64, Zeroizing<[u8; 32]>)>;
    /// A call that this person began is over.
    fn over(&self, chat: Uuid, video: bool, ending: Ending);

    /// Whether there may be more than one other person in the chat.
    fn is_group(&self, _chat: Uuid) -> bool {
        false
    }

    /// Whether calls in the chat go through the hub from the beginning: those of groups, those with somebody in another
    /// home, and all calls of a device that is not at home. Others go there when the devices do not reach each other.
    fn goes_through_hub(&self, chat: Uuid) -> bool {
        self.is_group(chat) || self.is_away()
    }

    /// Whether this device only gets anywhere through its hub, because it is not at home.
    fn is_away(&self) -> bool {
        false
    }

    /// Asks the hub to let this device into the call of a chat. `answer` gets `None` if that does not work.
    fn enter(&self, _: Entering, answer: Box<dyn FnOnce(Option<Entered>) + Send>) {
        answer(None);
    }

    /// This device is not in a call on the hub any more. If it was the last one of a group, the chat should know of the
    /// call. Between two people, [`Chats::over`] says so.
    fn leave(&self, _chat: Uuid, _video: bool) {}
}

/// What the hub needs to know to let a device into a call.
#[derive(Debug, Clone)]
pub struct Entering {
    pub chat: Uuid,
    /// The number of the call, if there is none yet.
    pub call: Uuid,
    pub video: bool,
    pub part: Part,
    pub terms: serde_json::Value,
    /// This device is in the call already and lost its line.
    pub again: bool,
}

/// The hub let this device in.
#[derive(Debug, Clone)]
pub struct Entered {
    pub chat: Uuid,
    /// The number of the call, which may be another one than asked for.
    pub call: Uuid,
    /// Nobody else is there yet.
    pub is_first: bool,
    pub terms: serde_json::Value,
}

/// Which microphone, speakers and camera to use. `None` is the usual one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Devices {
    pub microphone: Option<String>,
    pub speakers: Option<String>,
    pub camera: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Setup {
    /// Who and where this is.
    pub account: Uuid,
    pub device: Uuid,
    pub devices: Devices,
    /// Uses made-up sound and pictures and opens neither microphone nor camera nor speakers. For trying things.
    pub pretend: bool,
    /// What the made-up camera sees, such as a photo of somebody at a desk. Without it, that is a ball and a head.
    pub pretend_view: Option<PathBuf>,
    /// Only uses these addresses. For tests on one computer.
    pub places: Option<Vec<IpAddr>>,
}

/// Something about a call the person should know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    NoMicrophone,
    /// The settings of the system keep this app from it.
    MicrophoneNotAllowed,
    NoSpeakers,
    NoCamera,
    CameraNotAllowed,
    NoScreen,
    /// The background can't be hidden on this computer, so the camera is off.
    NoEffects,
}

/// How well a call goes.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Quality {
    pub round_trip: Duration,
    /// How long sound waits here before it is played.
    pub waits: Duration,
    /// The share of sound that had to be made up, from 0 to 1.
    pub made_up: f32,
    /// What pictures sent from here may use, in bits a second.
    pub room: u32,
}

/// A call as it is now.
#[derive(Debug, Clone, PartialEq)]
pub struct CallView {
    pub id: Uuid,
    pub chat: Uuid,
    /// The account of the one who called.
    pub by: Uuid,
    pub is_mine: bool,
    pub video: bool,
    pub stage: Stage,
    /// The line is broken, and the devices look for another way.
    pub interrupted: bool,
    /// What this device should give. A camera may still need a moment.
    pub giving: Giving,
    /// Talks although the microphone is off, so nobody hears it.
    pub unheard: bool,
    /// More than one other person may take part.
    pub group: bool,
    /// Who else is in it. While it rings, that is whoever called.
    pub others: Vec<Person>,
    pub trouble: Vec<Trouble>,
    pub quality: Quality,
}

/// Somebody else in a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub account: Uuid,
    /// Somebody can be there with two devices.
    pub device: Uuid,
    /// For [`Place`]. `None` as long as nothing comes from there.
    pub seat: Option<u16>,
    pub giving: Giving,
    /// Says something at the moment.
    pub speaks: bool,
    /// Lost the connection. They may come back in a moment.
    pub lost: bool,
}

/// An emoji that somebody in the call sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reaction {
    /// The device of somebody else, as in [`Person::device`], or `None` if it was this one.
    pub device: Option<Uuid>,
    pub emoji: String,
}

/// Where a picture is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    /// What the person themselves sends, as in a mirror.
    Mine,
    /// The same, for a window in which they choose how they look. Only there while somebody holds a [`Preview`].
    Preview,
    /// The camera or the screen of somebody, by [`Person::seat`].
    Camera(u16),
    Screen(u16),
}

/// The newest picture of each place. `None` when there is none.
type Seen = watch::Sender<Option<Arc<Image>>>;

/// Emoji only matter to whoever looks at the call at that moment. If there are more than this at once, the oldest are
/// left out.
struct Reactions(broadcast::Sender<Reaction>);

impl Default for Reactions {
    fn default() -> Self {
        Self(broadcast::channel(64).0)
    }
}

/// Everything the engine shows.
#[derive(Clone, Default)]
struct Views {
    calls: watch::Sender<Vec<CallView>>,
    reactions: Arc<Reactions>,
    seen: Arc<Mutex<HashMap<Place, Seen>>>,
    /// How large each place is drawn, in pixels.
    drawn: Arc<Mutex<HashMap<Place, (u32, u32)>>>,
    /// How the person wants to look. The camera asks for it with every picture.
    look: Arc<Mutex<Look>>,
    /// How many windows show them themselves, whether they are in a call or not.
    previews: Arc<AtomicUsize>,
    /// Why they don't.
    preview_trouble: watch::Sender<Option<Trouble>>,
}

impl Views {
    fn seen(&self, place: Place) -> Seen {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner).entry(place).or_default().clone()
    }

    #[cfg_attr(not(windows), expect(dead_code, reason = "pictures only come where there are cameras"))]
    fn show(&self, place: Place, picture: Option<Image>) {
        self.seen(place).send_replace(picture.map(Arc::new));
    }

    #[cfg_attr(not(windows), expect(dead_code, reason = "pictures only come where there are cameras"))]
    fn look(&self) -> Look {
        self.look.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn previews(&self) -> bool {
        self.previews.load(Relaxed) > 0
    }

    /// The size of a place, or `None` if nobody said it yet.
    fn drawn(&self, place: Place) -> Option<(u32, u32)> {
        self.drawn.lock().unwrap_or_else(PoisonError::into_inner).get(&place).copied()
    }

    /// The size for a picture of this shape: no larger than it is drawn.
    #[cfg_attr(not(windows), expect(dead_code, reason = "pictures only come where there are cameras"))]
    fn fitting(&self, place: Place, width: u32, height: u32) -> (u32, u32) {
        let (most_wide, most_high) = match self.drawn(place) {
            None | Some((0, _) | (_, 0)) => (1280, 720),
            Some(size) => size,
        };
        let share = f64::min(f64::from(most_wide) / f64::from(width), f64::from(most_high) / f64::from(height)).min(1.);
        ((f64::from(width) * share).round() as u32, (f64::from(height) * share).round() as u32)
    }

    /// What the hub should pass on to this device.
    fn wish(&self, seats: impl Iterator<Item = u16>) -> Wish {
        let mut wish = Wish::default();
        for seat in seats {
            match self.drawn(Place::Camera(seat)) {
                // Before the window has drawn anybody, it is better to have too much.
                None => wish.cameras.push((seat, 720)),
                Some((_, 0)) => {}
                Some((_, height)) => wish.cameras.push((seat, height)),
            }
            if self.drawn(Place::Screen(seat)) != Some((0, 0)) {
                wish.screens.push(seat);
            }
        }
        wish
    }
}

/// The calls of this device. Cheap to clone. When the last one is gone, all calls end.
#[derive(Clone)]
pub struct Caller {
    inputs: Arc<Inputs>,
    views: Views,
}

struct Inputs(mpsc::Sender<Input>);

impl Drop for Inputs {
    fn drop(&mut self) {
        _ = self.0.send(Input::Close);
    }
}

/// Somebody looks at themselves. See [`Caller::preview`].
pub struct Preview(Caller);

impl Drop for Preview {
    fn drop(&mut self) {
        self.0.views.previews.fetch_sub(1, Relaxed);
        self.0.tell(Input::Preview);
    }
}

impl Caller {
    pub fn start(setup: Setup, chats: impl Chats) -> std::io::Result<Self> {
        let (inputs, received) = mpsc::channel();
        let views = Views::default();
        let engine = Engine::new(setup, Box::new(chats), inputs.clone(), views.clone());
        std::thread::Builder::new().name("calls".into()).spawn(move || engine.run(&received))?;
        Ok(Self { inputs: Arc::new(Inputs(inputs)), views })
    }

    fn tell(&self, input: Input) {
        // Only fails if the engine crashed, which it has reported.
        _ = self.inputs.0.send(input);
    }

    /// Calls everybody in a chat, with the camera on or off.
    pub fn call(&self, chat: Uuid, video: bool) {
        self.tell(Input::Call { chat, video });
    }

    /// Lets a call that comes in be heard. Until then it is only shown, because this may be a bad moment.
    pub fn ring(&self, call: Uuid) {
        self.tell(Input::Ring { call });
    }

    /// The hub does not answer. What rings here stops, and rings again if somebody still calls once the hub is back.
    pub fn out_of_touch(&self) {
        self.tell(Input::OutOfTouch);
    }

    pub fn answer(&self, call: Uuid, video: bool) {
        self.tell(Input::Answer { call, video });
    }

    /// Hangs up, gives up calling, or says no.
    pub fn hang_up(&self, call: Uuid) {
        self.tell(Input::HangUp { call });
    }

    pub fn speak(&self, on: bool) {
        self.tell(Input::Speak(on));
    }

    pub fn film(&self, on: bool) {
        self.tell(Input::Film(on));
    }

    /// Shares a screen or a window, one of [`offers`], or stops that.
    pub fn share_screen(&self, screen: Option<String>) {
        self.tell(Input::ShareScreen(screen));
    }

    pub fn use_devices(&self, devices: Devices) {
        self.tell(Input::Use(devices));
    }

    /// Raises the hand of the person, or lowers it.
    pub fn raise_hand(&self, up: bool) {
        self.tell(Input::RaiseHand(up));
    }

    /// Shows everybody in the call an emoji.
    pub fn react(&self, emoji: &str) {
        self.tell(Input::React(emoji.to_owned()));
    }

    /// The emoji that anybody in the call sends from now on, this device included.
    pub fn reactions(&self) -> broadcast::Receiver<Reaction> {
        self.views.reactions.0.subscribe()
    }

    /// From now on, others see the person like this.
    pub fn use_look(&self, look: Look) {
        *self.views.look.lock().unwrap_or_else(PoisonError::into_inner) = look;
        self.tell(Input::Preview);
    }

    /// Shows the person themselves at [`Place::Preview`] for as long as somebody holds what comes back. This turns the
    /// camera on, but nothing of it leaves this device unless there is a call with the camera on.
    pub fn preview(&self) -> Preview {
        self.views.previews.fetch_add(1, Relaxed);
        self.tell(Input::Preview);
        Preview(self.clone())
    }

    /// Why there is nothing at [`Place::Preview`].
    pub fn preview_trouble(&self) -> watch::Receiver<Option<Trouble>> {
        self.views.preview_trouble.subscribe()
    }

    /// Something that [`Chats::signal`] said on another device.
    pub fn hear(&self, from: From, data: &[u8]) {
        match serde_json::from_slice(data) {
            Ok(signal) => self.tell(Input::Heard(from, signal)),
            Err(error) => tracing::debug!("A signal makes no sense: {error}"),
        }
    }

    /// Something changed in the chats, so there may be new keys.
    pub fn look_at_keys(&self) {
        self.tell(Input::Keys);
    }

    /// This device reaches the hub another way than before, such as after it left the house.
    pub fn moved(&self) {
        self.tell(Input::Moved);
    }

    pub fn calls(&self) -> watch::Receiver<Vec<CallView>> {
        self.views.calls.subscribe()
    }

    pub fn pictures(&self, place: Place) -> watch::Receiver<Option<Arc<Image>>> {
        self.views.seen(place).subscribe()
    }

    /// How large a place is drawn, in pixels. Pictures come no larger than that, scaled by the graphics card. In a group,
    /// those that are drawn small need less of the line, and those that are not drawn at all (zero) nothing.
    pub fn drawn_at(&self, place: Place, width: u32, height: u32) {
        self.views.drawn.lock().unwrap_or_else(PoisonError::into_inner).insert(place, (width, height));
    }
}

/// All screens and windows that can be shared.
pub fn offers() -> Vec<Offer> {
    pictures::offers()
}

/// A small picture of one of them, to choose by. Nobody else gets to see it.
pub fn glimpse(id: &str, width: u32, height: u32) -> Option<Image> {
    pictures::glimpse(id, width, height)
}

/// Only looks at names.
pub fn cameras() -> Vec<hub_video::Choice> {
    pictures::cameras()
}
