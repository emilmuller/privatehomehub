//! Photos that move. Only one of them does at a time.

use std::{
    sync::Arc,
    time::Duration,
};

use gpui_kit::{Context, RenderImage, Task};
use hub_app::{Account, online};
use hub_media::{Clip, MediaError};
use hub_soundtrack::Soundtrack;
use hub_tasks::Instant;
use hub_ui::blue_first;
use image::RgbaImage;
use uuid::Uuid;

use crate::pictures::Pictures;

/// How long the still photo takes to become the moving one, and the other way round.
const MELT: f32 = 0.18;
/// How often it looks for the next picture. Phones make 30 in a second, some twice as many.
const LOOK: Duration = Duration::from_millis(7);

/// Somebody who only passes by with the pointer does not want to see it move.
const PATIENCE: Duration = Duration::from_millis(180);

/// How the photo that somebody looks at moves.
pub struct Movement {
    photo: Uuid,
    /// About how long the longer side of its pictures is.
    most: u32,
    /// Kept after the end, because people like to see it again.
    film: Option<Film>,
    image: Option<Arc<RenderImage>>,
    /// When it began to move, or to be still again.
    since: Instant,
    now: Now,
    aloud: bool,
    /// Dropping it stops everything.
    work: Option<Task<()>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Now {
    /// The film is on its way.
    Coming,
    Moving,
    Still,
}

#[derive(Clone)]
struct Film {
    clip: Arc<Clip>,
    /// Is worked out when it is wanted.
    video: Arc<Vec<u8>>,
}

impl Pictures {
    /// Shows once how a photo moves. `most` is about how many pixels its longer side has on the screen.
    pub fn play(&mut self, photo: Uuid, most: u32, aloud: bool, cx: &mut Context<Self>) {
        let same = self.movement.take_if(|movement| movement.photo == photo && movement.most >= most);
        self.forget_movement(cx);
        let film = same.and_then(|movement| {
            if let Some(image) = movement.image {
                cx.drop_image(image, None);
            }
            movement.film
        });
        let known = film.clone();
        let session = Account::session(cx);
        let fetch = async move {
            let film = match known {
                Some(film) => Ok::<_, MediaError>(film),
                None => {
                    let video = Arc::new(session.motion(photo).await?.to_vec());
                    let opened = hub_tasks::spawn_blocking(move || {
                        Clip::open(video.to_vec(), most).map(|clip| Film { clip: Arc::new(clip), video })
                    });
                    opened.await.expect("opening does not panic")
                }
            };
            let sound = match &film {
                Ok(film) if aloud => {
                    let video = film.video.clone();
                    hub_tasks::spawn_blocking(move || Soundtrack::of(video.to_vec())).await.ok().flatten()
                }
                _ => None,
            };
            Ok::<_, hub_client::Error>((film, sound))
        };
        let work = cx.spawn(async move |this, cx| {
            if !aloud {
                cx.background_executor().timer(PATIENCE).await;
            }
            let Ok(fetched) = this.update(cx, |_, cx| online(cx, fetch)) else { return };
            let (film, sound) = match fetched.await {
                Ok((Ok(film), sound)) => (film, sound),
                Ok((Err(error), _)) => return tracing::warn!(%error, "a photo cannot be moved"),
                Err(error) => return tracing::debug!(%error, "the movement of a photo did not arrive"),
            };
            let clip = film.clip.clone();
            let kept = this.update(cx, |this, _| {
                if let Some(movement) = &mut this.movement {
                    movement.film = Some(film);
                }
            });
            if kept.is_err() {
                return;
            }
            while !clip.is_ready() {
                cx.background_executor().timer(LOOK).await;
            }
            let began = Instant::now();
            let _heard = sound.map(|sound| sound.play());
            let mut last = None;
            loop {
                let at = began.elapsed().as_secs_f64();
                if at >= clip.seconds() {
                    break;
                }
                if let Some(shot) = clip.at(at).filter(|shot| last != Some(shot.at)) {
                    let clip = clip.clone();
                    last = Some(shot.at);
                    let image = cx.background_executor().spawn(async move {
                        let (width, height, pixels) = clip.paint(&shot);
                        // It is in the order of the screen already.
                        let pixels = RgbaImage::from_raw(width, height, pixels)?;
                        Some(blue_first(pixels))
                    });
                    let Some(image) = image.await else { return };
                    let shown = this.update(cx, |this, cx| {
                        let Some(movement) = &mut this.movement else { return };
                        if movement.now != Now::Moving {
                            (movement.now, movement.since) = (Now::Moving, Instant::now());
                        }
                        if let Some(old) = movement.image.replace(image) {
                            cx.drop_image(old, None);
                        }
                        this.changed(photo, cx);
                    });
                    if shown.is_err() {
                        return;
                    }
                }
                cx.background_executor().timer(LOOK).await;
            }
            let _ = this.update(cx, |this, cx| {
                if let Some(movement) = &mut this.movement {
                    movement.settle();
                    this.changed(photo, cx);
                }
            });
        });
        let (now, since) = (Now::Coming, Instant::now());
        self.movement = Some(Movement { photo, most, film, image: None, since, now, aloud, work: Some(work) });
        self.changed(photo, cx);
    }

    /// Lets a photo be still again.
    pub fn rest(&mut self, photo: Uuid, cx: &mut Context<Self>) {
        if let Some(movement) = self.movement.as_mut().filter(|movement| movement.photo == photo) {
            movement.work = None;
            movement.settle();
            self.changed(photo, cx);
        }
    }

    /// Whether it moves or is about to.
    pub fn is_moving(&self, photo: Uuid) -> bool {
        self.movement.as_ref().is_some_and(|movement| movement.photo == photo && movement.now != Now::Still)
    }

    /// The same, and to be heard.
    pub fn is_aloud(&self, photo: Uuid) -> bool {
        self.is_moving(photo) && self.movement.as_ref().is_some_and(|movement| movement.aloud)
    }

    /// What lies over the still photo at the moment, and how much of it is to be seen.
    pub(crate) fn moving(&self, photo: Uuid) -> Option<(Arc<RenderImage>, f32)> {
        let movement = self.movement.as_ref().filter(|movement| movement.photo == photo)?;
        let share = (movement.since.elapsed().as_secs_f32() / MELT).min(1.);
        let share = match movement.now {
            Now::Coming => return None,
            Now::Moving => share,
            Now::Still => 1. - share,
        };
        movement.image.clone().filter(|_| share > 0.).map(|image| (image, share))
    }

    fn forget_movement(&mut self, cx: &mut Context<Self>) {
        let Some(movement) = self.movement.take() else { return };
        if let Some(image) = movement.image {
            cx.drop_image(image, None);
            self.changed(movement.photo, cx);
        }
    }
}

impl Movement {
    fn settle(&mut self) {
        if self.now != Now::Still {
            (self.now, self.since) = (Now::Still, Instant::now());
        }
    }
}
