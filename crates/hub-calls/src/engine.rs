//! The thread that decides. It never waits for anything but its own inputs, so nothing can hold up the voice.

use std::{
    collections::{BTreeSet, HashMap},
    net::SocketAddr,
    sync::mpsc::{self, RecvTimeoutError},
    time::{Duration, Instant},
};

use hub_audio::{Pair, Plays};
use hub_call::{
    budget::Showing,
    guests::{Guest, Hosting},
    keys::{CallKey, Kind, Part, new_part},
    ring::{Act, Call, Ending, From, Giving, Here, Joining, Rings, Says, Signal, Stage},
    talk::{Event, Picture, Talk},
};
use hub_sockets::{Punctual, Sockets};
use hub_sound::{Frame, SILENCE, Stereo, Wanted};
use hub_video::{Coding, Offer};
use uuid::Uuid;

use crate::{
    CallView, Chats, Devices, Entered, Entering, Person, Present, Quality, Setup, ToGuest, Trouble, Views,
    pictures::{self, Opening, Sending, Source},
    sound::{Along, Looking, Opened, Playing, Saying},
    tones::{KNOCK_LASTS, Tone},
};

#[cfg_attr(not(windows), expect(dead_code, reason = "pictures only come where there are cameras"))]
pub enum Input {
    // From the person
    Call {
        chat: Uuid,
        video: bool,
    },
    Meet {
        chat: Uuid,
        video: bool,
    },
    Answer {
        call: Uuid,
        video: bool,
    },
    /// Lets a guest in, or removes them.
    Decide {
        guest: Uuid,
        is_in: bool,
    },
    HangUp {
        call: Uuid,
    },
    /// Lets a call be heard that comes in.
    Ring {
        call: Uuid,
    },
    /// Lets it be heard that a guest asks to join.
    Knock,
    /// The hub is gone, so nobody hears what others say.
    OutOfTouch,
    Speak(bool),
    Film(bool),
    Share(Option<Offer>),
    Use(Devices),
    /// The person wants to see themselves, or does not any more, or looks different now.
    Preview,
    Close,
    // From the chats
    Heard(From, Signal),
    Keys,
    Moved,
    /// What the hub says about going into a call there, by the number of the try. `None` if it did not work.
    Entered(Uuid, Option<Entered>),
    /// Who came to a chat with a link.
    Guests(Uuid, Vec<Guest>),
    /// The hub could not be told something for this guest of a call.
    NotTold(Uuid, Uuid),
    // From the threads of a call. Each says for which one, because the last one may be over.
    Arrived {
        from: SocketAddr,
        to: SocketAddr,
        data: Box<[u8]>,
    },
    Opened(Opened),
    /// The microphone and the speakers that should be in use.
    Connected(Pair),
    Said(Uuid, Box<Frame>),
    /// What this computer plays, for the others.
    Plays(Uuid, Box<Stereo>),
    Shown(Uuid, Kind, Picture),
    /// How many bits a second a camera or screen would use if it could.
    Wants(Uuid, Kind, u32),
    /// A camera, a screen or its sound is off now. Without a trouble, the person knows why.
    NoPictures(Uuid, Kind, Option<Trouble>),
    /// A picture that arrived does not open.
    Broken(Uuid, u16, Kind),
}

/// All that can be wrong with the own camera.
const CAMERA_TROUBLES: [Trouble; 4] =
    [Trouble::NoCamera, Trouble::CameraBusy, Trouble::CameraNotAllowed, Trouble::NoEffects];
/// Sound is looked after this often, and all the rest at least so often too.
const OFTEN: Duration = Duration::from_millis(5);
/// While nobody has answered, only the tone and the time matter.
const SELDOM: Duration = Duration::from_millis(20);
/// How often to tell the app how well it goes.
const TELL: Duration = Duration::from_millis(500);
/// How long two devices look for each other again after the line broke.
const PATIENCE: Duration = Duration::from_secs(30);
/// A new chat is there after a moment. If it takes longer than this, whoever wanted to call does not expect it any more.
const EARLY: Duration = Duration::from_secs(10);
/// After this long without a line, it is worth trying another way, and again after each of those pauses.
const ANEW: Duration = Duration::from_secs(1);
const NEXT_TRY: Duration = Duration::from_secs(5);
/// How long nobody else is in the call of a group before it ends.
const ALONE: Duration = Duration::from_secs(8);
/// The same in a meeting that others have yet to join, or can join with a link. It has an end, so that nobody forgets
/// that the camera is on.
const WAITS: Duration = Duration::from_secs(30 * 60);
/// The bits a second a camera is likely to want, until it says so itself.
const EXPECTED: u32 = 8_000_000;

/// The call this device is in, or is trying to get into.
struct Going {
    /// What the threads that belong to this call name it by.
    token: Uuid,
    call: Uuid,
    chat: Uuid,
    epoch: u64,
    video: bool,
    /// Set in a group and wherever else everybody talks through the hub.
    group: Option<Group>,
    part: Part,
    talk: Talk,
    sockets: Sockets,
    until: Instant,
    saying: Saying,
    speaks: bool,
    /// What all others can open. Empty until somebody has answered.
    theirs: Vec<Coding>,
    camera: Option<Sending>,
    screen: Option<Sending>,
    /// What others hear along with the screen.
    along: Option<(Plays, Along)>,
    wants_camera: bool,
    wants_screen: Option<Offer>,
    showing: Showing,
    /// In a group, who had a seat last.
    sitting: Vec<(u16, Part)>,
    /// By seat.
    openings: HashMap<u16, Opening>,
    /// Whether it is clear how to reach the others.
    agreed: bool,
    connected: bool,
    interrupted: Option<Instant>,
    /// When to try another way, if the line does not come back.
    next_try: Instant,
    told: Giving,
    /// The seats of those who say something at the moment.
    speaking: Vec<u16>,
    trouble: Vec<Trouble>,
}

#[derive(Default)]
struct Group {
    /// The hub knows that this device is there.
    is_in: bool,
    /// Since when nobody else is.
    alone: Option<Instant>,
    /// Somebody else has been there.
    met: bool,
    /// The last time this device asked to be let in. What the hub said to earlier ones does not matter any more.
    asked: Uuid,
    hosting: Hosting<Vec<Present>>,
}

impl Going {
    /// Whether the others hear only voices or everything.
    fn want(&mut self, wanted: Wanted) {
        self.saying.want(wanted);
        if let Err(error) = self.talk.want(wanted) {
            tracing::warn!("Sound goes on as it was: {error}");
        }
    }

    fn giving(&self) -> Giving {
        Giving { voice: self.speaks, camera: self.camera.is_some(), screen: self.screen.is_some() }
    }

    /// What the person wants to give, which they see on the buttons.
    fn meant(&self) -> Giving {
        Giving { voice: self.speaks, camera: self.wants_camera, screen: self.wants_screen.is_some() }
    }

    /// Begins to share something, or stops. Something else than before begins anew.
    fn share(&mut self, offer: Option<Offer>) {
        (self.screen, self.showing.screen, self.wants_screen) = (None, 0, offer);
    }

    /// The sound that belongs to what others see: that of the whole computer, or only that of one app.
    fn plays(&self) -> Option<Plays> {
        self.screen.as_ref()?;
        let shared = self.wants_screen.as_ref()?;
        if shared.is_window { shared.program.map(Plays::Program) } else { Some(Plays::AllOthers) }
    }

    fn sending(&mut self, kind: Kind) -> Option<&mut Option<Sending>> {
        match kind {
            // Both sizes come from one camera.
            Kind::Camera | Kind::Small => Some(&mut self.camera),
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
    /// A call in a chat that the hub does not know yet, because it was only just started, and since when it waits.
    early: Option<(Instant, Input)>,
    /// When a guest asked to join, as long as that is still heard.
    knocked: Option<Instant>,
    going: Option<Going>,
    /// The camera while the person only looks at themselves.
    preview: Option<Sending>,
    playing: Playing,
    no_speakers: bool,
    next_tell: Instant,
    /// Asks the system to wake this thread in time, while there is a call.
    punctual: Option<Punctual>,
    looking: Option<Looking>,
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
            early: None,
            knocked: None,
            going: None,
            preview: None,
            playing,
            no_speakers: false,
            next_tell,
            punctual: None,
            looking: None,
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
        if self.rings.calls().is_empty() && self.going.is_none() && self.knocked.is_none() {
            return None;
        }
        let Some(going) = &self.going else { return Some(SELDOM) };
        let next = (now + OFTEN).min(going.until).min(going.saying.next().max(now));
        Some(next.saturating_duration_since(now))
    }

    fn take(&mut self, now: Instant, input: Input) {
        match input {
            Input::Call { chat, .. } | Input::Meet { chat, .. } if !self.has_key(chat) => {
                tracing::debug!("There is no key for a call in {chat} yet");
                self.early = Some((now, input));
            }
            Input::Call { chat, video } => self.call(now, chat, video),
            Input::Meet { chat, video } => self.meet_in(now, chat, video),
            Input::Answer { call, video } => self.answer(now, call, video),
            Input::Guests(chat, guests) => self.guests(now, chat, guests),
            Input::Decide { guest, is_in } => self.decide(now, guest, is_in),
            Input::NotTold(call, guest) => {
                if let Some(group) = self.going_in(call).and_then(|going| going.group.as_mut()) {
                    group.hosting.failed(guest);
                }
            }
            Input::HangUp { call } => self.hang_up(now, call),
            Input::Heard(from, signal) => {
                let acts = self.rings.hear(now, from, signal);
                self.act(now, acts);
                self.meet();
                self.show(now);
            }
            Input::Keys => {
                self.renew(now);
                self.begin_early(now);
            }
            Input::Moved => self.moved(now),
            Input::Entered(asked, entered) => self.entered(now, asked, entered),
            Input::Ring { call } => self.loud.push(call),
            Input::Knock => self.knocked = Some(now),
            Input::OutOfTouch => {
                let acts = self.rings.out_of_touch();
                self.act(now, acts);
                self.show(now);
            }
            Input::Use(devices) => self.use_devices(devices),
            Input::Opened(Opened::Speakers(speakers)) => {
                self.no_speakers = self.playing.opened(speakers).is_some();
                self.show(now);
            }
            Input::Opened(Opened::Microphone(call, microphone)) => {
                // If the call is over by now, the microphone goes off again right here.
                if let Some(going) = self.going.as_mut().filter(|going| going.token == call) {
                    let trouble = going.saying.opened(microphone);
                    going.note(&[Trouble::NoMicrophone, Trouble::MicrophoneNotAllowed], trouble);
                    self.show(now);
                }
            }
            Input::Preview => {
                // Worth another try, because something about it has changed.
                if self.views.preview_trouble.send_replace(None).is_some() {
                    self.preview = None;
                }
            }
            Input::NoPictures(call, _, trouble) if call.is_nil() => {
                self.views.preview_trouble.send_replace(trouble.filter(|_| self.preview.is_some()));
            }
            Input::Connected(pair) => self.follow_devices(&pair),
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

    fn has_key(&self, chat: Uuid) -> bool {
        self.chats.key(chat, Uuid::nil()).is_some()
    }

    /// Begins what had to wait for a new chat.
    fn begin_early(&mut self, now: Instant) {
        self.early = self.early.take().filter(|(since, _)| now.duration_since(*since) < EARLY);
        let chat = match &self.early {
            Some((_, Input::Call { chat, .. } | Input::Meet { chat, .. })) => *chat,
            _ => return,
        };
        if self.has_key(chat)
            && let Some((_, input)) = self.early.take()
        {
            self.take(now, input);
        }
    }

    fn going_in(&mut self, call: Uuid) -> Option<&mut Going> {
        self.going.as_mut().filter(|going| going.call == call)
    }

    // Beginning and ending

    fn open_sockets(&self) -> Sockets {
        let inputs = self.inputs.clone();
        let arrived = move |from, to, data| inputs.send(Input::Arrived { from, to, data }).is_ok();
        Sockets::open(self.setup.places.as_deref(), arrived)
    }

    /// Gets everything ready that a call needs, and says how to reach this device.
    fn prepare(&mut self, now: Instant, call: Uuid, chat: Uuid, video: bool, calls: bool) -> Option<(Going, Joining)> {
        let Some((epoch, secret)) = self.chats.key(chat, call) else {
            tracing::warn!("There is no key for a call in {chat}");
            return None;
        };
        let sockets = self.open_sockets();
        let part: Part = new_part();
        let mut talk = match Talk::new(now, part, CallKey::new(epoch, *secret), &sockets.places(), calls) {
            Ok(talk) => talk,
            Err(error) => {
                tracing::error!("There cannot be a call: {error}");
                return None;
            }
        };
        // The line looks for room as soon as it is there, while the camera still gets ready.
        let showing = Showing { camera: if video { EXPECTED } else { 0 }, ..Showing::default() };
        talk.show(showing);
        let joining = Joining { part, terms: talk.terms(), opens: pictures::opens() };
        if let Err(error) = talk.want(self.setup.devices.wanted()) {
            tracing::warn!("Only voices will be heard well: {error}");
        }
        let mut saying = Saying::new(now, call, self.setup.devices.wanted(), self.setup.pretend);
        saying.open(&self.setup.devices, &self.inputs);
        let going = Going {
            token: call,
            call,
            chat,
            epoch,
            video,
            group: None,
            part,
            talk,
            sockets,
            until: now,
            saying,
            speaks: true,
            theirs: Vec::new(),
            camera: None,
            screen: None,
            along: None,
            wants_camera: video,
            wants_screen: None,
            showing,
            sitting: Vec::new(),
            openings: HashMap::new(),
            speaking: Vec::new(),
            agreed: false,
            connected: false,
            interrupted: None,
            next_try: now,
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
        if self.chats.goes_through_hub(chat) {
            let acts = self.rings.call_group(now, id, chat, video, self.chats.is_between_two(chat));
            self.act(now, acts);
            return self.enter(now, going, joining);
        }
        self.replace(going);
        let acts = self.rings.call(now, id, chat, video, joining);
        self.act(now, acts);
        self.rings.open(chat, self.chats.is_open(chat));
        self.show(now);
    }

    fn meet_in(&mut self, now: Instant, chat: Uuid, video: bool) {
        if let Some(call) = self.rings.calls().iter().find(|call| call.chat == chat) {
            // It rings here, or this device is in it already.
            let (id, rings) = (call.id, call.stage == Stage::Ringing);
            return if rings {
                self.answer(now, id, video)
            };
        }
        let id = Uuid::new_v4();
        let Some((going, joining)) = self.prepare(now, id, chat, video, true) else { return };
        let acts = self.rings.meet(now, id, chat, video);
        self.act(now, acts);
        self.enter(now, going, joining);
    }

    fn answer(&mut self, now: Instant, call: Uuid, video: bool) {
        let ringing = self.rings.calls().iter().find(|it| it.id == call && it.stage == Stage::Ringing);
        let Some((chat, group)) = ringing.map(|call| (call.chat, call.group)) else { return };
        // It is always the device that begins to look for the hub.
        let at_hub = group || self.chats.is_away();
        let Some((going, joining)) = self.prepare(now, call, chat, video, at_hub) else { return };
        if at_hub {
            let acts = if group { self.rings.answer_group(now, call) } else { self.rings.answer_at_hub(now, call) };
            self.act(now, acts);
            return self.enter(now, going, joining);
        }
        self.replace(going);
        let acts = self.rings.answer(now, call, joining);
        self.act(now, acts);
        self.show(now);
    }

    /// Begins a call that goes through the hub.
    fn enter(&mut self, now: Instant, going: Going, joining: Joining) {
        let chat = going.chat;
        self.replace(going);
        self.rings.open(chat, self.chats.is_open(chat));
        self.ask_hub(joining, false);
        self.show(now);
    }

    /// Asks the hub to let this device into the call.
    fn ask_hub(&mut self, joining: Joining, again: bool) {
        let Some(going) = &mut self.going else { return };
        let (asked, inputs) = (Uuid::new_v4(), self.inputs.clone());
        let group = going.group.take().unwrap_or_default();
        going.group = Some(Group { alone: None, asked, ..group });
        let terms = serde_json::to_value(&joining.terms).expect("plain data");
        let (chat, call, video) = (going.chat, going.call, going.video);
        let entering = Entering { chat, call, video, part: joining.part, terms, again };
        self.chats.enter(entering, Box::new(move |entered| _ = inputs.send(Input::Entered(asked, entered))));
    }

    /// Makes a new line for the call that goes on, and leaves sound and pictures as they are.
    fn renew_line(&mut self, now: Instant) -> Option<Joining> {
        let sockets = self.open_sockets();
        let going = self.going.as_mut()?;
        let part = new_part();
        let talk = going.talk.again(now, part, &sockets.places(), true);
        let mut talk = talk.inspect_err(|error| tracing::error!("There cannot be another line: {error}")).ok()?;
        talk.show(going.showing);
        let joining = Joining { part, terms: talk.terms(), opens: pictures::opens() };
        (going.part, going.talk, going.sockets) = (part, talk, sockets);
        if going.connected {
            going.interrupted.get_or_insert(now);
        }
        (going.agreed, going.connected, going.told) = (false, false, Giving::default());
        going.sitting.clear();
        going.openings.clear();
        going.speaking.clear();
        going.next_try = now + NEXT_TRY;
        Some(joining)
    }

    /// The line is gone, or never came. Looks for another one, which always leads through the hub.
    fn try_anew(&mut self, now: Instant) {
        let Some(going) = &mut self.going else { return };
        going.next_try = now + NEXT_TRY;
        if going.group.is_none() {
            let acts = self.rings.go_to_hub(going.call);
            return self.act(now, acts);
        }
        tracing::info!("A call looks for another way to the hub");
        if let Some(joining) = self.renew_line(now) {
            self.ask_hub(joining, true);
        }
    }

    /// This device is somewhere else than before. What led home from there does not work any more, and that takes a
    /// while to notice.
    fn moved(&mut self, now: Instant) {
        let is_away = self.chats.is_away();
        let Some(going) = &mut self.going else { return };
        if (is_away || going.interrupted.is_some()) && going.agreed {
            going.interrupted.get_or_insert(now);
            self.try_anew(now);
            self.show(now);
        }
    }

    fn entered(&mut self, now: Instant, asked: Uuid, entered: Option<Entered>) {
        let is_in = |going: &&mut Going| going.group.as_ref().is_some_and(|group| group.asked == asked);
        let Some(going) = self.going.as_mut().filter(is_in) else {
            // The person hung up before the hub answered.
            let stays = |chat| self.going.as_ref().is_some_and(|going| going.chat == chat && going.group.is_some());
            if let Some(Entered { chat, .. }) = entered
                && !stays(chat)
            {
                self.chats.leave(chat, false, false);
            }
            return;
        };
        let agreed = entered.and_then(|it| Some((it.call, it.is_first, serde_json::from_value(it.terms).ok()?)));
        let before = going.call;
        let Some((call, is_first, terms)) = agreed else {
            if going.interrupted.is_some() {
                // The hub may be back in a moment.
                return;
            }
            let acts = self.rings.not_joined(now, before);
            self.act(now, acts);
            return self.show(now);
        };
        going.call = call;
        if let Err(error) = going.talk.agree_with_hub(&terms) {
            // Ends by itself, because nothing gets through.
            tracing::warn!("The hub cannot be reached: {error}");
        }
        (going.agreed, going.until) = (true, now);
        let group = going.group.take().unwrap_or_default();
        going.group = Some(Group { is_in: true, alone: None, ..group });
        if call != before
            && let Some((epoch, secret)) = self.chats.key(going.chat, call)
        {
            // Everybody who is in this call has the key with its number.
            going.epoch = epoch;
            going.talk.renew(now, CallKey::new(epoch, *secret));
        }
        let acts = self.rings.joined(now, before, call, is_first);
        self.act(now, acts);
        self.show(now);
    }

    /// Says to a group that this device is here, and what it lets the others hear and see.
    fn introduce(&mut self, answers: bool) {
        let Some(going) = &self.going else { return };
        let call = self.rings.active().filter(|call| call.id == going.call);
        let guests = call.map(|call| call.admitted.all()).unwrap_or_default();
        let here = Here { part: going.part, giving: going.giving(), opens: pictures::opens(), guests };
        let signal = Signal { call: going.call, says: Says::Here { here, answers } };
        self.signal(going.chat, &signal);
    }

    /// Somebody came into the group or left it, or it became clear who they are.
    fn meet(&mut self) {
        let (inputs, views) = (&self.inputs, &self.views);
        let Some(going) = self.going.as_mut().filter(|going| going.group.is_some()) else { return };
        let sitting: Vec<(u16, Part)> = going.talk.others().collect();
        // Not everybody can say goodbye, such as a computer that went off.
        let is_gone = |(_, part): &&(u16, Part)| !sitting.iter().any(|(_, other)| other == part);
        let gone: Vec<Part> = going.sitting.iter().filter(is_gone).map(|(_, part)| *part).collect();
        let seats: Vec<u16> = sitting.iter().map(|(seat, _)| *seat).collect();
        going.sitting = sitting;
        going.openings.retain(|seat, _| seats.contains(seat));
        let id = going.call;
        gone.into_iter().for_each(|part| self.rings.gone(id, part));
        for seat in seats {
            going.openings.entry(seat).or_insert_with(|| Opening::start(going.token, seat, inputs, views));
        }
        let Some(call) = self.rings.active().filter(|call| call.id == id) else { return };
        // Only what everybody can open is of use.
        let can =
            |coding: &Coding| call.others.iter().all(|other| other.part.is_none() || other.opens.contains(coding));
        let theirs: Vec<Coding> = if call.others.iter().any(|other| other.part.is_some()) {
            Coding::ALL.into_iter().filter(can).collect()
        } else {
            Vec::new()
        };
        going.theirs = theirs;
        self.start_pictures();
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
                    // Everybody can open this one.
                    going.theirs = if theirs.opens.is_empty() { vec![Coding::H264] } else { theirs.opens };
                    going.openings.insert(0, Opening::start(going.token, 0, &inputs, &views));
                    going.agreed = true;
                    going.until = now;
                    self.start_pictures();
                }
                Act::Meet { call } => {
                    let video = self.going.as_ref().is_some_and(|going| going.wants_camera);
                    self.answer(now, call, video);
                }
                Act::GoToHub { call } if self.going_in(call).is_some() => {
                    tracing::info!("A call goes on through the hub");
                    if let Some(joining) = self.renew_line(now) {
                        self.ask_hub(joining, true);
                    }
                }
                Act::GoToHub { .. } => {}
                Act::Introduce { call, answers } if self.going_in(call).is_some() => self.introduce(answers),
                Act::Introduce { .. } => {}
                Act::End { call, ending } => self.end(&call, ending),
            }
        }
    }

    fn end(&mut self, call: &Call, ending: Ending) {
        if let Some(going) = self.going.take_if(|going| going.call == call.id) {
            // Closes the microphone, the camera and the sockets.
            self.playing.stop_voice();
            if going.group.is_some_and(|group| group.is_in) {
                self.chats.leave(call.chat, call.video, call.is_meeting);
            }
        }
        // In a group, the last one to leave says it.
        if call.mine && (!call.group || call.only_two) && ending != Ending::Elsewhere {
            self.chats.over(call.chat, call.video, ending);
        }
    }

    fn signal(&self, chat: Uuid, signal: &Signal) {
        self.chats.signal(chat, serde_json::to_vec(signal).expect("plain data"));
    }

    /// Somebody came to the chat or left it, so there is a new key.
    fn renew(&mut self, now: Instant) {
        let Some(going) = &mut self.going else { return };
        self.rings.open(going.chat, self.chats.is_open(going.chat));
        match self.chats.key(going.chat, going.call) {
            Some((epoch, secret)) if epoch != going.epoch => {
                going.epoch = epoch;
                going.talk.renew(now, CallKey::new(epoch, *secret));
                let again = self.rings.somebody_came(now);
                self.act(now, again.into_iter().collect());
            }
            _ => {}
        }
        self.show(now);
    }

    // Guests

    fn guests(&mut self, now: Instant, chat: Uuid, guests: Vec<Guest>) {
        let is_anybody = !guests.is_empty();
        self.rings.at_door(now, chat, guests);
        let talks = |call: &&Call| call.chat == chat && !call.group && matches!(call.stage, Stage::Talking { .. });
        if let Some(call) = self.rings.active().filter(talks).filter(|_| is_anybody).map(|call| call.id) {
            // Two devices that talk directly go to the hub, because that is where guests come.
            let acts = self.rings.go_to_hub(call);
            self.act(now, acts);
        }
        self.meet();
        self.show(now);
    }

    fn decide(&mut self, now: Instant, guest: Uuid, is_in: bool) {
        let Some(chat) = self.rings.active().map(|call| call.chat) else { return };
        let acts = self.rings.decide(now, guest, is_in);
        self.act(now, acts);
        self.chats.decide(chat, guest, is_in);
        self.meet();
        self.show(now);
    }

    /// Looks after the guests of the call, if it is the turn of this device.
    fn host(&mut self, now: Instant) {
        let Some(going) = &mut self.going else { return };
        let Some(group) = going.group.as_mut().filter(|group| group.is_in) else { return };
        let Some(call) = self.rings.active().filter(|call| call.id == going.call) else { return };
        let (chat, epoch, hosting) = (call.chat, going.epoch, &mut group.hosting);
        let guests = self.rings.guests(chat).iter().filter(|guest| call.admitted.has(guest.id));
        hosting.look(epoch, guests.clone().map(|guest| guest.id).collect::<BTreeSet<_>>());
        let mut members = call.others.iter().filter(|other| other.guest.is_none() && other.part.is_some());
        if members.any(|other| other.device < self.setup.device) {
            return;
        }
        if hosting.needs_key(epoch) {
            self.chats.new_key(chat, epoch);
        }
        let me = Present { account: self.setup.account, part: going.part, giving: going.told, guest: None };
        let others = call.others.iter().filter_map(|other| {
            let (account, giving, guest) = (other.account, other.giving, other.guest.clone());
            Some(Present { account, part: other.part?, giving, guest })
        });
        let people: Vec<Present> = [me].into_iter().chain(others).collect();
        for guest in guests {
            if !guest.is_admitted {
                // Such as somebody who loaded the page again.
                if hosting.admits(now, guest.id) {
                    self.chats.decide(chat, guest.id, true);
                }
            } else if hosting.tells(guest.id, epoch, people.clone())
                && let Some((epoch, key)) = self.chats.key(chat, call.id)
            {
                let (guest, call, inputs) = (guest.id, call.id, self.inputs.clone());
                let answer = move |is_told: bool| {
                    if !is_told {
                        _ = inputs.send(Input::NotTold(call, guest));
                    }
                };
                self.chats.tell_guest(ToGuest { chat, guest, epoch, key, people: people.clone() }, Box::new(answer));
            }
        }
    }

    fn use_devices(&mut self, devices: Devices) {
        let before = std::mem::replace(&mut self.setup.devices, devices);
        let now = &self.setup.devices;
        if before.speakers != now.speakers {
            self.playing.close();
            self.no_speakers = false;
        }
        if let Some(going) = &mut self.going {
            going.want(now.wanted());
            if (&before.microphone, &before.speakers) != (&now.microphone, &now.speakers) {
                going.saying.open(now, &self.inputs);
            }
            if before.camera != now.camera {
                going.camera = None;
            }
        }
        if before.camera != now.camera {
            self.preview = None;
            self.views.preview_trouble.send_replace(None);
        }
        self.start_pictures();
        self.look_at_devices();
    }

    fn look_at_devices(&mut self) {
        let looks = self.going.is_some() && !self.setup.pretend;
        self.looking = looks.then(|| Looking::start(&self.setup.devices, &self.inputs));
    }

    /// Moves the sound to where it should be, if it is somewhere else.
    fn follow_devices(&mut self, pair: &Pair) {
        let Some(going) = &mut self.going else { return };
        if self.playing.is_elsewhere(pair.speakers.as_ref()) {
            tracing::info!("The call moves to other speakers");
            self.playing.close();
            self.no_speakers = false;
        }
        if going.saying.is_elsewhere(pair) {
            tracing::info!("The call moves to another microphone");
            going.saying.open(&self.setup.devices, &self.inputs);
        }
    }

    fn pretend_camera(&self) -> Source {
        Source::Pretend(self.setup.pretend_view.clone())
    }

    /// Turns on what the person wants the other side to see.
    fn start_pictures(&mut self) {
        // One camera is enough for a call and for the person themselves.
        let films = self.going.as_ref().is_some_and(|going| going.wants_camera);
        if films || !self.views.previews() {
            self.preview = None;
        } else if self.preview.is_none() {
            let real = Source::Camera(self.setup.devices.camera.clone());
            let source = if self.setup.pretend { self.pretend_camera() } else { real };
            let (none, now) = (Uuid::nil(), Instant::now());
            self.preview = Some(Sending::start(none, Kind::Camera, source, now, &self.inputs, &self.views));
        }
        let pretend_camera = self.pretend_camera();
        let Some(going) = &mut self.going else { return };
        // Before somebody has answered, the camera is on for the person themselves, and nothing leaves this device.
        let (call, joined) = (going.token, going.talk.joined());
        let start = |kind, source| Sending::start(call, kind, source, joined, &self.inputs, &self.views);
        let source = |real, made_up| if self.setup.pretend { made_up } else { real };
        if going.camera.is_none() && going.wants_camera {
            going.note(&CAMERA_TROUBLES, None);
            let camera = source(Source::Camera(self.setup.devices.camera.clone()), pretend_camera);
            going.camera = Some(start(Kind::Camera, camera));
        }
        if going.screen.is_none()
            && let Some(offer) = &going.wants_screen
        {
            let screen = source(Source::Screen(offer.id.clone()), Source::Pretend(None));
            going.note(&[Trouble::NoScreen], None);
            going.screen = Some(start(Kind::Screen, screen));
        }
        let plays = going.plays().filter(|_| !self.setup.devices.mute_screen);
        if plays != going.along.as_ref().map(|(plays, _)| *plays) {
            going.showing.sound = plays.is_some();
            going.talk.show(going.showing);
            going.note(&[Trouble::NoScreenSound], None);
            going.along = plays.map(|plays| (plays, Along::start(call, plays, self.setup.pretend, &self.inputs)));
        }
        for sending in going.camera.iter().chain(&going.screen) {
            sending.show_to(&going.theirs);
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
        let is_due = |going: &Going| going.interrupted.is_some() && now >= going.next_try;
        if self.going.as_ref().is_some_and(is_due) {
            self.try_anew(now);
        }
        if let Some(call) = self.step(now) {
            self.hang_up(now, call);
        }
        self.start_pictures();
        self.tell_giving();
        let is_active = self.going.is_some();
        if is_active != self.punctual.is_some() {
            self.punctual = is_active.then(Punctual::new);
            self.look_at_devices();
        }
        if now >= self.next_tell && !self.rings.calls().is_empty() {
            self.next_tell = now + TELL;
            self.show(now);
        }
    }

    fn sound(&mut self, now: Instant) {
        // The speakers need a moment before anything is heard.
        self.knocked = self.knocked.filter(|since| now < *since + Duration::from_secs_f32(KNOCK_LASTS + 1.));
        if self.rings.calls().is_empty() && self.knocked.is_none() {
            self.playing.close();
            self.loud.clear();
            return;
        }
        if !self.setup.pretend && !self.no_speakers {
            self.playing.need(&self.setup.devices, &self.inputs);
        }
        let tone = match self.rings.active().map(|call| call.stage) {
            _ if self.knocked.is_some() => Some(Tone::Knock),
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
            self.playing.play(now, &mut going.talk);
            let speaking = going.talk.others().filter(|(seat, _)| going.talk.speaks(*seat)).map(|(seat, _)| seat);
            let speaking: Vec<u16> = speaking.collect();
            if speaking != going.speaking {
                (going.speaking, self.next_tell) = (speaking, now);
            }
        }
    }

    /// Moves the call on. Returns it if it cannot go on.
    fn step(&mut self, now: Instant) -> Option<Uuid> {
        let going = self.going.as_mut()?;
        let is_lost = going.interrupted.is_some_and(|since| now >= since + PATIENCE);
        if is_lost {
            return Some(going.call);
        }
        // Before anybody has answered, there is nobody to look for.
        if !going.agreed {
            return None;
        }
        if going.until <= now
            && let Err(error) = going.talk.tick(now)
        {
            tracing::warn!("A call broke: {error}");
            return Some(going.call);
        }
        let (mut changed, mut seats) = (false, false);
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
                    for sending in going.camera.iter().chain(&going.screen) {
                        Kind::PICTURES.into_iter().for_each(|kind| sending.begin(kind));
                    }
                }
                Event::Interrupted => {
                    (going.interrupted, going.next_try, changed) = (going.interrupted.or(Some(now)), now + ANEW, true);
                }
                Event::Seats => (seats, changed) = (true, true),
                Event::Picture(seat, kind, picture, shown) => {
                    if let Some(opening) = going.openings.get(&seat) {
                        opening.open(kind, picture, shown);
                    }
                }
                Event::Split(_) => {}
                Event::WholeWanted(kind) => {
                    if let Some(Some(sending)) = going.sending(kind) {
                        sending.want_whole(kind);
                    }
                }
            }
        }
        let split = going.talk.split();
        let height = going.talk.looked_at();
        for (kind, bits) in [(Kind::Camera, split.camera), (Kind::Screen, split.screen), (Kind::Small, split.small)] {
            let room = going.talk.has_room(now, kind);
            if let Some(Some(sending)) = going.sending(kind) {
                sending.tune(kind, bits, room, height);
            }
        }
        let call = going.call;
        if let Some(group) = &mut going.group {
            going.talk.wish(self.views.wish(going.talk.others().map(|(seat, _)| seat)));
            // Whoever is left alone because a computer went off does not have to wait for anybody.
            let talks = matches!(self.rings.active(), Some(Call { stage: Stage::Talking { .. }, .. }));
            let is_alone = talks && going.connected && going.talk.others().next().is_none();
            group.alone = is_alone.then(|| group.alone.unwrap_or(now));
            group.met |= !is_alone && talks && going.connected;
            let waits = |call: &Call| call.is_open || call.is_meeting && !group.met;
            let patience = if self.rings.active().is_some_and(waits) { WAITS } else { ALONE };
            if group.alone.is_some_and(|since| now >= since + patience) {
                return Some(call);
            }
        }
        if seats {
            self.meet();
        }
        if changed {
            self.show(now);
        }
        None
    }

    /// Says what others get to hear and see, whenever that changes.
    fn tell_giving(&mut self) {
        let Some(going) = &mut self.going else { return };
        let giving = going.giving();
        if going.connected && giving != going.told {
            going.told = giving;
            if giving.camera {
                self.rings.films(going.call);
            }
            if going.group.is_some() {
                self.introduce(false);
            } else {
                let signal = Signal { call: going.call, says: Says::Giving(giving) };
                let chat = going.chat;
                self.signal(chat, &signal);
            }
            self.show(Instant::now());
        }
    }

    /// Shows the person and the guests how things are.
    fn show(&mut self, now: Instant) {
        self.host(now);
        let view = |call: &Call| {
            let going = self.going.as_ref().filter(|going| going.call == call.id);
            let mut trouble = going.map(|going| going.trouble.clone()).unwrap_or_default();
            trouble.extend(self.no_speakers.then_some(Trouble::NoSpeakers));
            let quality = going.filter(|going| going.connected).map(|going| {
                let split = going.talk.split();
                let all = || going.talk.others().map(|(seat, _)| going.talk.hearing(seat));
                Quality {
                    round_trip: going.talk.round_trip(),
                    waits: Duration::from_millis(all().map(|hearing| hearing.waits).max().unwrap_or(0).into()),
                    made_up: all().map(|hearing| hearing.made_up).fold(0., f32::max),
                    room: split.camera + split.screen + split.small,
                }
            });
            let has_guests = call.others.iter().any(|other| other.guest.is_some());
            let others = call.others.iter().map(|other| {
                let sits = |(_, part): &(u16, Part)| Some(*part) == other.part;
                let seat = going.and_then(|going| going.talk.others().find(sits)).map(|(seat, _)| seat);
                Person {
                    account: other.account,
                    device: other.device,
                    guest: other.guest.clone(),
                    seat,
                    giving: other.giving,
                    speaks: going.zip(seat).is_some_and(|(going, seat)| going.talk.speaks(seat)),
                    lost: going.zip(seat).is_some_and(|(going, seat)| going.talk.is_lost(seat)),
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
                giving: going.map(Going::meant).unwrap_or_default(),
                sharing: going.and_then(|going| going.wants_screen.clone()),
                group: call.group && (self.chats.is_group(call.chat) || call.is_open || has_guests),
                is_open: call.is_open,
                others: others.collect(),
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
        Input::Said(call, sound) if call == going.token => {
            going.saying.heard(now);
            going.talk.say(now, if going.speaks { &sound } else { &SILENCE })?;
        }
        Input::Plays(call, sound) if call == going.token => going.talk.play_along(now, &sound)?,
        Input::Shown(call, kind, picture) if call == going.token => going.talk.picture(now, kind, &picture)?,
        Input::Wants(call, kind, bits) if call == going.token => {
            match kind {
                Kind::Camera => going.showing.camera = bits,
                Kind::Screen => going.showing.screen = bits,
                _ => {}
            }
            going.talk.show(going.showing);
        }
        Input::NoPictures(call, kind, trouble) if call == going.token => {
            match kind {
                Kind::Screen => going.share(None),
                // The screen itself goes on.
                Kind::ScreenSound => {}
                _ => (going.camera, going.wants_camera, going.showing.camera) = (None, false, 0),
            }
            going.talk.show(going.showing);
            going.note(&[], trouble);
        }
        Input::Broken(call, seat, kind) if call == going.token => going.talk.broken(seat, kind),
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
        Input::Share(offer) => {
            going.share(offer);
            going.talk.show(going.showing);
        }
        _ => {}
    }
    Ok(())
}
