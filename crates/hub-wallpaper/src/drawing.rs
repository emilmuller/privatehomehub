//! Draws the wallpaper, on a thread of its own. It sleeps for most of the time.

use std::{
    num::NonZeroIsize,
    sync::{
        Arc,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use hub_gpu::{Gpu, Picture, Scene as _, Screen};
use hub_scenes::{Pace, Shot, Spot, Stage, pace};
use image::RgbaImage;
use jiff::Timestamp;
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};

use crate::{
    Behind, News, Order, Rests, Shows, Wallpaper,
    covered::{Part, seen_of_desktop},
    desktop::{Ask, Desktop, Pane, Told, beat_of_screen, is_full_screen, is_on_battery, is_remote},
    rate::{Rate, in_step},
};

/// How often it looks at what else happens on the screens.
const LOOK: Duration = Duration::from_millis(500);
/// For so long, orders can wait.
const NAP: Duration = Duration::from_millis(150);
/// With less of the desktop than this in view nothing moves. Somebody works in front of it.
const LEAST: f32 = 0.2;
/// How long it takes to slow down, and to get going.
const EASES: f32 = 1.2;
/// After this many failures in this time it gives up.
const FAILURES: usize = 4;
const LATELY: Duration = Duration::from_secs(600);

pub fn begin(shows: Shows, may_move: bool, news: impl Fn(News) + Send + 'static) -> Result<Wallpaper> {
    let (order, orders) = channel();
    let tell = order.clone();
    thread::Builder::new().name("wallpaper pictures".into()).spawn(move || {
        // SAFETY: only says how urgent this thread is.
        #[allow(unsafe_code)]
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
        let news = Box::new(news);
        if let Err(error) = draw(shows, may_move, tell, &orders, &news) {
            news(News::Failed(error));
        }
    })?;
    Ok(Wallpaper(order))
}

fn draw(
    shows: Shows,
    may_move: bool,
    tell: Sender<Order>,
    orders: &Receiver<Order>,
    news: &dyn Fn(News),
) -> Result<()> {
    let desktop = Desktop::begin(move |told| drop(tell.send(Order::Told(told))))?;
    let mut drawing = Drawing {
        desktop,
        news,
        view: View::new(&shows)?,
        rate: Rate::new(shows.pace()),
        shows,
        screens: Vec::new(),
        leaving: Vec::new(),
        is_opening: false,
        may_move,
        is_away: false,
        rests: None,
        looked: None,
        beat: None,
        drawn: Instant::now(),
        speed: 0.,
        life: 0.,
        failed: Vec::new(),
    };
    drawing.open();
    let done = drawing.go_on(orders);
    drawing.leave(orders);
    done
}

impl Shows {
    fn pace(&self) -> Pace {
        match self {
            Self::Scene { scene, .. } => pace(*scene),
            Self::Photo(_) => Pace::Turning,
        }
    }
}

/// What it shows, with everything that the graphics card needs for it.
enum View {
    Scene(Box<Stage>, Spot),
    Photo(Gpu, Arc<dyn Fn((u32, u32)) -> RgbaImage + Send + Sync>),
}

impl View {
    fn new(shows: &Shows) -> Result<Self> {
        Ok(match shows {
            Shows::Scene { scene, home } => Self::Scene(Box::new(Stage::new(*scene, Timestamp::now(), None)?), *home),
            Shows::Photo(fill) => Self::Photo(Gpu::find(None)?, fill.clone()),
        })
    }

    fn gpu(&self) -> &Gpu {
        match self {
            Self::Scene(stage, _) => stage.gpu(),
            Self::Photo(gpu, _) => gpu,
        }
    }
}

fn shot(home: Spot, size: (u32, u32), life: f64) -> Shot {
    Shot { size, moment: Timestamp::now(), home, life, lean: [0., 0.], arrived: 1., down: 0. }
}

struct OnScreen {
    pane: Pane,
    screen: Screen,
    /// How much of it is in view, from 0 to 1.
    seen: f32,
}

struct Drawing<'a> {
    desktop: Desktop,
    news: &'a dyn Fn(News),
    shows: Shows,
    view: View,
    rate: Rate,
    /// They belong to the graphics card of the view, unless new ones are about to open.
    screens: Vec<OnScreen>,
    /// They are behind the others, and go when those are there.
    leaving: Vec<OnScreen>,
    is_opening: bool,
    may_move: bool,
    is_away: bool,
    rests: Option<Rests>,
    looked: Option<Instant>,
    /// When the screen began with one of its pictures, and for how long it shows each of them.
    beat: Option<(Instant, Duration)>,
    /// When the last picture was due.
    drawn: Instant,
    /// How fast it moves, from 0 to 1.
    speed: f32,
    /// The seconds that it has moved for.
    life: f64,
    failed: Vec<Instant>,
}

impl Drawing<'_> {
    fn go_on(&mut self, orders: &Receiver<Order>) -> Result<()> {
        loop {
            let wait = self.due().map(|due| due.saturating_duration_since(Instant::now()));
            let first = match wait {
                // Windows is late by up to 16 ms when it wakes somebody who waits for something, but not after a sleep.
                Some(wait) if wait < NAP => {
                    thread::sleep(wait);
                    orders.try_recv().ok()
                }
                Some(wait) => match orders.recv_timeout(wait) {
                    Ok(order) => Some(order),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return Ok(()),
                },
                None => match orders.recv() {
                    Ok(order) => Some(order),
                    Err(_) => return Ok(()),
                },
            };
            for order in first.into_iter().chain(orders.try_iter()) {
                if matches!(order, Order::End) {
                    return Ok(());
                }
                if let Err(error) = self.take(order) {
                    self.begin_again(error)?;
                }
            }
            if self.is_opening || self.is_away {
                continue;
            }
            self.look();
            if let Err(error) = self.draw_if_due() {
                self.begin_again(error)?;
            }
        }
    }

    fn pace(&self) -> Pace {
        self.shows.pace()
    }

    /// When there is something to do next, if nobody says anything before that.
    fn due(&self) -> Option<Instant> {
        if self.is_opening || self.is_away || self.screens.is_empty() || matches!(self.view, View::Photo(..)) {
            return None;
        }
        Some(match self.looked {
            Some(looked) if self.rests.is_some() && self.speed == 0. => self.next().max(looked + LOOK),
            _ => self.next(),
        })
    }

    /// When the next picture is due.
    fn next(&self) -> Instant {
        in_step(self.drawn, self.rate.every(), self.beat)
    }

    fn open(&mut self) {
        if !std::mem::replace(&mut self.is_opening, true) {
            self.desktop.ask(Ask::Open);
        }
    }

    fn take(&mut self, order: Order) -> Result<()> {
        match order {
            Order::Show(shows) => {
                self.view = View::new(&shows)?;
                self.rate = Rate::new(shows.pace());
                (self.shows, self.speed) = (shows, 0.);
                self.open();
            }
            Order::MayMove(may_move) => {
                self.may_move = may_move;
                self.looked = None;
            }
            Order::Behind(give) => {
                // While others open, there is nothing to see yet, and somebody hears when there is.
                if !self.is_opening && !self.screens.is_empty() {
                    let _ = give.send(self.behind()?);
                }
            }
            Order::Told(Told::Opened(panes)) => self.fill(panes)?,
            Order::Told(Told::Done(windows)) => {
                if self.screens.iter().all(|one| windows.contains(&one.pane.window)) {
                    let old = std::mem::take(&mut self.leaving);
                    self.close(old);
                }
            }
            Order::Told(Told::Changed) => self.open(),
            Order::Told(Told::Away(is_away)) => {
                self.is_away = is_away;
                self.looked = None;
                if is_away {
                    self.speed = 0.;
                    self.say(Some(Rests::Away));
                }
            }
            // Whoever calls this has seen to it.
            Order::End => {}
        }
        Ok(())
    }

    /// Draws the first picture in new windows, and lets people see them.
    fn fill(&mut self, panes: Vec<Pane>) -> Result<()> {
        self.leaving.append(&mut self.screens);
        for pane in panes {
            let Part { left, top, right, bottom } = pane.place;
            let size = ((right - left).unsigned_abs(), (bottom - top).unsigned_abs());
            let window = NonZeroIsize::new(pane.window).context("a window without a number")?;
            // SAFETY: it stays open until `close` or `leave` has taken the screen away. If Explorer ends, it takes the
            // window along, and then Windows says so instead of drawing there.
            #[allow(unsafe_code)]
            let screen = unsafe { self.view.gpu().screen(window, size) }?;
            self.screens.push(OnScreen { pane, screen, seen: 1. });
        }
        self.is_opening = false;
        (self.looked, self.drawn) = (None, Instant::now());
        self.draw()?;
        self.desktop.ask(Ask::Show(self.screens.iter().map(|one| one.pane.window).collect()));
        (self.news)(News::Changed);
        Ok(())
    }

    fn close(&self, screens: Vec<OnScreen>) {
        let windows: Vec<_> = screens.iter().map(|one| one.pane.window).collect();
        drop(screens);
        if !windows.is_empty() {
            self.desktop.ask(Ask::Close(windows));
        }
    }

    /// Something went wrong, such as a new driver for the graphics card. That can happen, but not all the time.
    fn begin_again(&mut self, error: anyhow::Error) -> Result<()> {
        let now = Instant::now();
        self.failed.retain(|at| now - *at < LATELY);
        self.failed.push(now);
        if self.failed.len() > FAILURES {
            return Err(error);
        }
        tracing::warn!(error = format!("{error:#}"), "the wallpaper begins again");
        let old = self.screens.drain(..).chain(self.leaving.drain(..)).collect();
        self.close(old);
        thread::sleep(Duration::from_secs(1));
        self.view = View::new(&self.shows)?;
        self.open();
        Ok(())
    }

    /// Finds out whether anything should move now.
    fn look(&mut self) {
        let now = Instant::now();
        if matches!(self.view, View::Photo(..)) {
            self.say(None);
            return;
        }
        if self.looked.is_some_and(|looked| now - looked < LOOK) {
            return;
        }
        (self.looked, self.beat) = (Some(now), beat_of_screen());
        for one in &mut self.screens {
            one.seen = seen_of_desktop(one.pane.place);
        }
        let moves = self.pace() != Pace::Turning;
        let rests = if is_full_screen() {
            Some(Rests::FullScreen)
        } else if self.screens.iter().all(|one| one.seen < LEAST) {
            Some(Rests::Hidden)
        } else if !moves {
            None
        } else if !self.may_move {
            Some(Rests::NoMotion)
        } else if is_remote() {
            Some(Rests::Remote)
        } else if is_on_battery() {
            Some(Rests::Battery)
        } else if (!self.view.gpu().is_real || self.rate.is_too_slow(now)) && !is_tried_out() {
            Some(Rests::TooSlow)
        } else {
            None
        };
        self.say(rests);
    }

    fn say(&mut self, rests: Option<Rests>) {
        if self.rests != rests {
            tracing::debug!(?rests, takes = self.rate.takes(), "the wallpaper rests or goes on");
            self.rests = rests;
            (self.news)(News::Rests(rests));
        }
    }

    fn draw_if_due(&mut self) -> Result<()> {
        /// More than this and somebody has seen it stand still. It doesn't make up for that.
        const LATE: Duration = Duration::from_millis(100);
        let (now, due) = (Instant::now(), self.next());
        if matches!(self.view, View::Photo(..)) || now < due {
            return Ok(());
        }
        if self.pace() == Pace::Turning {
            // Otherwise as soon as somebody can see it.
            if self.rests.is_none() {
                self.drawn = now;
                self.draw()?;
                (self.news)(News::Changed);
            }
            return Ok(());
        }
        let at = if now - due > LATE { now } else { due };
        let passed = (at - self.drawn).min(LATE).as_secs_f32();
        self.drawn = at;
        self.speed = match self.rests {
            None => (self.speed + passed / EASES).min(1.),
            // Nobody sees how it stops.
            Some(Rests::Hidden | Rests::FullScreen | Rests::Away) => 0.,
            Some(_) => (self.speed - passed / EASES).max(0.),
        };
        if self.speed == 0. {
            return Ok(());
        }
        self.life += f64::from(passed * self.speed);
        self.draw()
    }

    /// One picture on every screen that somebody sees.
    fn draw(&mut self) -> Result<()> {
        let mut took = Duration::ZERO;
        // Something that turns slowly has to be there when a window moves away.
        let least = if self.pace() == Pace::Turning { 0. } else { LEAST };
        for one in self.screens.iter().filter(|one| one.seen >= least) {
            let Some(sheet) = one.screen.sheet(self.view.gpu())? else { continue };
            let drawing = Instant::now();
            match &mut self.view {
                View::Scene(stage, home) => stage.draw(&shot(*home, one.screen.size(), self.life), sheet.paper()),
                View::Photo(gpu, fill) => gpu.put(&fill(one.screen.size()), sheet.paper()),
            }
            sheet.show(self.view.gpu());
            self.view.gpu().finish()?;
            took += drawing.elapsed();
        }
        self.rate.learn(took, Instant::now());
        Ok(())
    }

    fn behind(&mut self) -> Result<Vec<Behind>> {
        let life = self.life;
        let picture = |view: &mut View, size| match view {
            View::Scene(stage, home) => stage.behind(&shot(*home, size, life)).map(tight),
            View::Photo(_, fill) => Ok(fill(size)),
        };
        let mut all = Vec::new();
        for one in &self.screens {
            let Part { left, top, .. } = one.pane.place;
            all.push(Behind { left, top, picture: picture(&mut self.view, one.screen.size())? });
        }
        Ok(all)
    }

    /// Lets the wallpaper of Windows come back.
    fn leave(mut self, orders: &Receiver<Order>) {
        let mut windows: Vec<_> = self.screens.iter().chain(&self.leaving).map(|one| one.pane.window).collect();
        if !windows.is_empty() {
            self.desktop.ask(Ask::Hide(windows.clone()));
            let until = Instant::now() + Duration::from_secs(1);
            while let Ok(order) = orders.recv_timeout(until.saturating_duration_since(Instant::now())) {
                match order {
                    Order::Told(Told::Done(done)) if done == windows => break,
                    // These came too late.
                    Order::Told(Told::Opened(panes)) => windows.extend(panes.iter().map(|pane| pane.window)),
                    _ => {}
                }
            }
        }
        // First what draws in the windows, and then they.
        self.screens.clear();
        self.leaving.clear();
        self.desktop.ask(Ask::Close(windows));
        self.desktop.ask(Ask::End);
    }
}

/// Without a graphics card it moves only for whoever tries it out, such as on a computer that somebody rents.
fn is_tried_out() -> bool {
    std::env::var_os("HUB_WALLPAPER_MOVES").is_some()
}

/// Without the bytes that the graphics card adds to each line.
fn tight(Picture { size: (width, height), bytes, stride }: Picture) -> RgbaImage {
    let line = width as usize * 4;
    let bytes = if stride as usize == line {
        bytes
    } else {
        bytes.chunks(stride as usize).flat_map(|whole| &whole[..line]).copied().collect()
    };
    RgbaImage::from_raw(width, height, bytes).unwrap_or_default()
}
