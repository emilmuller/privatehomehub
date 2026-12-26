//! The scene of a theme in a view: the one behind the sign-in and Home, and small ones to choose from.

use std::{
    cell::Cell,
    rc::Rc,
    sync::{Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use futures::{FutureExt, channel::oneshot, future::BoxFuture};
use gpui_kit::{App, AppContext, Entity, Window};
use hub_extras::Extra;
use hub_scenes::{Shot, Spot, Stage};
use hub_themes::Scene;
use jiff::Timestamp;

use crate::{
    home_place,
    live::{DRIFTING, Good, KEEP, Live, Scene as _, TURNING},
    outside::Place,
};

/// Seconds that a scene takes to arrive when the window opens.
const ARRIVE: f32 = 2.6;
/// Seconds that it takes from there to come close, when somebody signs in.
const DOWN: f32 = 1.1;

/// When somebody came in. Shared between a scene and whoever shows it.
#[derive(Clone, Default)]
pub(crate) struct Down(Rc<Cell<Option<Instant>>>);

impl Down {
    /// Close from the first moment.
    pub fn already() -> Self {
        Self(Rc::new(Cell::new(Instant::now().checked_sub(Duration::from_secs_f32(DOWN)))))
    }

    pub fn is_down(&self) -> bool {
        self.0.get().is_some()
    }

    pub fn begin(&self) {
        if !self.is_down() {
            self.0.set(Some(Instant::now()));
        }
    }

    /// How long until it is close enough for something else to take over.
    pub fn until_close(&self) -> Duration {
        let passed = self.0.get().map_or(Duration::ZERO, |then| then.elapsed());
        Duration::from_secs_f32(DOWN * 0.45).saturating_sub(passed)
    }
}

/// Shows a scene. Look at [`Down`] for when it comes closer. `with` is for what else it should do.
pub(crate) fn show(
    scene: Scene,
    down: Down,
    window: &mut Window,
    cx: &mut App,
    with: impl FnOnce(Live<Stage>) -> Live<Stage>,
) -> Entity<Live<Stage>> {
    let pace = match &scene {
        Scene::Photo(photo) if photo.snow > 0. => Good::Never,
        Scene::Photo(_) => Good::Moving(DRIFTING),
        _ => Good::Moving(TURNING),
    };
    let instead = scene.clone();
    let whole = scene.clone();
    let set_up = move |card| set_up(whole.clone(), card);
    let direct = move |beat: crate::live::Beat, _: &mut Window, cx: &mut App| {
        let part = |since: f32, takes: f32| if beat.moves { (since / takes).min(1.) } else { 1. };
        let arrived = crate::motion::settle(part(beat.shown_for, ARRIVE));
        let down = down.0.get().map_or(0., |then| ease(part(then.elapsed().as_secs_f32(), DOWN)));
        let Place { latitude, longitude } = home_place(cx).unwrap_or_else(Place::of_this_computer);
        let shot = Shot {
            size: beat.size,
            moment: Timestamp::now(),
            home: Spot { latitude, longitude },
            life: beat.life,
            lean: [beat.lean.x, beat.lean.y],
            arrived,
            down,
        };
        let flies = arrived < 1. || (down > 0. && down < 1.);
        (shot, if flies { Good::Never } else { pace })
    };
    let is_missing = !is_here(&scene);
    cx.new(|cx| {
        let live = Live::new(set_up, direct, window, cx).or_show(move || hub_scenes::still(&instead));
        with(live.which_takes_long(is_missing))
    })
}

/// Whether the pictures that a scene is made of are on this computer. Otherwise they are downloaded when it is shown.
pub(crate) fn is_here(scene: &Scene) -> bool {
    hub_scenes::extra(scene).is_none_or(Extra::is_here)
}

/// A scene that was begun before there was a window for it.
static EXPECTED: Mutex<Option<(Scene, oneshot::Receiver<Stage>)>> = Mutex::new(None);

/// Begins to get a scene ready while there is no window yet, for when it is the first thing that somebody sees.
pub fn expect_scene(scene: Scene) {
    if scene == Scene::None || !is_here(&scene) {
        return;
    }
    let (give, take) = oneshot::channel();
    *EXPECTED.lock().unwrap_or_else(PoisonError::into_inner) = Some((scene.clone(), take));
    thread::spawn(move || {
        // If it does not work, whoever wants to see it finds that out as well.
        let Ok(stage) = Stage::new(&scene, Timestamp::now(), None) else { return };
        if give.send(stage).is_ok() {
            thread::sleep(KEEP);
            drop(expected(&scene));
        }
    });
}

fn expected(scene: &Scene) -> Option<oneshot::Receiver<Stage>> {
    let mut expected = EXPECTED.lock().unwrap_or_else(PoisonError::into_inner);
    expected.take_if(|(expected, _)| expected == scene).map(|(_, stage)| stage)
}

fn set_up(scene: Scene, card: Option<String>) -> BoxFuture<'static, anyhow::Result<Stage>> {
    async move {
        if let Some(expected) = expected(&scene)
            && let Ok(stage) = expected.await
            && card.as_ref().is_none_or(|card| stage.gpu().name == *card)
        {
            return Ok(stage);
        }
        if let Some(extra) = hub_scenes::extra(&scene) {
            extra.get_sometime().await;
        }
        Stage::new(&scene, Timestamp::now(), card.as_deref())
    }
    .boxed()
}

/// Slow at both ends, like everything that is heavy.
fn ease(t: f32) -> f32 {
    if t < 0.5 { 4. * t * t * t } else { 1. - (2. - 2. * t).powi(3) / 2. }
}
