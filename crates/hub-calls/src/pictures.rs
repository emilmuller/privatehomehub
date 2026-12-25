//! What is filmed and what is seen. Each source has a thread that compresses, and one thread opens what arrives.

use std::{
    f32::consts::TAU,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use hub_call::{keys::Kind, relay::SMALL, talk::Picture};
use hub_video::{
    Camera, Coding, Compressed, Compressor, Gpu, Image, Opener, Screen, Shape, Texture, VideoError, pretend,
};
use image::{
    RgbaImage,
    imageops::{self, FilterType},
};
use uuid::Uuid;

use crate::{Place, Trouble, Views, dressing::Dressing, engine::Input, pace::Pace, sizing::Sizing};

pub use hub_video::{cameras, glimpse, offers};

/// Nobody sees more than this on a call, and it keeps small computers cool.
const CAMERA: Shape = Shape { width: 1920, height: 1080, pace: 60 };
/// A screen changes less often, and has to be read.
const SCREEN: Shape = Shape { width: 3840, height: 2160, pace: 60 };
/// Somebody who pulls at the edge of a window changes its size with every picture, and each size takes a new compressor.
/// Until it has stayed the same for this long, others see the window as it was.
const RESIZED: Duration = Duration::from_millis(150);
/// Whatever worked for this long may fail again a few times.
const SETTLED: Duration = Duration::from_secs(3);
/// So often in a row a camera or a screen may fail before somebody is told.
const MOST_FAILURES: u32 = 4;

struct Abilities {
    gpu: Gpu,
    compresses: Vec<Coding>,
    opens: Vec<Coding>,
}

/// Finding out takes a moment, and stays true for as long as the app runs.
fn abilities() -> Option<&'static Abilities> {
    static ABILITIES: OnceLock<Option<Abilities>> = OnceLock::new();
    let find_out = || match Gpu::open() {
        Ok(gpu) => {
            let (compresses, opens) = (Compressor::can(&gpu), Opener::can(&gpu));
            tracing::info!("Compresses {compresses:?} and opens {opens:?}");
            Some(Abilities { gpu, compresses, opens })
        }
        Err(error) => {
            tracing::warn!("This computer cannot work with video: {error}");
            None
        }
    };
    ABILITIES.get_or_init(find_out).as_ref()
}

/// So that nobody waits for it when they call.
pub fn warm_up() {
    thread::spawn(abilities);
}

pub fn opens() -> Vec<Coding> {
    abilities().map(|all| all.opens.clone()).unwrap_or_default()
}

pub enum Source {
    Camera(Option<String>),
    Screen(String),
    /// Made up, or a picture from a file that moves a little.
    Pretend(Option<PathBuf>),
}

/// What one stream of compressed pictures should be like.
struct Wish {
    bits: AtomicU32,
    /// Whether one more picture would leave at once.
    room: AtomicBool,
    whole: AtomicBool,
    /// The line is a new one.
    begins: AtomicBool,
}

impl Default for Wish {
    fn default() -> Self {
        Self {
            bits: AtomicU32::new(0),
            room: AtomicBool::new(false),
            whole: AtomicBool::new(true),
            begins: AtomicBool::new(false),
        }
    }
}

/// What the engine and the thread that compresses tell each other.
#[derive(Default)]
struct Wishes {
    large: Wish,
    /// The camera once more, for those in a group who have no room for more or draw it small.
    small: Wish,
    /// How high the large one is drawn at most. Zero if nobody knows.
    height: AtomicU32,
    stop: AtomicBool,
    /// What everybody can open. Empty until somebody is there, and as long the camera is only a mirror.
    theirs: Mutex<Vec<Coding>>,
}

impl Wishes {
    fn of(&self, kind: Kind) -> &Wish {
        if kind == Kind::Small { &self.small } else { &self.large }
    }
}

/// A camera or a screen that others see, for as long as it exists.
pub struct Sending {
    wishes: Arc<Wishes>,
}

impl Sending {
    /// Turns it on. Only for a call the person is in, and only if they want it.
    pub fn start(
        call: Uuid,
        kind: Kind,
        source: Source,
        joined: Instant,
        inputs: &mpsc::Sender<Input>,
        views: &Views,
    ) -> Self {
        let wishes = Arc::new(Wishes::default());
        let mut film = Film {
            call,
            kind,
            joined,
            wishes: wishes.clone(),
            inputs: inputs.clone(),
            views: views.clone(),
            dressing: Dressing::default(),
            pace: Pace::default(),
            large: Making::new(kind),
            small: Making::new(Kind::Small),
        };
        thread::spawn(move || {
            if let Err(error) = film.run_on(&source) {
                tracing::warn!("{:?} ended: {error}", film.kind);
                let trouble = match (film.kind, &error) {
                    // Whoever closes a window knows that nobody sees it any more.
                    (Kind::Screen, VideoError::Gone) => None,
                    (Kind::Screen, _) => Some(Trouble::NoScreen),
                    _ if film.dressing.is_given_up() && film.views.look().hides() => Some(Trouble::NoEffects),
                    (_, VideoError::NotAllowed) => Some(Trouble::CameraNotAllowed),
                    _ if cameras().is_empty() => Some(Trouble::NoCamera),
                    _ => Some(Trouble::CameraBusy),
                };
                _ = film.inputs.send(Input::NoPictures(film.call, film.kind, trouble));
            }
            if film.kind == Kind::Camera {
                [Place::Mine, Place::Preview].into_iter().for_each(|place| film.views.show(place, None));
            }
        });
        Self { wishes }
    }

    /// Says what the others can open. Nothing leaves this device before.
    pub fn show_to(&self, theirs: &[Coding]) {
        let mut now = self.wishes.theirs.lock().unwrap_or_else(PoisonError::into_inner);
        if *now != theirs {
            *now = theirs.to_vec();
        }
    }

    /// `height` is how high others draw it, if that is known.
    pub fn tune(&self, kind: Kind, bits: u32, room: bool, height: Option<u32>) {
        let wish = self.wishes.of(kind);
        wish.bits.store(bits, Relaxed);
        wish.room.store(room, Relaxed);
        self.wishes.height.store(height.unwrap_or(0), Relaxed);
    }

    pub fn want_whole(&self, kind: Kind) {
        self.wishes.of(kind).whole.store(true, Relaxed);
    }

    /// The line works now, for the first time or again. What an old one had room for says nothing about it.
    pub fn begin(&self, kind: Kind) {
        self.wishes.of(kind).begins.store(true, Relaxed);
        self.want_whole(kind);
    }
}

impl Drop for Sending {
    fn drop(&mut self) {
        self.wishes.stop.store(true, Relaxed);
    }
}

/// Where pictures come from.
enum Filming {
    Camera(Box<Camera>),
    Screen(Screen),
    Pretend { pictures: Vec<Texture>, shown: u32, started: Instant },
}

impl Filming {
    fn start(gpu: &Gpu, source: &Source) -> Result<Self, VideoError> {
        Ok(match source {
            Source::Camera(id) => Self::Camera(Box::new(Camera::open(gpu, id.as_deref(), CAMERA)?)),
            Source::Screen(id) => Self::Screen(Screen::open(gpu, id)?),
            Source::Pretend(view) => {
                let view = view.as_deref().map(View::open).transpose()?;
                // They go around, and are made before they are needed.
                let make =
                    |n| gpu.take(&view.as_ref().map_or_else(|| pretend::picture(1280, 720, n), |view| view.at(n)));
                Self::Pretend {
                    pictures: (0..pretend::ROUND).map(make).collect::<Result<_, _>>()?,
                    shown: 0,
                    started: Instant::now(),
                }
            }
        })
    }

    fn most(&self) -> Shape {
        match self {
            Self::Camera(camera) => camera.shape,
            Self::Screen(_) => SCREEN,
            Self::Pretend { .. } => Shape { width: 1280, height: 720, pace: 60 },
        }
    }

    /// The next picture, or `None` if nothing has changed for a while.
    fn wait(&mut self) -> Result<Option<Texture>, VideoError> {
        match self {
            Self::Camera(camera) => camera.wait().map(|(_, picture)| Some(picture)),
            Self::Screen(screen) => Ok(screen.wait(Duration::from_millis(100))?.map(|(_, picture)| picture)),
            Self::Pretend { pictures, shown, started } => {
                let at = *started + Duration::from_secs(1) * *shown / 60;
                thread::sleep(at.saturating_duration_since(Instant::now()));
                *shown += 1;
                Ok(Some(pictures[*shown as usize % pictures.len()].clone()))
            }
        }
    }
}

/// A picture from a file, as if a camera that somebody holds looked at it.
struct View(RgbaImage);

impl View {
    /// How far it moves to each side, in pixels.
    const SWAY: u32 = 24;

    fn open(file: &Path) -> Result<Self, VideoError> {
        let picture = image::open(file).map_err(|error| VideoError::System(error.to_string()))?;
        let (width, height) = (1280 + Self::SWAY * 2, 720 + Self::SWAY * 2);
        let mut picture = picture.resize_to_fill(width, height, FilterType::Lanczos3).into_rgba8();
        picture.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
        Ok(Self(picture))
    }

    fn at(&self, n: u32) -> Image {
        let turn = n as f32 / pretend::ROUND as f32 * TAU;
        let at = |along: f32| ((1. + along) * Self::SWAY as f32) as u32;
        let part = imageops::crop_imm(&self.0, at(turn.sin()), at(turn.cos()), 1280, 720).to_image();
        Image { width: 1280, height: 720, data: part.into_raw() }
    }
}

/// What a screen or a window shows. It only gives a picture when something on it has changed, so the last one stays
/// here until it was sent.
#[derive(Default)]
struct Still {
    picture: Option<Texture>,
    resized: Option<Instant>,
    is_owed: bool,
}

impl Still {
    fn take(&mut self, gpu: &Gpu, now: &Texture) -> Result<(), VideoError> {
        let is_other = |last: &Texture| (last.width, last.height) != (now.width, now.height);
        if self.picture.as_ref().is_some_and(is_other) {
            self.resized = Some(Instant::now());
        }
        // A copy, because the screen needs its own back.
        (self.picture, self.is_owed) = (Some(gpu.copy(now)?), true);
        Ok(())
    }

    /// What to send now, if there is something. `again` also asks for what others have seen already.
    fn due(&mut self, again: bool) -> Option<Texture> {
        self.resized = self.resized.filter(|since| since.elapsed() < RESIZED);
        self.picture.clone().filter(|_| self.resized.is_none() && (self.is_owed || again))
    }
}

struct Film {
    call: Uuid,
    kind: Kind,
    joined: Instant,
    wishes: Arc<Wishes>,
    inputs: mpsc::Sender<Input>,
    views: Views,
    dressing: Dressing,
    pace: Pace,
    large: Making,
    small: Making,
}

/// One stream of compressed pictures.
struct Making {
    kind: Kind,
    compressor: Option<Compressor>,
    sizing: Sizing,
    /// Pictures before this are left out, because there is no room for so many.
    next: Duration,
}

impl Making {
    fn new(kind: Kind) -> Self {
        Self { kind, compressor: None, sizing: Sizing::default(), next: Duration::ZERO }
    }
}

impl Film {
    /// Begins again if something fails that may work the next time: a driver that was updated, a camera that another
    /// app gives back, a screen that changed its size.
    fn run_on(&mut self, source: &Source) -> Result<(), VideoError> {
        let mut failures = 0;
        loop {
            let began = Instant::now();
            let Err(error) = self.run(source) else { return Ok(()) };
            failures = if began.elapsed() > SETTLED { 1 } else { failures + 1 };
            let is_final = matches!(error, VideoError::NotAllowed | VideoError::Gone);
            if is_final || failures > MOST_FAILURES || self.wishes.stop.load(Relaxed) {
                return Err(error);
            }
            tracing::warn!("{:?} begins again: {error}", self.kind);
            for making in [&mut self.large, &mut self.small] {
                making.compressor = None;
                self.wishes.of(making.kind).whole.store(true, Relaxed);
            }
            thread::sleep(Duration::from_millis(150) * failures);
        }
    }

    fn run(&mut self, source: &Source) -> Result<(), VideoError> {
        let Abilities { gpu, compresses, .. } = abilities().ok_or(VideoError::None)?;
        let mut filming = Filming::start(gpu, source)?;
        let most = filming.most();
        let mut chosen = None;
        let mut still = Still::default();
        while !self.wishes.stop.load(Relaxed) {
            let mut picture = filming.wait()?;
            let at = self.joined.elapsed();
            if self.kind == Kind::Camera
                && let Some(real) = picture.take()
            {
                if self.views.previews() {
                    self.dressing.prepare(gpu);
                }
                let look = self.views.look();
                if !look.is_plain() && !self.pace.has_time(at) {
                    continue;
                }
                let began = Instant::now();
                // From here on there is only the picture as others should see it.
                let Some(dressed) = self.dressing.dress(gpu, real, &look, at)? else { continue };
                self.mirror(gpu, &dressed)?;
                // The mirror waits until the card is done.
                self.pace.took(began.elapsed());
                picture = Some(dressed);
            }
            if self.kind == Kind::Screen {
                if let Some(now) = picture {
                    still.take(gpu, &now)?;
                }
                picture = still.due(self.wishes.large.whole.load(Relaxed));
            }
            let Some(picture) = picture else { continue };
            let coding = {
                let theirs = self.wishes.theirs.lock().unwrap_or_else(PoisonError::into_inner);
                (!theirs.is_empty()).then(|| Coding::best(compresses, &theirs))
            };
            if coding != chosen {
                chosen = coding;
                for making in [&mut self.large, &mut self.small] {
                    making.compressor = None;
                    self.wishes.of(making.kind).whole.store(true, Relaxed);
                }
                if let Some(coding) = coding {
                    _ = self.inputs.send(Input::Wants(self.call, self.kind, most.enough(coding)));
                }
            }
            let Some(coding) = coding else { continue };
            for making in [&mut self.large, &mut self.small] {
                let kind = making.kind;
                making.send(gpu, coding, &picture, at, most.pace, &self.wishes, |picture| {
                    if kind == Kind::Screen {
                        still.is_owed = false;
                    }
                    _ = self.inputs.send(Input::Shown(self.call, kind, picture));
                })?;
            }
        }
        Ok(())
    }

    /// Shows people themselves, wherever that is drawn.
    fn mirror(&self, gpu: &Gpu, picture: &Texture) -> Result<(), VideoError> {
        for place in [Place::Mine, Place::Preview] {
            if place == Place::Preview && !self.views.previews() {
                continue;
            }
            let (width, height) = self.views.fitting(place, picture.width, picture.height);
            self.views.show(place, Some(gpu.show(picture, width, height)?.mirrored()));
        }
        Ok(())
    }
}

impl Making {
    #[expect(clippy::too_many_arguments, reason = "all of it is about this one picture")]
    fn send(
        &mut self,
        gpu: &Gpu,
        coding: Coding,
        picture: &Texture,
        at: Duration,
        most: u32,
        wishes: &Wishes,
        out: impl FnOnce(Picture),
    ) -> Result<(), VideoError> {
        let wish = wishes.of(self.kind);
        let bits = wish.bits.load(Relaxed);
        // The same goes for whoever comes after nobody was there.
        if wish.begins.swap(false, Relaxed) || bits == 0 {
            self.sizing = Sizing::default();
        }
        if bits == 0 || !wish.room.load(Relaxed) || at < self.next {
            return Ok(());
        }
        let (slowest, fastest) = match self.kind {
            Kind::Screen => (0, 30),
            Kind::Small => (20, 20),
            _ => (0, 60),
        };
        let highest = match (self.kind, wishes.height.load(Relaxed)) {
            (Kind::Small, _) => SMALL * 2,
            // What nobody sees does not have to be sent.
            (Kind::Camera, height @ 1..) => height.next_multiple_of(90).max(360),
            _ => SCREEN.height,
        };
        let all = Shape { width: picture.width, height: picture.height, pace: fastest.min(most) };
        let shape = self.sizing.choose(Instant::now(), all.within(highest), slowest, coding, bits);
        // Another size takes a new one, but not another pace.
        let made = Shape { pace: all.pace, ..shape }.large_enough();
        if self.compressor.as_ref().is_none_or(|now| now.shape != made) {
            self.compressor = Some(Compressor::new(gpu, coding, made, bits)?);
        }
        let Some(compressor) = &mut self.compressor else { return Ok(()) };
        compressor.tune(shape.pace, bits);
        // A little early is fine, or every second picture of a camera with the same pace would be left out.
        self.next = at + Duration::from_secs(1) / shape.pace * 3 / 4;
        let whole = wish.whole.swap(false, Relaxed);
        let compressed = match compressor.compress(picture, at, whole) {
            Ok(Some(compressed)) => compressed,
            Ok(None) => return Ok(()),
            Err(error) => {
                // Such as when the driver was updated. A new one begins with a whole picture.
                tracing::warn!("A picture could not be compressed: {error}");
                self.compressor = None;
                return Ok(());
            }
        };
        let Compressed { at, back, data } = compressed;
        if back == 0 {
            // Each of them is a little less sharp than its neighbors, so there should be hardly any.
            let why = if whole { "someone needs it" } else { "it wanted to" };
            tracing::debug!("{:?} in {}p{} begins anew, because {why}", self.kind, shape.height, shape.pace);
        }
        out(Picture { at, back, coding, data });
        Ok(())
    }
}

/// A picture that has arrived, and when it should be seen.
type Arrived = (Kind, Picture, Instant);

/// Opens what arrives from one device and shows it. The camera and the screen do not wait for each other.
pub struct Opening {
    camera: mpsc::Sender<Arrived>,
    screen: mpsc::Sender<Arrived>,
}

impl Opening {
    pub fn start(call: Uuid, seat: u16, inputs: &mpsc::Sender<Input>, views: &Views) -> Self {
        let start = |place| {
            let (pictures, arrived) = mpsc::channel();
            let (inputs, views) = (inputs.clone(), views.clone());
            thread::spawn(move || {
                open(call, seat, place, &arrived, &inputs, &views);
                // Whoever hung up should not see the last picture forever.
                views.show(place, None);
            });
            pictures
        };
        Self { camera: start(Place::Camera(seat)), screen: start(Place::Screen(seat)) }
    }

    /// `shown` is when people should see it.
    pub fn open(&self, kind: Kind, picture: Picture, shown: Instant) {
        let pictures = if kind == Kind::Screen { &self.screen } else { &self.camera };
        _ = pictures.send((kind, picture, shown));
    }
}

fn open(
    call: Uuid,
    seat: u16,
    place: Place,
    arrived: &mpsc::Receiver<Arrived>,
    inputs: &mpsc::Sender<Input>,
    views: &Views,
) {
    let Some(Abilities { gpu, .. }) = abilities() else { return };
    // The large and the small picture of a camera are streams of their own, and each only builds on itself.
    let mut openers: [Option<Opener>; 2] = [None, None];
    let mut newest = Duration::ZERO;
    // One picture after the other often fails for the same reason.
    let mut last = String::new();
    let mut complain = |trouble: String| {
        if trouble != last {
            tracing::warn!("Pictures of {place:?} do not open: {trouble}");
            last = trouble;
        }
    };
    while let Ok((kind, Picture { at, back, coding, data }, due)) = arrived.recv() {
        let opener = &mut openers[usize::from(kind == Kind::Small)];
        thread::sleep(due.saturating_duration_since(Instant::now()));
        if coding == Coding::Unknown {
            complain("the app does not know how they are compressed".into());
            continue;
        }
        let show = || {
            if back == 0 && opener.as_ref().is_none_or(|opener| opener.coding != coding) {
                *opener = Some(Opener::new(gpu, coding)?);
            }
            // Without a beginning there is nothing to do but wait for one.
            let Some(opener) = opener.as_mut() else { return Err(VideoError::None) };
            let Some(picture) = opener.open(&Compressed { at, back, data })? else { return Ok(()) };
            // Where one size takes over from the other, time does not go back.
            if at >= newest {
                newest = at;
                let (width, height) = views.fitting(place, picture.width, picture.height);
                views.show(place, Some(gpu.show(&picture, width, height)?));
            }
            Ok(())
        };
        if let Err(error) = show() {
            // Nobody has to know that a beginning is missing. There is one soon.
            if !matches!(error, VideoError::None) {
                complain(format!("{coding:?}, {kind:?}: {error}"));
            }
            *opener = None;
            _ = inputs.send(Input::Broken(call, seat, kind));
        }
    }
}
