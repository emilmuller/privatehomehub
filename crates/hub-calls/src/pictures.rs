//! What is filmed and what is seen. Each source has a thread that compresses, and one thread opens what arrives.

use std::{
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed},
        mpsc,
    },
    thread::{self, Thread},
    time::{Duration, Instant},
};

use hub_call::{budget::pace, keys::Kind, talk::Picture};
use hub_video::{Camera, Coding, Compressed, Compressor, Gpu, Opener, Screen, Shape, Texture, VideoError, pretend};
use uuid::Uuid;

use crate::{Place, Trouble, Views, engine::Input};

pub use hub_video::{cameras, screens};

/// Nobody sees more than this on a call, and it keeps small computers cool.
const CAMERA: Shape = Shape { width: 1920, height: 1080, pace: 60 };
/// A screen changes less often, and has to be read.
const SCREEN: Shape = Shape { width: 3840, height: 2160, pace: 60 };
/// After this long, a better size is tried. A smaller one is taken at once if it has to be.
const SETTLED: Duration = Duration::from_secs(3);
/// So often in a row a camera or a screen may fail before somebody is told.
const MOST_FAILURES: u32 = 4;

/// How large each place is drawn.
#[derive(Default)]
pub struct Showing([AtomicU64; 3]);

impl Showing {
    pub fn set(&self, place: Place, width: u32, height: u32) {
        self.0[place as usize].store(u64::from(width) << 32 | u64::from(height), Relaxed);
    }

    /// The size for a picture of this shape, or `None` if nobody looks.
    fn size(&self, place: Place, width: u32, height: u32) -> (u32, u32) {
        let packed = self.0[place as usize].load(Relaxed);
        let (most_wide, most_high) = match ((packed >> 32) as u32, packed as u32) {
            (0, _) | (_, 0) => (1280, 720),
            size => size,
        };
        let share = f64::min(f64::from(most_wide) / f64::from(width), f64::from(most_high) / f64::from(height)).min(1.);
        ((f64::from(width) * share).round() as u32, (f64::from(height) * share).round() as u32)
    }
}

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

fn code(coding: Coding) -> u8 {
    coding as u8
}

fn coding(code: u8) -> Option<Coding> {
    Coding::ALL.into_iter().find(|coding| *coding as u8 == code)
}

pub enum Source {
    Camera(Option<String>),
    Screen(String),
    Pretend,
}

/// What the engine and the thread that compresses tell each other.
struct Wishes {
    bits: AtomicU32,
    /// Whether one more picture would leave at once.
    room: AtomicBool,
    whole: AtomicBool,
    stop: AtomicBool,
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
        theirs: &[Coding],
        inputs: &mpsc::Sender<Input>,
        views: &Views,
    ) -> Self {
        let wishes = Arc::new(Wishes {
            bits: AtomicU32::new(0),
            room: AtomicBool::new(false),
            whole: AtomicBool::new(true),
            stop: AtomicBool::new(false),
        });
        let mut film = Film {
            call,
            kind,
            joined,
            theirs: theirs.to_vec(),
            wishes: wishes.clone(),
            inputs: inputs.clone(),
            views: views.clone(),
            compressor: None,
            changed: Instant::now(),
            next: Duration::ZERO,
        };
        thread::spawn(move || {
            if let Err(error) = film.run_on(&source) {
                tracing::warn!("{:?} ended: {error}", film.kind);
                let trouble = match (film.kind, &error) {
                    (Kind::Screen, _) => Trouble::NoScreen,
                    (_, VideoError::NotAllowed) => Trouble::CameraNotAllowed,
                    _ => Trouble::NoCamera,
                };
                _ = film.inputs.send(Input::NoPictures(film.call, film.kind, trouble));
            }
            if film.kind == Kind::Camera {
                film.views.mine.send_replace(None);
            }
        });
        Self { wishes }
    }

    pub fn tune(&self, bits: u32, room: bool) {
        self.wishes.bits.store(bits, Relaxed);
        self.wishes.room.store(room, Relaxed);
    }

    pub fn want_whole(&self) {
        self.wishes.whole.store(true, Relaxed);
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
            Source::Pretend => {
                // Two seconds that go around, made before they are needed.
                let make = |n| gpu.take(&pretend::picture(1280, 720, n));
                Self::Pretend {
                    pictures: (0..120).map(make).collect::<Result<_, _>>()?,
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

struct Film {
    call: Uuid,
    kind: Kind,
    joined: Instant,
    theirs: Vec<Coding>,
    wishes: Arc<Wishes>,
    inputs: mpsc::Sender<Input>,
    views: Views,
    compressor: Option<Compressor>,
    /// When the size of the pictures last changed.
    changed: Instant,
    /// Pictures before this are left out, because there is no room for so many.
    next: Duration,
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
            if matches!(error, VideoError::NotAllowed) || failures > MOST_FAILURES || self.wishes.stop.load(Relaxed) {
                return Err(error);
            }
            tracing::warn!("{:?} begins again: {error}", self.kind);
            self.compressor = None;
            self.wishes.whole.store(true, Relaxed);
            thread::sleep(Duration::from_millis(150) * failures);
        }
    }

    fn run(&mut self, source: &Source) -> Result<(), VideoError> {
        let Abilities { gpu, compresses, .. } = abilities().ok_or(VideoError::None)?;
        let coding = Coding::best(compresses, &self.theirs);
        let mut filming = Filming::start(gpu, source)?;
        let most = filming.most();
        _ = self.inputs.send(Input::Wants(self.call, self.kind, most.enough(coding)));
        // The last picture of a screen, which may have to be sent again although nothing on it moves.
        let mut still: Option<Texture> = None;
        while !self.wishes.stop.load(Relaxed) {
            let picture = filming.wait()?;
            let at = self.joined.elapsed();
            if let Some(picture) = &picture
                && self.kind == Kind::Camera
            {
                let (width, height) = self.views.showing.size(Place::Mine, picture.width, picture.height);
                let mine = gpu.show(picture, width, height)?;
                self.views.mine.send_replace(Some(Arc::new(mine)));
            }
            let is_screen = self.kind == Kind::Screen;
            let wants_again = is_screen && self.wishes.whole.load(Relaxed);
            let Some(picture) = picture.or_else(|| still.clone().filter(|_| wants_again)) else { continue };
            if is_screen {
                // A copy, because the screen needs its own back.
                still = Some(gpu.copy(&picture)?);
            }
            self.send(gpu, coding, &picture, at, most.pace)?;
        }
        Ok(())
    }

    fn send(
        &mut self,
        gpu: &Gpu,
        coding: Coding,
        picture: &Texture,
        at: Duration,
        most: u32,
    ) -> Result<(), VideoError> {
        let bits = self.wishes.bits.load(Relaxed);
        if bits == 0 || !self.wishes.room.load(Relaxed) || at < self.next {
            return Ok(());
        }
        let pace = if self.kind == Kind::Screen { pace(bits).clamp(5, 30) } else { pace(bits) }.min(most);
        let shape = Shape { width: picture.width, height: picture.height, pace };
        let shape = shape.within(SCREEN.height).fitting(coding, bits);
        let is_right = self.compressor.as_ref().is_some_and(|now| {
            let is_smaller = shape.height < now.shape.height || shape.pace < now.shape.pace;
            let same_side = shape.width.abs_diff(now.shape.width * shape.height / now.shape.height) <= 4;
            now.shape == shape || same_side && !is_smaller && self.changed.elapsed() < SETTLED
        });
        if !is_right {
            self.compressor = Some(Compressor::new(gpu, coding, shape, bits)?);
            self.changed = Instant::now();
        }
        let Some(compressor) = &mut self.compressor else { return Ok(()) };
        compressor.set_bits(bits);
        // A little early is fine, or every second picture of a camera with the same pace would be left out.
        self.next = at + Duration::from_secs(1) / compressor.shape.pace * 3 / 4;
        let whole = self.wishes.whole.swap(false, Relaxed);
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
        let Compressed { at, back, mut data } = compressed;
        data.push(code(coding));
        _ = self.inputs.send(Input::Shown(self.call, self.kind, Picture { at, back, data }));
        Ok(())
    }
}

/// Opens what arrives and shows it.
pub struct Opening {
    pictures: mpsc::Sender<(Kind, Picture, Instant)>,
    thread: Thread,
    views: Views,
}

impl Opening {
    pub fn start(call: Uuid, inputs: &mpsc::Sender<Input>, views: &Views) -> Self {
        let (pictures, arrived) = mpsc::channel();
        let (inputs, shown) = (inputs.clone(), views.clone());
        let thread = thread::spawn(move || open(call, &arrived, &inputs, &shown));
        Self { pictures, thread: thread.thread().clone(), views: views.clone() }
    }

    /// `later` is how much later than now it should be seen, to fit what is heard.
    pub fn open(&self, kind: Kind, picture: Picture, later: Duration) {
        _ = self.pictures.send((kind, picture, Instant::now() + later));
    }
}

impl Drop for Opening {
    fn drop(&mut self) {
        self.thread.unpark();
        self.views.camera.send_replace(None);
        self.views.screen.send_replace(None);
    }
}

fn open(call: Uuid, arrived: &mpsc::Receiver<(Kind, Picture, Instant)>, inputs: &mpsc::Sender<Input>, views: &Views) {
    let Some(Abilities { gpu, .. }) = abilities() else { return };
    let mut openers: [Option<Opener>; 2] = [None, None];
    while let Ok((kind, Picture { at, back, mut data }, due)) = arrived.recv() {
        let (place, opener) = match kind {
            Kind::Camera => (Place::Camera, &mut openers[0]),
            Kind::Screen => (Place::Screen, &mut openers[1]),
            _ => continue,
        };
        thread::sleep(due.saturating_duration_since(Instant::now()));
        let Some(coding) = data.pop().and_then(coding) else { continue };
        let show = || {
            if back == 0 && opener.as_ref().is_none_or(|opener| opener.coding != coding) {
                *opener = Some(Opener::new(gpu, coding)?);
            }
            // Without a beginning there is nothing to do but wait for one.
            let Some(opener) = opener.as_mut() else { return Err(VideoError::None) };
            let Some(picture) = opener.open(&Compressed { at, back, data })? else { return Ok(()) };
            let (width, height) = views.showing.size(place, picture.width, picture.height);
            views.seen(place).send_replace(Some(Arc::new(gpu.show(&picture, width, height)?)));
            Ok(())
        };
        if let Err(error) = show() {
            tracing::debug!("A picture does not open: {error}");
            *opener = None;
            _ = inputs.send(Input::Broken(call, kind));
        }
    }
    // Whoever hung up should not see the last picture forever.
    views.camera.send_replace(None);
    views.screen.send_replace(None);
}
