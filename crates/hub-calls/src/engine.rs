//! The thread that decides. It never waits for anything but its own inputs, so nothing can hold up the voice.

use std::{
    net::SocketAddr,
    sync::mpsc::{self, RecvTimeoutError},
    time::{Duration, Instant},
};

use hub_audio::Punctual;
use hub_call::{
    budget::Showing,
    keys::{CallKey, Kind, Part, new_part},
    ring::{Act, Call, Ending, From, Giving, Joining, Rings, Says, Signal, Stage},
    talk::{Event, Picture, Talk},
};
use hub_sound::{Frame, SILENCE};
use hub_video::Coding;
use uuid::Uuid;

use crate::{
    CallView, Chats, Devices, Quality, Setup, Trouble, Views,
    net::Sockets,
    pictures::{self, Opening, Sending, Source},
    sound::{Opened, Playing, Saying},
    tones::Tone,
};

#[cfg_attr(not(windows), expect(dead_code, reason = "pictures only come where there are cameras"))]
pub enum Input {
    // From the person
    Call {
        chat: Uuid,
        video: bool,
    },
    Answer {
        call: Uuid,
        video: bool,
    },
    HangUp {
        call: Uuid,
    },
    /// Lets a call be heard that comes in.
    Ring {
        call: Uuid,
    },
    Speak(bool),
    Film(bool),
    ShareScreen(Option<String>),
    Use(Devices),
    Close,
    // From the chats
    Heard(From, Signal),
    Keys,
    // From the threads of a call. Each says for which one, because the last one may be over.
    Arrived {
        from: SocketAddr,
        to: SocketAddr,
        data: Box<[u8]>,
    },
    Opened(Opened),
    Said(Uuid, Box<Frame>),
    Shown(Uuid, Kind, Picture),
    /// How many bits a second a camera or screen would use if it could.
    Wants(Uuid, Kind, u32),
    NoPictures(Uuid, Kind, Trouble),
    /// A picture that arrived does not open.
    Broken(Uuid, Kind),
}

/// Sound is looked after this often, and all the rest at least so often too.
const OFTEN: Duration = Duration::from_millis(5);
/// While nobody has answered, only the tone and the time matter.
const SELDOM: Duration = Duration::from_millis(20);
/// How often to tell the app how well it goes.
const TELL: Duration = Duration::from_millis(500);
/// How long two devices look for each other again after the line broke.
const PATIENCE: Duration = Duration::from_secs(30);
/// How much sound may wait before pictures wait for it as well. People do not notice less than that.
const TOGETHER: Duration = Duration::from_millis(70);
/// The bits a second a camera is likely to want, until it says so itself.
const EXPECTED: u32 = 8_000_000;

/// The call this device is in, or is trying to get into.
struct Going {
    call: Uuid,
    chat: Uuid,
    epoch: u64,
    talk: Talk,
    sockets: Sockets,
    until: Instant,
    saying: Saying,
    speaks: bool,
    /// What the other side can open. Empty until it has answered.
    theirs: Vec<Coding>,
    camera: Option<Sending>,
    screen: Option<Sending>,
    wants_camera: bool,
    wants_screen: Option<String>,
    showing: Showing,
    opening: Option<Opening>,
    connected: bool,
    interrupted: Option<Instant>,
    told: Giving,
    trouble: Vec<Trouble>,
}

impl Going {
    fn giving(&self) -> Giving {
        Giving { voice: self.speaks, camera: self.camera.is_some(), screen: self.screen.is_some() }
    }

    fn sending(&mut self, kind: Kind) -> Option<&mut Option<Sending>> {
        match kind {
            Kind::Camera => Some(&mut self.camera),
            Kind::Screen => Some(&mut self.screen),
            _ => None,
        }
    }

    /// Something else went wrong, or a new try begins.
    fn note(&mut self, gone: &[Trouble], new: Option<Trouble>) {
        self.trouble.retain(|trouble| !gone.contains(trouble) && Some(*trouble) != new);
        self.trouble.extend(new);
    }
}

pub struct Engine {
    setup: Setup,
    chats: Box<dyn Chats>,
    inputs: mpsc::Sender<Input>,
    views: Views,
    rings: Rings,
    /// The calls that may be heard while they ring here.
    loud: Vec<Uuid>,
    going: Option<Going>,
    playing: Playing,
    no_speakers: bool,
    next_tell: Instant,
    /// Asks the system to wake this thread in time, while there is a call.
    punctual: Option<Punctual>,
}

impl Engine {
    pub fn new(setup: Setup, chats: Box<dyn Chats>, inputs: mpsc::Sender<Input>, views: Views) -> Self {
        let rings = Rings::new(setup.account, setup.device);
        let (playing, next_tell) = (Playing::new(), Instant::now());
        Self {
            setup,
            chats,
            inputs,
            views,
            rings,
            loud: Vec::new(),
            going: None,
            playing,
            no_speakers: false,
            next_tell,
            punctual: None,
        }
    }

    pub fn run(mut self, received: &mpsc::Receiver<Input>) {
        pictures::warm_up();
        loop {
            let first = match self.next(Instant::now()) {
                None => received.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(wait) => received.recv_timeout(wait),
            };
            let first = match first {
                Ok(input) => Some(input),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            // Everything that is there, but not forever.
            for input in first.into_iter().chain(received.try_iter().take(500)) {
                if matches!(input, Input::Close) {
                    let calls: Vec<Uuid> = self.rings.active().map(|call| call.id).into_iter().collect();
                    calls.into_iter().for_each(|call| self.hang_up(Instant::now(), call));
                    self.show(Instant::now());
                    return;
                }
                self.take(Instant::now(), input);
            }
            self.work(Instant::now());
        }
    }

    /// How long nothing has to be done, unless something comes. `None` is forever.
    fn next(&self, now: Instant) -> Option<Duration> {
        if self.rings.calls().is_empty() && self.going.is_none() {
            return None;
        }
        let Some(going) = &self.going else { return Some(SELDOM) };
        let next = (now + OFTEN).min(going.until).min(going.saying.next().max(now));
        Some(next.saturating_duration_since(now))
    }

    fn take(&mut self, now: Instant, input: Input) {
        match input {
            Input::Call { chat, video } => self.call(now, chat, video),
            Input::Answer { call, video } => self.answer(now, call, video),
            Input::HangUp { call } => self.hang_up(now, call),
            Input::Heard(from, signal) => {
                let acts = self.rings.hear(now, from, signal);
                self.act(now, acts);
                self.show(now);
            }
            Input::Keys => self.renew(now),
            Input::Ring { call } => self.loud.push(call),
            Input::Use(devices) => self.use_devices(devices),
            Input::Opened(Opened::Speakers(speakers)) => {
                self.no_speakers = self.playing.opened(speakers).is_some();
                self.show(now);
            }
            Input::Opened(Opened::Microphone(call, microphone)) => {
                // If the call is over by now, the microphone goes off again right here.
                if let Some(going) = self.going_in(call) {
                    let trouble = going.saying.opened(microphone);
                    going.note(&[Trouble::NoMicrophone, Trouble::MicrophoneNotAllowed], trouble);
                    self.show(now);
                }
            }
            Input::Close => {}
            input => {
                if let Some(going) = &mut self.going
                    && let Err(error) = take_part(going, now, input)
                {
                    tracing::debug!("Something in a call went wrong: {error}");
                }
            }
        }
    }

    fn going_in(&mut self, call: Uuid) -> Option<&mut Going> {
        self.going.as_mut().filter(|going| going.call == call)
    }

    // Beginning and ending

    /// Gets everything ready that a call needs, and says how to reach this device.
    fn prepare(&mut self, now: Instant, call: Uuid, chat: Uuid, video: bool, calls: bool) -> Option<(Going, Joining)> {
        let Some((epoch, secret)) = self.chats.key(chat, call) else {
            tracing::warn!("There is no key for a call in {chat}");
            return None;
        };
        let sockets = Sockets::open(self.setup.places.as_deref(), &self.inputs);
        let part: Part = new_part();
        let mut talk = match Talk::new(now, part, CallKey::new(epoch, *secret), &sockets.places(), calls) {
            Ok(talk) => talk,
            Err(error) => {
                tracing::error!("There cannot be a call: {error}");
                return None;
            }
        };
        // The line looks for room as soon as it is there, while the camera still gets ready.
        let showing = Showing { camera: if video { EXPECTED } else { 0 }, screen: 0 };
        talk.show(showing);
        let joining = Joining { part, terms: talk.terms(), opens: pictures::opens() };
        let mut saying = Saying::new(now, call, self.setup.pretend);
        saying.open(&self.setup.devices, &self.inputs);
        let going = Going {
            call,
            chat,
            epoch,
            talk,
            sockets,
            until: now,
            saying,
            speaks: true,
            theirs: Vec::new(),
            camera: None,
            screen: None,
            wants_camera: video,
            wants_screen: None,
            showing,
            opening: None,
            connected: false,
            interrupted: None,
            told: Giving::default(),
            trouble: Vec::new(),
        };
        Some((going, joining))
    }

    fn call(&mut self, now: Instant, chat: Uuid, video: bool) {
        // Pressing twice is no reason to begin again.
        if self.rings.active().is_some_and(|call| call.chat == chat) {
            return;
        }
        let id = Uuid::new_v4();
        let Some((going, joining)) = self.prepare(now, id, chat, video, true) else { return };
        self.replace(going);
        let acts = self.rings.call(now, id, chat, video, joining);
        self.act(now, acts);
        self.show(now);
    }

    fn answer(&mut self, now: Instant, call: Uuid, video: bool) {
        let ringing = self.rings.calls().iter().find(|it| it.id == call && it.stage == Stage::Ringing);
        let Some(chat) = ringing.map(|call| call.chat) else { return };
        let Some((going, joining)) = self.prepare(now, call, chat, video, false) else { return };
        self.replace(going);
        let acts = self.rings.answer(now, call, joining);
        self.act(now, acts);
        self.show(now);
    }

    fn hang_up(&mut self, now: Instant, call: Uuid) {
        let acts = self.rings.hang_up(now, call);
        self.act(now, acts);
        self.show(now);
    }

    fn replace(&mut self, going: Going) {
        self.playing.stop_voice();
        self.going = Some(going);
    }

    fn act(&mut self, now: Instant, acts: Vec<Act>) {
        for act in acts {
            match act {
                Act::Send { chat, signal } => self.signal(chat, &signal),
                Act::Agree { call, theirs } => {
                    let (inputs, views) = (self.inputs.clone(), self.views.clone());
                    let Some(going) = self.going_in(call) else { continue };
                    if let Err(error) = going.talk.agree(&theirs.terms, theirs.part) {
                        // Ends by itself, because the devices will not find each other.
                        tracing::warn!("The other device cannot be reached: {error}");
                    }
                    going.theirs = theirs.opens;
                    going.opening = Some(Opening::start(call, &inputs, &views));
                    going.until = now;
                    self.start_pictures();
                }
                Act::Meet { call } => {
                    let video = self.going.as_ref().is_some_and(|going| going.wants_camera);
                    self.answer(now, call, video);
                }
                Act::End { call, ending } => self.end(&call, ending),
            }
        }
    }

    fn end(&mut self, call: &Call, ending: Ending) {
        if self.going_in(call.id).is_some() {
            // Closes the microphone, the camera and the sockets.
            self.going = None;
            self.playing.stop_voice();
        }
        if call.mine && ending != Ending::Elsewhere {
            self.chats.over(call.chat, call.video, ending);
        }
    }

    fn signal(&self, chat: Uuid, signal: &Signal) {
        self.chats.signal(chat, serde_json::to_vec(signal).expect("plain data"));
    }

    /// Somebody came to the chat or left it, so there is a new key.
    fn renew(&mut self, now: Instant) {
        let Some(going) = &mut self.going else { return };
        match self.chats.key(going.chat, going.call) {
            Some((epoch, secret)) if epoch != going.epoch => {
                going.epoch = epoch;
                going.talk.renew(now, CallKey::new(epoch, *secret));
            }
            _ => {}
        }
    }

    fn use_devices(&mut self, devices: Devices) {
        let before = std::mem::replace(&mut self.setup.devices, devices);
        let now = &self.setup.devices;
        if before.speakers != now.speakers {
            self.playing.close();
        }
        if let Some(going) = &mut self.going {
            if (&before.microphone, &before.speakers) != (&now.microphone, &now.speakers) {
                going.saying.open(now, &self.inputs);
            }
            if before.camera != now.camera {
                going.camera = None;
            }
        }
        self.start_pictures();
    }

    /// Turns on what the person wants the other side to see.
    fn start_pictures(&mut self) {
        let Some(going) = &mut self.going else { return };
        // Before somebody has answered, the camera is on for the person themselves, and nothing leaves this device.
        let (call, joined) = (going.call, going.talk.joined());
        let start = |kind, source, theirs: &[Coding]| {
            Sending::start(call, kind, source, joined, theirs, &self.inputs, &self.views)
        };
        let source = |real| if self.setup.pretend { Source::Pretend } else { real };
        let is_agreed = going.opening.is_some();
        if going.camera.is_none() && going.wants_camera && is_agreed {
            going.note(&[Trouble::NoCamera, Trouble::CameraNotAllowed], None);
            going.camera =
                Some(start(Kind::Camera, source(Source::Camera(self.setup.devices.camera.clone())), &going.theirs));
        }
        if going.screen.is_none()
            && is_agreed
            && let Some(screen) = going.wants_screen.clone()
        {
            going.note(&[Trouble::NoScreen], None);
            going.screen = Some(start(Kind::Screen, source(Source::Screen(screen)), &going.theirs));
        }
    }

    // Working

    fn work(&mut self, now: Instant) {
        let acts = self.rings.tick(now);
        if !acts.is_empty() {
            self.act(now, acts);
            self.show(now);
        }
        self.sound(now);
        if let Some(call) = self.step(now) {
            self.hang_up(now, call);
        }
        self.start_pictures();
        self.tell_giving();
        let is_active = self.going.is_some();
        if is_active != self.punctual.is_some() {
            self.punctual = is_active.then(Punctual::new);
        }
        if now >= self.next_tell && !self.rings.calls().is_empty() {
            self.next_tell = now + TELL;
            self.show(now);
        }
    }

    fn sound(&mut self, now: Instant) {
        if self.rings.calls().is_empty() {
            self.playing.close();
            self.loud.clear();
            return;
        }
        if !self.setup.pretend && !self.no_speakers {
            self.playing.need(&self.setup.devices, &self.inputs);
        }
        let tone = match self.rings.active().map(|call| call.stage) {
            // Somebody who talks should see that another one calls, and not hear it over the voice.
            Some(Stage::Calling) => Some(Tone::Calling),
            Some(_) => None,
            None => self.rings.calls().iter().any(|call| self.loud.contains(&call.id)).then_some(Tone::Ringing),
        };
        self.playing.ring(tone.filter(|_| self.playing.is_open()));
        let Some(going) = &mut self.going else { return };
        if going.saying.is_broken() {
            going.saying.open(&self.setup.devices, &self.inputs);
        }
        while let Some(sound) = going.saying.instead(now) {
            let sound = if going.speaks { sound } else { SILENCE };
            if let Err(error) = going.talk.say(now, &sound) {
                tracing::debug!("Nothing could be said: {error}");
                break;
            }
        }
        if going.connected {
            self.playing.play(now, || going.talk.hear());
        }
    }

    /// Moves the call on. Returns it if it cannot go on.
    fn step(&mut self, now: Instant) -> Option<Uuid> {
        let going = self.going.as_mut()?;
        // Before anybody has answered, there is nobody to look for.
        going.opening.as_ref()?;
        if going.until <= now
            && let Err(error) = going.talk.tick(now)
        {
            tracing::warn!("A call broke: {error}");
            return Some(going.call);
        }
        let mut changed = false;
        loop {
            let event = match going.talk.step(now) {
                Ok(event) => event,
                Err(error) => {
                    tracing::warn!("A call broke: {error}");
                    return Some(going.call);
                }
            };
            match event {
                Event::Wait(until) => {
                    going.until = until;
                    break;
                }
                Event::Transmit { from, to, data } => going.sockets.send(from, to, &data),
                Event::Connected => {
                    self.rings.connected(now, going.call);
                    (going.connected, going.interrupted, changed) = (true, None, true);
                    going.camera.iter().chain(&going.screen).for_each(Sending::want_whole);
                }
                Event::Interrupted => (going.interrupted, changed) = (Some(now), true),
                Event::Picture(kind, picture) => {
                    let waits = Duration::from_millis(going.talk.hearing().waits.into());
                    if let Some(opening) = &going.opening {
                        opening.open(kind, picture, waits.saturating_sub(TOGETHER).min(PATIENCE / 100));
                    }
                }
                Event::Split(_) => {}
                Event::WholeWanted(kind) => {
                    if let Some(Some(sending)) = going.sending(kind) {
                        sending.want_whole();
                    }
                }
            }
        }
        let split = going.talk.split();
        for (kind, bits) in [(Kind::Camera, split.camera), (Kind::Screen, split.screen)] {
            let room = going.talk.has_room(now, kind);
            if let Some(Some(sending)) = going.sending(kind) {
                sending.tune(bits, room);
            }
        }
        let is_lost = going.interrupted.is_some_and(|since| now >= since + PATIENCE);
        let call = going.call;
        if changed {
            self.show(now);
        }
        is_lost.then_some(call)
    }

    /// Says what others get to hear and see, whenever that changes.
    fn tell_giving(&mut self) {
        let Some(going) = &mut self.going else { return };
        let giving = going.giving();
        if going.connected && giving != going.told {
            going.told = giving;
            let signal = Signal { call: going.call, says: Says::Giving(giving) };
            let chat = going.chat;
            self.signal(chat, &signal);
            self.show(Instant::now());
        }
    }

    fn show(&mut self, _: Instant) {
        let view = |call: &Call| {
            let going = self.going.as_ref().filter(|going| going.call == call.id);
            let mut trouble = going.map(|going| going.trouble.clone()).unwrap_or_default();
            trouble.extend(self.no_speakers.then_some(Trouble::NoSpeakers));
            let quality = going.filter(|going| going.connected).map(|going| {
                let (hearing, split) = (going.talk.hearing(), going.talk.split());
                Quality {
                    round_trip: going.talk.round_trip(),
                    waits: Duration::from_millis(hearing.waits.into()),
                    made_up: hearing.made_up,
                    room: split.camera + split.screen,
                }
            });
            CallView {
                id: call.id,
                chat: call.chat,
                by: call.by,
                is_mine: call.mine,
                video: call.video,
                stage: call.stage,
                interrupted: going.is_some_and(|going| going.interrupted.is_some()),
                giving: going.map(Going::giving).unwrap_or_default(),
                getting: call.theirs,
                trouble,
                quality: quality.unwrap_or_default(),
            }
        };
        let calls: Vec<CallView> = self.rings.calls().iter().map(view).collect();
        self.views.calls.send_if_modified(|shown| {
            let is_new = *shown != calls;
            *shown = calls;
            is_new
        });
    }
}

/// What only concerns the call that is going on.
fn take_part(going: &mut Going, now: Instant, input: Input) -> hub_call::Result<()> {
    match input {
        Input::Arrived { from, to, data } => going.talk.arrived(now, from, to, &data)?,
        Input::Said(call, sound) if call == going.call => {
            going.saying.heard(now);
            going.talk.say(now, if going.speaks { &sound } else { &SILENCE })?;
        }
        Input::Shown(call, kind, picture) if call == going.call => going.talk.picture(now, kind, &picture)?,
        Input::Wants(call, kind, bits) if call == going.call => {
            match kind {
                Kind::Camera => going.showing.camera = bits,
                Kind::Screen => going.showing.screen = bits,
                _ => {}
            }
            going.talk.show(going.showing);
        }
        Input::NoPictures(call, kind, trouble) if call == going.call => {
            match kind {
                Kind::Screen => (going.screen, going.wants_screen, going.showing.screen) = (None, None, 0),
                _ => (going.camera, going.wants_camera, going.showing.camera) = (None, false, 0),
            }
            going.talk.show(going.showing);
            going.note(&[], Some(trouble));
        }
        Input::Broken(call, kind) if call == going.call => going.talk.broken(kind),
        Input::Speak(on) => going.speaks = on,
        Input::Film(on) => {
            going.wants_camera = on;
            if !on {
                going.camera = None;
            }
            if !on || going.camera.is_none() {
                going.showing.camera = if on { EXPECTED } else { 0 };
                going.talk.show(going.showing);
            }
        }
        Input::ShareScreen(screen) => {
            // Another screen than before begins anew.
            (going.screen, going.showing.screen, going.wants_screen) = (None, 0, screen);
            going.talk.show(going.showing);
        }
        _ => {}
    }
    Ok(())
}
