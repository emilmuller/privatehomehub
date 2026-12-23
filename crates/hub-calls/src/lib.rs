//! Calls on this device.
//!
//! `hub-call` knows how calls work, `hub-audio` and `hub-video` know microphones and cameras. This puts them together
//! with the network. An app holds a [`Caller`], tells it what the person wants, and draws the [`CallView`]s and
//! pictures that come out.
//!
//! - `engine` is the one thread that decides. Everything else sends it something.
//! - `net` is about sockets, `sound` about what is heard, `pictures` about what is seen, each on threads of their own.
//!
//! The microphone and the camera are only on while the person is in a call and wants them to be.

mod engine;
mod net;
#[cfg(windows)]
mod pictures;
#[cfg(not(windows))]
#[path = "no_pictures.rs"]
mod pictures;
mod sound;
mod tones;

use std::{
    net::IpAddr,
    sync::{Arc, mpsc},
    time::Duration,
};

pub use hub_audio::{Choice, microphones, speakers};
pub use hub_call::{
    keys::Kind,
    ring::{Ending, From, Giving, Stage},
};
pub use hub_video::Image;
use tokio::sync::watch;
use uuid::Uuid;
use zeroize::Zeroizing;

use engine::{Engine, Input};
use pictures::Showing;

/// What calls need from the chat they happen in. Nothing here may wait.
pub trait Chats: Send + 'static {
    /// Tells all devices in the chat something, sealed. The others give it to [`Caller::hear`].
    fn signal(&self, chat: Uuid, data: Vec<u8>);
    /// The key to a call and the epoch it belongs to, or `None` if this device is not in the chat.
    fn key(&self, chat: Uuid, call: Uuid) -> Option<(u64, Zeroizing<[u8; 32]>)>;
    /// A call that this person began is over.
    fn over(&self, chat: Uuid, video: bool, ending: Ending);
}

/// Which microphone, speakers and camera to use. `None` is the usual one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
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
    /// What the others get from here, and what comes from them.
    pub giving: Giving,
    pub getting: Giving,
    pub trouble: Vec<Trouble>,
    pub quality: Quality,
}

/// Where a picture is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    /// What the person themselves sends, as in a mirror.
    Mine,
    Camera,
    Screen,
}

/// The newest picture of each place. `None` when there is none.
type Seen = watch::Sender<Option<Arc<Image>>>;

/// Everything the engine shows.
#[derive(Clone, Default)]
struct Views {
    calls: watch::Sender<Vec<CallView>>,
    mine: Seen,
    camera: Seen,
    screen: Seen,
    showing: Arc<Showing>,
}

impl Views {
    fn seen(&self, place: Place) -> &Seen {
        match place {
            Place::Mine => &self.mine,
            Place::Camera => &self.camera,
            Place::Screen => &self.screen,
        }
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

    /// Shares a screen, one of [`screens`], or stops that.
    pub fn share_screen(&self, screen: Option<String>) {
        self.tell(Input::ShareScreen(screen));
    }

    pub fn use_devices(&self, devices: Devices) {
        self.tell(Input::Use(devices));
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

    pub fn calls(&self) -> watch::Receiver<Vec<CallView>> {
        self.views.calls.subscribe()
    }

    pub fn pictures(&self, place: Place) -> watch::Receiver<Option<Arc<Image>>> {
        self.views.seen(place).subscribe()
    }

    /// How large a place is drawn, in pixels. Pictures come no larger than that, scaled by the graphics card.
    pub fn drawn_at(&self, place: Place, width: u32, height: u32) {
        self.views.showing.set(place, width, height);
    }
}

/// All screens that can be shared.
pub fn screens() -> Vec<hub_video::Choice> {
    pictures::screens()
}

/// Only looks at names.
pub fn cameras() -> Vec<hub_video::Choice> {
    pictures::cameras()
}
