//! Says how smooth something that moves is: in front, next to a window that is in use, below one, and minimized. It
//! opens windows of its own, closes them after a minute, and prints a line for each part.
//!
//! ```sh
//! cargo run --release -p hub-ui --example smooth -- rain      # or clouds, or the name of a theme such as earth
//! ```

use std::time::{Duration, Instant};

use futures::FutureExt;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyWindowHandle, App, AsyncApp, Bounds, Context, Entity, Pixels, Point, Size, WeakEntity, Window, WindowBounds,
    canvas, div, point, px, size,
};
use hub_scenes::{Spot, Stage};
use hub_sky::{Glass, Sky, Weather};
use hub_ui::{
    ActiveStyle, MovingPicture, StyledText,
    live::{Beat, Good, Live, Scene, Smoothness},
    progress_ring, window_options,
};
use jiff::Timestamp;

const PLACE: (f64, f64) = (59.9, 10.7);
const FILM: (u32, u32) = (640, 360);

/// A page with a scene, a film and many words.
struct Page<S: Scene> {
    scene: Entity<Live<S>>,
    film: Entity<Film>,
    /// How often all of it was drawn.
    drawn: usize,
}

/// A bar that goes from left to right, as if somebody had filmed it.
struct Film {
    picture: Option<MovingPicture>,
    bytes: Vec<u8>,
    pictures: u32,
    began: Instant,
}

impl<S: Scene> Render for Page<S> {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn += 1;
        let style = cx.style();
        let rows =
            (0..40).map(|row| div().text_body(&style).child(format!("{row}: words beside something that moves")));
        div()
            .relative()
            .size_full()
            .bg(style.colors.window)
            .child(self.scene.clone())
            .child(div().absolute().inset_0().p(px(24.)).flex().flex_col().children(rows))
            .child(div().absolute().right(px(24.)).bottom(px(24.)).w(px(320.)).h(px(180.)).child(self.film.clone()))
            .child(div().absolute().right(px(24.)).top(px(24.)).child(progress_ring("ring", px(32.), cx)))
    }
}

impl Film {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        next(window, cx);
        let bytes = vec![255; (FILM.0 * FILM.1 * 4) as usize];
        Self { picture: None, bytes, pictures: 0, began: Instant::now() }
    }

    fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (wide, row) = (FILM.0 as usize, FILM.0 * 4);
        let bar = (self.began.elapsed().as_secs_f32() * 240.) as usize % wide;
        for (at, pixel) in self.bytes.chunks_exact_mut(4).enumerate() {
            let is_bar = (at % wide + wide - bar) % wide < 24;
            pixel.copy_from_slice(if is_bar { &[40, 200, 255, 255] } else { &[70, 40, 20, 255] });
        }
        let written = match &mut self.picture {
            Some(picture) => picture.write(&self.bytes, row, window),
            None => MovingPicture::new(FILM, &self.bytes, row, window).map(|picture| {
                self.picture = Some(picture);
                cx.notify();
            }),
        };
        match written {
            Ok(()) => self.pictures += 1,
            Err(error) => println!("the film stops: {error:#}"),
        }
    }
}

fn next(window: &mut Window, cx: &mut Context<Film>) {
    cx.on_next_frame(window, |film, window, cx| {
        film.show(window, cx);
        next(window, cx);
    });
}

impl Render for Film {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let film = cx.entity();
        let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, cx: &mut App| {
            if let Some(picture) = &film.read(cx).picture {
                picture.paint(bounds, window);
            }
        };
        canvas(|_, _, _| {}, paint).size_full()
    }
}

/// A window that lies in front.
struct Front;

impl Render for Front {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        div().size_full().p(px(24.)).bg(style.colors.window).text_body(&style).child("Test copy: this one is in use")
    }
}

fn sky(weather: Weather) -> impl FnMut(Beat, &mut Window, &mut App) -> (hub_sky::Shot, Good) {
    move |beat, _, _| {
        let shot = hub_sky::Shot {
            size: beat.size,
            scale: beat.scale,
            place: PLACE,
            moment: Timestamp::now(),
            weather,
            life: beat.life,
            drift: [beat.life * 0.004 * weather.wind, 0.],
            horizon: 0.86,
            glass: Glass::default(),
            words: None,
            list: 0.,
        };
        (shot, if weather.falls() { Good::Never } else { Good::Moving(hub_ui::live::DRIFTING) })
    }
}

fn planet(beat: Beat, _: &mut Window, _: &mut App) -> (hub_scenes::Shot, Good) {
    let home = Spot { latitude: PLACE.0, longitude: PLACE.1 };
    let (moment, lean) = (Timestamp::now(), [beat.lean.x, beat.lean.y]);
    let shot = hub_scenes::Shot { size: beat.size, moment, home, life: beat.life, lean, arrived: 1., down: 1. };
    (shot, Good::Moving(hub_ui::live::TURNING))
}

fn open<S: Scene>(
    what: String,
    cx: &mut App,
    scene: impl FnOnce(&mut Window, &mut Context<Live<S>>) -> Live<S> + 'static,
) where
    S: Send + 'static,
    S::Shot: Send + 'static,
{
    let place = Bounds { origin: point(px(120.), px(120.)), size: size(px(1100.), px(760.)) };
    let opening = gpui_kit::open_window(options(place), cx, |window, cx| {
        window.set_window_title("Test copy: smooth");
        let (scene, film) = (cx.new(|cx| scene(window, cx)), cx.new(|cx| Film::new(window, cx)));
        cx.new(|_| Page { scene, film, drawn: 0 })
    });
    cx.spawn(async move |cx| {
        let (window, page) = opening.await.expect("a window opens");
        measure(&what, window.into(), page.downgrade(), place, cx).await;
        cx.update(|cx| cx.quit());
    })
    .detach();
}

fn options(place: Bounds<Pixels>) -> gpui_kit::WindowOptions {
    gpui_kit::WindowOptions { window_bounds: Some(WindowBounds::Windowed(place)), ..window_options() }
}

async fn measure<S: Scene + 'static>(
    what: &str,
    window: AnyWindowHandle,
    page: WeakEntity<Page<S>>,
    place: Bounds<Pixels>,
    cx: &mut AsyncApp,
) {
    let part = async |name: &str, seconds: u64, cx: &mut AsyncApp| {
        // What just changed takes a moment, also until somebody notices that nothing can be seen.
        cx.background_executor().timer(Duration::from_millis(2500)).await;
        let look = |page: &mut Page<S>, cx: &mut Context<Page<S>>| {
            let film = page.film.update(cx, |film, _| std::mem::take(&mut film.pictures));
            (page.scene.update(cx, |scene, _| scene.smoothness()), film, page.drawn)
        };
        let Ok((_, _, before)) = page.update(cx, look) else { return };
        let began = Instant::now();
        cx.background_executor().timer(Duration::from_secs(seconds)).await;
        let Ok((Smoothness { pictures, longest, takes, size, is_direct }, film, drawn)) = page.update(cx, look) else {
            return;
        };
        let seconds = began.elapsed().as_secs_f32();
        println!(
            "{what}, {name}: {:.1} pictures/s, the longest for {} ms, each takes {:.1} ms, {}x{}, {}; film {:.1}/s; \
             page drawn {} times",
            pictures as f32 / seconds,
            longest.as_millis(),
            takes.as_secs_f32() * 1000.,
            size.0,
            size.1,
            if is_direct { "straight into the window" } else { "brought there" },
            film as f32 / seconds,
            drawn - before,
        );
    };
    part("in front", 6, cx).await;

    let beside = Bounds { origin: place.origin + point(px(700.), px(300.)), size: size(px(500.), px(400.)) };
    let front = lay_in_front(beside, cx).await;
    part("next to a window in use", 6, cx).await;
    close(front, cx);

    let over = |by: f32| Bounds {
        origin: place.origin - Point { x: px(by), y: px(by) },
        size: place.size + Size { width: px(by * 2.), height: px(by * 2.) },
    };
    let front = lay_in_front(over(40.), cx).await;
    part("below another window", 4, cx).await;
    close(front, cx);
    part("visible again", 3, cx).await;

    _ = window.update(cx, |_, window, _| window.minimize_window());
    part("minimized", 4, cx).await;
    _ = window.update(cx, |_, window, _| window.activate_window());
    part("back again", 3, cx).await;
}

async fn lay_in_front(place: Bounds<Pixels>, cx: &mut AsyncApp) -> AnyWindowHandle {
    let opening = cx.update(|cx| {
        gpui_kit::open_window(options(place), cx, |window, cx| {
            window.set_window_title("Test copy: in front");
            window.activate_window();
            cx.new(|_| Front)
        })
    });
    opening.await.expect("a window opens").0.into()
}

fn close(window: AnyWindowHandle, cx: &mut AsyncApp) {
    _ = window.update(cx, |_, window, _| window.remove_window());
}

fn main() {
    tracing_subscriber::fmt().with_max_level(tracing::Level::INFO).init();
    let what = std::env::args().nth(1).unwrap_or_else(|| "rain".into());
    let app = gpui_kit::application().with_assets(hub_ui::Assets);
    app.run(move |cx| {
        hub_ui::init(cx);
        cx.activate(true);
        let weather = Weather { low: 0.6, wind: 6., wind_from: 270., ..Weather::default() };
        let weather = match &what[..] {
            "rain" => Some(Weather { rain: 3., ..weather }),
            "clouds" => Some(weather),
            _ => None,
        };
        if let Some(weather) = weather {
            let set_up = |card: Option<String>| async move { Sky::new(card.as_deref()) }.boxed();
            return open(what, cx, move |window, cx| Live::new(set_up, sky(weather), window, cx).at_full_pace());
        }
        let Some(theme) = hub_themes::themes().iter().find(|theme| theme.id == what) else {
            println!("there is no theme {what}");
            return cx.quit();
        };
        let set_up = move |card: Option<String>| {
            async move { Stage::new(&theme.scene, Timestamp::now(), card.as_deref()) }.boxed()
        };
        open(what, cx, move |window, cx| Live::new(set_up, planet, window, cx));
    });
}
