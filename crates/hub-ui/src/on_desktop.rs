//! Windows that belong to the desktop, such as widgets: in front of the wallpaper and its icons, and behind every other
//! window. They never take the keys, and are neither on the taskbar nor in Alt+Tab.
//!
//! The wallpaper is no secret, so such a window draws the part of it that is behind it and lays clear glass on that. That
//! costs nothing for as long as nothing changes, unlike glass that looks through the window.
//!
//! `HUB_WALLPAPER=photo.jpg` tries out how it looks: with that picture in place of the wallpaper, in front of all windows.
//!
//! Only Windows has the place for them so far. Elsewhere they are windows without a frame, which stay where they opened,
//! and they have glass only with `HUB_WALLPAPER`.

use std::{
    collections::HashSet,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use futures::{
    StreamExt,
    channel::mpsc::{UnboundedSender, unbounded},
};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyView, AnyWindowHandle, App, Bounds, Context, Corners, Entity, Global, Pixels, PlatformDisplay, RenderImage,
    Subscription, Window, WindowBackgroundAppearance, WindowBounds, WindowId, WindowKind, WindowOptions, canvas, div,
    point, px, size,
};
use hub_wallpaper::Behind;
use uuid::Uuid;

use crate::{
    ActiveStyle, OnGlass, Style, clear_glass, on_photo::beside_night, remove_system_shadow, see_through, window_options,
};

#[cfg(windows)]
#[path = "on_desktop/windows_11.rs"]
mod native;

/// Where nothing can lie on the desktop yet.
#[cfg(not(windows))]
mod native {
    use std::env;

    use gpui_kit::DisplayId;
    use image::imageops::FilterType;

    use super::*;

    pub fn stand(_: &Window, _: UnboundedSender<Told>) -> anyhow::Result<()> {
        Ok(())
    }
    pub fn put(_: isize, _: Place) {}
    pub fn seen_place(_: isize) -> Option<Place> {
        None
    }
    pub fn screen_of(_: DisplayId) -> Option<(Place, f32)> {
        None
    }
    pub fn screen_near(_: Place) -> Option<DisplayId> {
        None
    }
    pub fn wallpapers(screens: &[Place]) -> anyhow::Result<Vec<Wallpaper>> {
        let Some(picture) = env::var_os("HUB_WALLPAPER") else { return Ok(Vec::new()) };
        let picture = image::open(picture)?;
        let draw = |screen: &Place| {
            let (width, height) = (screen.width as u32, screen.height as u32);
            let mut picture = picture.resize_to_fill(width, height, FilterType::CatmullRom).into_rgba8();
            picture.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
            Wallpaper::new(*screen, &picture)
        };
        Ok(screens.iter().map(draw).collect())
    }
    pub fn on_other_wallpaper(_: impl FnMut() -> bool + Send + 'static) -> anyhow::Result<()> {
        Ok(())
    }
}

/// How long it takes to get to its place.
const GLIDE: Duration = Duration::from_millis(220);

/// How long it takes to come up, and to go when somebody removes it.
const COMES: Duration = Duration::from_millis(260);
const GOES: Duration = Duration::from_millis(160);

/// How thick the glass is while the app is light.
const LIGHT: f32 = 0.14;

/// A place on a screen, which may be gone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub screen: Uuid,
    /// From the upper left corner of that screen.
    pub bounds: Bounds<Pixels>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub id: Uuid,
    /// What the taskbar leaves of it, from its upper left corner.
    pub free: Bounds<Pixels>,
}

/// Somebody drags a window over the desktop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drag {
    Moving(Spot),
    Dropped(Spot),
}

/// Set while nothing may lie on the desktop, such as on a tablet on the wall that shows only one thing.
struct KeptFree;

impl Global for KeptFree {}

/// Whether windows can lie on the desktop of this system, or somebody tries out how that looks.
pub fn is_possible() -> bool {
    cfg!(windows) || std::env::var_os("HUB_WALLPAPER").is_some()
}

/// Whether they can right now.
pub fn has_place(cx: &App) -> bool {
    is_possible() && !cx.has_global::<KeptFree>()
}

/// Keeps the desktop free from now on, or no longer. Whoever has something there hears of it from [`on_screens`].
pub fn keep_free(is_free: bool, cx: &mut App) {
    if is_free == cx.has_global::<KeptFree>() {
        return;
    }
    if is_free {
        cx.set_global(KeptFree);
    } else {
        cx.remove_global::<KeptFree>();
    }
    cx.set_global(Changed);
}

/// How many windows the app has that do not lie on the desktop.
pub fn other_windows(cx: &App) -> usize {
    let there = cx.try_global::<There>();
    let is_there = |window: &AnyWindowHandle| there.is_some_and(|there| there.0.contains(&window.window_id()));
    cx.windows().iter().filter(|window| !is_there(window)).count()
}

/// Set when screens come, go or change.
struct Changed;

impl Global for Changed {}

/// Says when the place on the desktop changes: with [`keep_free`], and when screens come, go or change. The latter only as
/// long as there is a window.
pub fn on_screens(then: impl Fn(&mut App) + 'static, cx: &mut App) -> Subscription {
    cx.observe_global::<Changed>(then)
}

/// Where something is on all screens together, in their own pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place {
    left: i32,
    top: i32,
    width: i32,
    height: i32,
}

/// What the system says about a window.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(not(windows), allow(dead_code, reason = "no other system says anything yet"))]
enum Told {
    /// It is dragged, and its upper left corner should be here.
    Moved(i32, i32),
    Dropped,
    /// Screens came, went or changed.
    Screens,
    Wallpaper,
}

pub fn screens(cx: &App) -> Vec<Screen> {
    let about = |display: Rc<dyn PlatformDisplay>| {
        let (whole, free) = (display.bounds(), display.visible_bounds());
        Some(Screen { id: display.uuid().ok()?, free: Bounds { origin: free.origin - whole.origin, size: free.size } })
    };
    cx.displays().into_iter().filter_map(about).collect()
}

fn display(screen: Uuid, cx: &App) -> Option<Rc<dyn PlatformDisplay>> {
    cx.displays().into_iter().find(|display| display.uuid().is_ok_and(|id| id == screen))
}

/// The same in the pixels of a screen that has this many for each of ours.
fn pixels(bounds: Bounds<Pixels>, unit: f32) -> Place {
    let long = |length: Pixels| (length.as_f32() * unit).round() as i32;
    let Bounds { origin, size } = bounds;
    Place { left: long(origin.x), top: long(origin.y), width: long(size.width), height: long(size.height) }
}

/// Where a spot is in the pixels of all screens.
fn place_of(spot: Spot, cx: &App) -> Option<Place> {
    let (screen, unit) = native::screen_of(display(spot.screen, cx)?.id())?;
    let there = pixels(spot.bounds, unit);
    Some(Place { left: screen.left + there.left, top: screen.top + there.top, ..there })
}

/// The spot that something this large has there.
fn spot_at(place: Place, large: gpui_kit::Size<Pixels>, cx: &App) -> Option<Spot> {
    let display = cx.find_display(native::screen_near(place)?)?;
    let (screen, unit) = native::screen_of(display.id())?;
    let long = |pixels: i32| px(pixels as f32 / unit);
    let origin = point(long(place.left - screen.left), long(place.top - screen.top));
    Some(Spot { screen: display.uuid().ok()?, bounds: Bounds { origin, size: large } })
}

/// The windows that are there.
#[derive(Default)]
struct There(HashSet<WindowId>);

impl Global for There {}

/// Whether this is such a window. Nothing that opens in front of it has to stay inside of it.
pub(crate) fn is_on_desktop(window: &Window, cx: &App) -> bool {
    cx.try_global::<There>().is_some_and(|there| there.0.contains(&window.window_handle().window_id()))
}

type OnDrag = Rc<dyn Fn(Drag, &mut App) -> Option<Spot>>;

/// A window on the desktop. It stays open until [`Self::close`], also when nobody keeps this.
#[derive(Clone)]
pub struct OnDesktop(Entity<Pane>);

struct Pane {
    spot: Spot,
    radius: Pixels,
    /// Nothing until it has opened, which takes a moment.
    window: Option<(AnyWindowHandle, isize)>,
    is_closed: bool,
    /// Since when it goes.
    goes: Option<Instant>,
    /// Where it should be with the next picture.
    next: Option<Next>,
    on_drag: Option<OnDrag>,
}

#[derive(Clone, Copy)]
enum Next {
    Held(i32, i32),
    Glides { from: Place, to: Place, since: Instant },
}

impl OnDesktop {
    /// Opens a window with this in it, on clear glass with corners this round. Fails if the screen is not there.
    pub fn open<V: Render>(
        spot: Spot,
        radius: Pixels,
        cx: &mut App,
        build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
    ) -> anyhow::Result<Self> {
        let Some(display) = display(spot.screen, cx) else { anyhow::bail!("the screen is not connected") };
        let bounds = Bounds { origin: display.bounds().origin + spot.bounds.origin, size: spot.bounds.size };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            focus: false,
            kind: if cfg!(windows) { WindowKind::PopUp } else { WindowKind::Normal },
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            display_id: Some(display.id()),
            window_background: WindowBackgroundAppearance::Transparent,
            ..window_options()
        };
        let pane = Pane { spot, radius, window: None, is_closed: false, goes: None, next: None, on_drag: None };
        let pane = cx.new(|_| pane);
        let (tell, mut told) = unbounded();
        let opening = gpui_kit::open_window(options, cx, {
            let pane = pane.clone();
            move |window, cx| {
                let id = window.window_handle().window_id();
                cx.default_global::<There>().0.insert(id);
                remove_system_shadow(window);
                see_through(window, cx);
                if let Err(error) = native::stand(window, tell) {
                    tracing::warn!(%error, "a window doesn't lie on the desktop");
                }
                let inside = build(window, cx).into();
                cx.new(|cx| Surface::new(pane, inside, window, cx))
            }
        });
        let this = Self(pane);
        cx.spawn({
            let this = this.clone();
            async move |cx| {
                let window: AnyWindowHandle = match opening.await {
                    Ok((window, _)) => window,
                    Err(error) => return tracing::error!(%error, "nothing opens on the desktop"),
                };
                let number = window.update(cx, |_, window, _| crate::window::number_of(window)).ok().flatten();
                let place = cx.update(|cx| {
                    let is_closed = this.0.update(cx, |pane, _| {
                        pane.window = Some((window, number.unwrap_or_default()));
                        pane.is_closed
                    });
                    if is_closed {
                        this.close(cx);
                    }
                    place_of(this.0.read(cx).spot, cx)
                });
                // Windows calls back while it does this, so nothing of the app may be in use.
                if let (Some(number), Some(place)) = (number, place) {
                    native::put(number, place);
                }
                while let Some(one) = told.next().await {
                    let place = cx.update(|cx| this.hear(one, cx));
                    if let (Some(number), Some(place)) = (number, place) {
                        native::put(number, place);
                    }
                }
            }
        })
        .detach();
        Ok(this)
    }

    /// Where it is, or where it goes.
    pub fn spot(&self, cx: &App) -> Spot {
        self.0.read(cx).spot
    }

    /// Glides to another spot, and gets as large as that. Does nothing if the screen is not there.
    pub fn move_to(&self, spot: Spot, cx: &mut App) {
        let Some(to) = place_of(spot, cx) else { return };
        let number = self.0.read(cx).window.map(|(_, number)| number);
        let from = number.and_then(native::seen_place);
        let since = Instant::now();
        self.0.update(cx, |pane, cx| {
            pane.spot = spot;
            pane.next = from.map(|from| Next::Glides { from, to, since });
            cx.notify();
        });
        let (Some(from), Some(number)) = (from, number) else { return };
        if (from.width, from.height) == (to.width, to.height) {
            return;
        }
        // A window can't change its size while it is drawn, so this happens in between.
        self.0.update(cx, |pane, _| pane.next = None);
        let pane = self.0.clone();
        cx.spawn(async move |cx| {
            loop {
                let is_current = cx.update(|cx| {
                    let pane = pane.read(cx);
                    pane.spot == spot && pane.next.is_none() && !pane.is_closed
                });
                if !is_current {
                    return;
                }
                let (place, is_there) = between(from, to, since.elapsed());
                native::put(number, place);
                if is_there {
                    return;
                }
                cx.background_executor().timer(Duration::from_millis(7)).await;
            }
        })
        .detach();
    }

    /// Closes it as well, and lets somebody see that it goes.
    pub fn fade(&self, cx: &mut App) {
        self.0.update(cx, |pane, cx| {
            pane.goes = Some(Instant::now());
            cx.notify();
        });
        let this = self.clone();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(GOES).await;
            cx.update(|cx| this.close(cx));
        })
        .detach();
    }

    pub fn close(&self, cx: &mut App) {
        let window = self.0.update(cx, |pane, _| {
            pane.is_closed = true;
            pane.window.take()
        });
        if let Some((window, _)) = window {
            cx.default_global::<There>().0.remove(&window.window_id());
            // Whoever calls this may be in that window.
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            });
        }
    }

    /// Says when somebody drags it. It follows the pointer by itself, and after the drop it glides to the spot that comes
    /// back, if any does. A press that hardly moves is a click for what is in it.
    pub fn on_drag(&self, on_drag: impl Fn(Drag, &mut App) -> Option<Spot> + 'static, cx: &mut App) {
        self.0.update(cx, |pane, _| pane.on_drag = Some(Rc::new(on_drag)));
    }

    /// Gives back where it has to go at once, if it has to.
    fn hear(&self, told: Told, cx: &mut App) -> Option<Place> {
        let pane = self.0.read(cx);
        let (spot, on_drag, number) = (pane.spot, pane.on_drag.clone(), pane.window?.1);
        let say = |drag, cx: &mut App| on_drag.as_ref().and_then(|on_drag| on_drag(drag, cx));
        match told {
            Told::Moved(left, top) => {
                let place = Place { left, top, ..native::seen_place(number)? };
                let spot = spot_at(place, spot.bounds.size, cx)?;
                self.0.update(cx, |pane, cx| {
                    (pane.spot, pane.next) = (spot, Some(Next::Held(left, top)));
                    cx.notify();
                });
                say(Drag::Moving(spot), cx);
            }
            Told::Dropped => {
                if let Some(spot) = say(Drag::Dropped(spot), cx) {
                    self.move_to(spot, cx);
                }
            }
            Told::Wallpaper => look_again(cx),
            Told::Screens => {
                look_again(cx);
                cx.set_global(Changed);
                return place_of(spot, cx);
            }
        }
        None
    }
}

/// Where something is on its way after this long, and whether it has arrived.
fn between(from: Place, to: Place, after: Duration) -> (Place, bool) {
    let t = (after.as_secs_f64() / GLIDE.as_secs_f64()).min(1.);
    let share = 1. - (1. - t).powi(3);
    let along = |from: i32, to: i32| from + (f64::from(to - from) * share).round() as i32;
    let place = Place {
        left: along(from.left, to.left),
        top: along(from.top, to.top),
        width: along(from.width, to.width),
        height: along(from.height, to.height),
    };
    (place, t >= 1.)
}

/// All of such a window.
struct Surface {
    pane: Entity<Pane>,
    inside: AnyView,
    /// The parts of the wallpaper that the renderer keeps for this window.
    kept: Vec<Arc<RenderImage>>,
    /// Since when somebody can see it, which begins with the wallpaper that is behind it.
    comes: Option<Instant>,
}

impl Surface {
    fn new(pane: Entity<Pane>, inside: AnyView, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Style::follow_system(window, cx).into_iter().for_each(|it| it.detach());
        cx.observe(&pane, |_, _, cx| cx.notify()).detach();
        if cx.try_global::<Wallpapers>().is_none() {
            watch(window.scale_factor(), cx);
        }
        cx.observe_global::<Wallpapers>(|_, cx| cx.notify()).detach();
        Self { pane, inside, kept: Vec::new(), comes: None }
    }

    /// Moves the window along with the picture that is about to be drawn, so that the wallpaper in it stays where it is.
    fn go_on(&self, window: &Window, cx: &mut Context<Self>) -> Option<Place> {
        let Some(number) = crate::window::number_of(window) else {
            return Some(pixels(window.bounds(), window.scale_factor()));
        };
        let now = native::seen_place(number)?;
        let (place, is_there) = match self.pane.read(cx).next {
            None => return Some(now),
            Some(Next::Held(left, top)) => (Place { left, top, ..now }, true),
            Some(Next::Glides { from, to, since }) => between(from, to, since.elapsed()),
        };
        native::put(number, place);
        if is_there {
            self.pane.update(cx, |pane, _| pane.next = None);
        } else {
            window.request_animation_frame();
        }
        Some(place)
    }

    /// How much of it somebody sees while it comes or goes.
    fn light(&mut self, window: &Window, cx: &App) -> f32 {
        if self.comes.is_none() && cx.try_global::<Wallpapers>().is_none_or(|all| all.is_known) {
            self.comes = Some(Instant::now());
        }
        let share = |since: Option<Instant>, long: Duration| {
            since.map_or(0., |since| (since.elapsed().as_secs_f32() / long.as_secs_f32()).min(1.))
        };
        let (came, gone) = (share(self.comes, COMES), share(self.pane.read(cx).goes, GOES));
        if self.comes.is_some() && came < 1. || gone > 0. {
            window.request_animation_frame();
        }
        (1. - (1. - came).powi(2)) * (1. - gone)
    }

    /// The parts of the wallpaper behind the window, and where they are in it.
    fn behind(&mut self, place: Place, window: &mut Window, cx: &App) -> Vec<(Bounds<Pixels>, Arc<RenderImage>)> {
        let unit = window.scale_factor();
        let long = |pixels: i32| px(pixels as f32 / unit);
        let all = cx.try_global::<Wallpapers>().into_iter().flat_map(|all| &all.screens);
        let tiles = all.flat_map(|screen| screen.tiles.iter().filter(|(tile, _)| overlap(*tile, place)));
        let behind: Vec<_> = tiles
            .map(|(tile, picture)| {
                let origin = point(long(tile.left - place.left), long(tile.top - place.top));
                (Bounds { origin, size: size(long(tile.width), long(tile.height)) }, picture.clone())
            })
            .collect();
        for gone in self.kept.extract_if(.., |kept| !behind.iter().any(|(_, picture)| picture.id == kept.id)) {
            if let Err(error) = window.drop_image(gone) {
                tracing::debug!(%error, "a part of the wallpaper stays in memory");
            }
        }
        for (_, picture) in &behind {
            if !self.kept.iter().any(|kept| kept.id == picture.id) {
                self.kept.push(picture.clone());
            }
        }
        behind
    }
}

fn overlap(one: Place, other: Place) -> bool {
    one.left < other.left + other.width
        && other.left < one.left + one.width
        && one.top < other.top + other.height
        && other.top < one.top + one.height
}

impl Render for Surface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        beside_night(cx, |cx| self.view(window, cx))
    }
}

impl Surface {
    fn view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let place = self.go_on(window, cx);
        let behind = place.map(|place| self.behind(place, window, cx)).unwrap_or_default();
        let light = self.light(window, cx);
        let radius = self.pane.read(cx).radius;
        // Dark words need more light behind them than white ones need shade.
        let glass = clear_glass(radius).thick(if cx.style().dark { 0. } else { LIGHT });
        let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
            for (at, picture) in behind {
                // Only what is at a corner of the window is round there.
                let round = |is_there: bool| if is_there { radius } else { px(0.) };
                let (left, right) = (at.left() <= bounds.left(), at.right() >= bounds.right());
                let (top, bottom) = (at.top() <= bounds.top(), at.bottom() >= bounds.bottom());
                let corners = Corners {
                    top_left: round(left && top),
                    top_right: round(right && top),
                    bottom_right: round(right && bottom),
                    bottom_left: round(left && bottom),
                };
                if let Err(error) = window.paint_image(bounds.intersect(&at), at, corners, picture, 0, false) {
                    tracing::warn!(%error, "the wallpaper can't be drawn");
                }
            }
        };
        let inside = div().relative().size_full().rounded(radius).overflow_hidden().child(self.inside.clone());
        div()
            .size_full()
            .relative()
            .opacity(light)
            .child(canvas(|_, _, _| {}, paint).absolute().inset_0())
            .child(div().size_full().on_glass(glass).child(inside))
    }
}

/// How large the parts are that a wallpaper is cut into, so that each window only keeps the few that are behind it.
const TILE: u32 = 512;

/// What the wallpaper is on one screen, with as many pixels as that has.
struct Wallpaper {
    tiles: Vec<(Place, Arc<RenderImage>)>,
}

impl Wallpaper {
    /// Takes the picture of a whole screen, with its colors in the order that the renderer wants.
    fn new(screen: Place, picture: &image::RgbaImage) -> Self {
        let (width, height) = picture.dimensions();
        let corners = (0..height).step_by(TILE as usize);
        let corners = corners.flat_map(|top| (0..width).step_by(TILE as usize).map(move |left| (left, top)));
        let cut = |(left, top): (u32, u32)| {
            let (width, height) = (TILE.min(width - left), TILE.min(height - top));
            let part = image::imageops::crop_imm(picture, left, top, width, height).to_image();
            let place = Place {
                left: screen.left + left as i32,
                top: screen.top + top as i32,
                width: width as i32,
                height: height as i32,
            };
            (place, Arc::new(RenderImage::new(vec![image::Frame::new(part)])))
        };
        Self { tiles: corners.map(cut).collect() }
    }
}

/// One picture for each screen, which all windows share.
struct Wallpapers {
    screens: Vec<Wallpaper>,
    /// Whether somebody has looked. Until then, a window would be there without its glass for a moment.
    is_known: bool,
    look: UnboundedSender<()>,
}

impl Global for Wallpapers {}

/// Pictures of a wallpaper of our own, one for each screen. None while there is none. It may take a moment.
pub type OurWallpaper = Arc<dyn Fn() -> Option<Vec<Behind>> + Send + Sync>;

struct Ours(OurWallpaper);

impl Global for Ours {}

/// Says what to show behind the glass in place of the wallpaper of the system. Say when that looks different, see
/// [`look_again`].
pub fn set_wallpaper(ours: OurWallpaper, cx: &mut App) {
    cx.set_global(Ours(ours));
    look_again(cx);
}

/// What is behind the windows now.
fn seen(screens: &[Place], ours: Option<OurWallpaper>) -> anyhow::Result<Vec<Wallpaper>> {
    let Some(ours) = ours.and_then(|ours| ours()) else { return Ok(native::wallpapers(screens)?) };
    let one = |Behind { left, top, picture }: Behind| {
        let (width, height) = (picture.width() as i32, picture.height() as i32);
        Wallpaper::new(Place { left, top, width, height }, &picture)
    };
    Ok(ours.into_iter().map(one).collect())
}

/// The wallpaper has changed.
pub fn look_again(cx: &App) {
    if let Some(all) = cx.try_global::<Wallpapers>() {
        let _ = all.look.unbounded_send(());
    }
}

/// Keeps the wallpapers as they are on the screens. Windows itself knows where these are, and elsewhere all of them have
/// this many pixels for each of ours.
fn watch(unit: f32, cx: &mut App) {
    let (look, mut looks) = unbounded();
    let _ = look.unbounded_send(());
    cx.set_global(Wallpapers { screens: Vec::new(), is_known: false, look: look.clone() });
    if let Err(error) = native::on_other_wallpaper(move || look.unbounded_send(()).is_ok()) {
        tracing::warn!(%error, "nobody hears about another wallpaper");
    }
    cx.spawn(async move |cx| {
        while looks.next().await.is_some() {
            // Windows says it a few times for each, and before the picture is there.
            cx.background_executor().timer(Duration::from_millis(150)).await;
            while looks.try_recv().is_ok() {}
            let (screens, ours) = cx.update(|cx| {
                let screens: Vec<_> = cx.displays().iter().map(|it| pixels(it.bounds(), unit)).collect();
                (screens, cx.try_global::<Ours>().map(|ours| ours.0.clone()))
            });
            let found = cx.background_executor().spawn(async move { seen(&screens, ours) }).await;
            cx.update(|cx| {
                let all = cx.global_mut::<Wallpapers>();
                all.is_known = true;
                match found {
                    Ok(screens) => all.screens = screens,
                    Err(error) => tracing::warn!(%error, "the wallpaper isn't known"),
                }
            });
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wallpaper_is_cut_without_a_gap() {
        let screen = Place { left: -1200, top: 40, width: 1200, height: 700 };
        let tiles = Wallpaper::new(screen, &image::RgbaImage::new(1200, 700)).tiles;
        assert_eq!(tiles.len(), 6);
        assert_eq!(tiles.iter().map(|(it, _)| it.width * it.height).sum::<i32>(), 1200 * 700);
        assert_eq!(tiles[5].0, Place { left: -1200 + 1024, top: 40 + 512, width: 176, height: 188 });
        let behind = Place { left: -700, top: 100, width: 246, height: 246 };
        assert_eq!(tiles.iter().filter(|(tile, _)| overlap(*tile, behind)).count(), 2);
    }

    #[test]
    fn it_glides_from_one_place_to_the_other() {
        let from = Place { left: 0, top: 0, width: 100, height: 100 };
        let to = Place { left: 200, top: -100, width: 300, height: 100 };
        assert_eq!(between(from, to, Duration::ZERO), (from, false));
        assert_eq!(between(from, to, GLIDE), (to, true));
        let (half, is_there) = between(from, to, GLIDE / 2);
        assert!(!is_there && half.left > 100 && half.left < 200 && half.top < -50, "{half:?}");
    }
}
