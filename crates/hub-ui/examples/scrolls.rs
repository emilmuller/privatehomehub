//! Checks that the wheel moves one thing at a time, and that a box in a page shows its bar. It opens a window of its own with
//! a chat and a page, which both have a box in them, turns the wheel by itself, and prints a line for each check. On Windows
//! it moves the real mouse, so don't touch it in the meantime.
//!
//! ```sh
//! cargo run -p hub-ui --example scrolls
//! cargo run -p hub-ui --example scrolls -- sh -c 'import -window root /tmp/$0.png'    # with pictures, here on Linux
//! ```

use std::{cell::Cell, process::Command, rc::Rc, time::Duration};

use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AsyncApp, Bounds, Context, Div, Entity, Pixels, Point, ScrollHandle,
    StyleRefinement, Window, WindowBounds, WindowOptions, canvas, div, point, px, size,
};
use hub_ui::{ActiveStyle, Scrolls, StyledText, glides, messages, window_options};

const MESSAGES: usize = 40;
/// The one with the box, so that there is enough above and below it.
const WITH_BOX: usize = 20;
/// Between two steps of the wheel.
const STEP: Duration = Duration::from_millis(120);
/// After it, a glide is over, and the next step is for what is at the pointer then.
const REST: Duration = Duration::from_millis(600);

/// A box, and where it is.
#[derive(Clone, Default)]
struct Inner {
    scroll: ScrollHandle,
    at: Rc<Cell<Bounds<Pixels>>>,
}

impl Inner {
    fn around(&self, content: impl IntoElement) -> Div {
        let at = self.at.clone();
        let look = canvas(move |bounds, _, _| at.set(bounds), |_, _, _, _| {}).absolute().inset_0();
        div().relative().child(content).child(look)
    }

    /// How far it is scrolled, and how far what it is in is.
    fn places(&self) -> (f32, f32) {
        (-f32::from(self.scroll.offset().y), -f32::from(self.at.get().top()))
    }
}

struct Page {
    chat: Entity<MessageScrollerState>,
    scroll: ScrollHandle,
    in_chat: Inner,
    in_page: Inner,
    sideways: Inner,
}

fn output(id: &'static str, inner: &Inner, cx: &App) -> Div {
    let style = cx.style();
    let lines = (1..=30).map(|line| div().child(format!("{line:>3}  drwxr-xr-x  hub  4096  what it printed")));
    let output = div()
        .id(id)
        .w_full()
        .max_h(px(220.))
        .px(px(12.))
        .py(px(10.))
        .rounded(px(10.))
        .bg(style.colors.subtle_hover)
        .text_code(&style)
        .text_color(style.colors.text_secondary)
        .track_scroll(&inner.scroll)
        .scrolls()
        .children(lines);
    inner.around(output)
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let words = |at: usize| format!("{at}: somebody wrote a few words here, as people do in a chat");
        let in_chat = self.in_chat.clone();
        let message = move |at: usize, _: &mut Window, cx: &mut App| -> AnyElement {
            let words = div().py(px(8.)).text_body(&cx.style()).child(words(at));
            div()
                .px(px(40.))
                .child(words)
                .when(at == WITH_BOX, |this| this.child(output("output", &in_chat, cx)))
                .into_any_element()
        };
        let chat = MessageScroller::new("messages", self.chat.clone(), message);
        let chat = messages("chat", &self.chat, chat, StyleRefinement::default());
        let cards = (1..=12).map(|card| {
            div()
                .flex_none()
                .w(px(140.))
                .h(px(70.))
                .p(px(10.))
                .rounded(px(10.))
                .bg(style.colors.subtle_hover)
                .child(format!("Card {card}"))
        });
        let cards = div()
            .id("cards")
            .flex()
            .gap(px(10.))
            .pb(px(14.))
            .track_scroll(&self.sideways.scroll)
            .scrolls_sideways()
            .children(cards);
        let line = |at: usize| div().py(px(8.)).text_body(&style).child(format!("{at}: a line of a page"));
        let page = div()
            .id("page")
            .size_full()
            .px(px(40.))
            .track_scroll(&self.scroll)
            .scrolls()
            .children((1..=12).map(line))
            .child(output("page-output", &self.in_page, cx))
            .children((13..=18).map(line))
            .child(self.sideways.around(cards))
            .children((19..=50).map(line));
        div()
            .size_full()
            .flex()
            .bg(style.colors.pane)
            .text_color(style.colors.text)
            .child(glides())
            .child(div().w(px(480.)).h_full().child(chat))
            .child(div().flex_1().min_w_0().h_full().child(page))
    }
}

#[cfg(windows)]
mod hand {
    use super::*;

    #[expect(unsafe_code, reason = "the real mouse")]
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetCursorPos(x: i32, y: i32) -> i32;
        fn mouse_event(flags: u32, x: u32, y: u32, data: i32, extra: usize);
    }

    pub fn go(window: &mut Window, to: Point<Pixels>, _: &mut App) {
        let (at, scale) = (window.bounds().origin + to, window.scale_factor());
        #[expect(unsafe_code, reason = "two whole numbers")]
        unsafe {
            SetCursorPos((f32::from(at.x) * scale) as i32, (f32::from(at.y) * scale) as i32)
        };
    }

    pub fn turn(_: &mut Window, _: Point<Pixels>, steps: i32, _: &mut App) {
        const WHEEL: u32 = 0x0800;
        #[expect(unsafe_code, reason = "no pointers")]
        unsafe {
            mouse_event(WHEEL, 0, 0, steps * 120, 0)
        };
    }
}

#[cfg(not(windows))]
mod hand {
    use gpui_kit::{MouseMoveEvent, PlatformInput, ScrollDelta, ScrollEvent};

    use super::*;

    pub fn go(window: &mut Window, to: Point<Pixels>, cx: &mut App) {
        window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: to, ..Default::default() }), cx);
    }

    pub fn turn(window: &mut Window, position: Point<Pixels>, steps: i32, cx: &mut App) {
        let delta = ScrollDelta::Lines(point(0., steps as f32 * 3.));
        window.dispatch_event(PlatformInput::Scroll(ScrollEvent { position, delta, ..Default::default() }), cx);
    }
}

struct Checks<'a> {
    window: AnyWindowHandle,
    cx: &'a mut AsyncApp,
    at: Point<Pixels>,
    went_wrong: usize,
}

impl Checks<'_> {
    async fn wait(&self, time: Duration) {
        self.cx.background_executor().timer(time).await;
    }

    /// On a slow computer, a glide takes longer.
    async fn settle(&self, inner: &Inner) {
        let mut before = None;
        while before.replace(inner.places()) != Some(inner.places()) {
            self.wait(REST).await;
        }
    }

    async fn go(&mut self, to: Point<Pixels>) {
        self.at = to;
        _ = self.window.update(self.cx, |_, window, cx| hand::go(window, to, cx));
        self.wait(STEP).await;
        // A window can have something of its own around what is in it, such as a title bar.
        let off = self.window.update(self.cx, |_, window, _| to - window.mouse_position()).unwrap_or_default();
        if off.x.abs() > px(1.) || off.y.abs() > px(1.) {
            _ = self.window.update(self.cx, |_, window, cx| hand::go(window, to + off, cx));
            self.wait(STEP).await;
            let now = self.window.update(self.cx, |_, window, _| window.mouse_position());
            println!("the pointer was off by {off:?}, and is at {now:?} instead of {to:?}");
        }
    }

    async fn turn(&mut self, steps: i32) {
        for _ in 0..steps.abs() {
            let at = self.at;
            _ = self.window.update(self.cx, |_, window, cx| hand::turn(window, at, steps.signum(), cx));
            self.wait(STEP).await;
        }
    }

    /// Turns the wheel, and says whether the box and what it is in moved as they should.
    async fn check(&mut self, what: &str, inner: &Inner, steps: i32, moves: (bool, bool)) {
        let before = inner.places();
        self.turn(steps).await;
        self.settle(inner).await;
        let after = inner.places();
        let moved = ((after.0 - before.0).abs() > 0.5, (after.1 - before.1).abs() > 0.5);
        let verdict = if moved == moves { "ok" } else { "WRONG" };
        self.went_wrong += usize::from(moved != moves);
        println!(
            "{verdict:>5}  {what}: the box went {:.0}, what it is in {:.0}",
            after.0 - before.0,
            after.1 - before.1
        );
    }

    /// Until it is in the middle, with the pointer beside it.
    async fn find(&mut self, beside: Point<Pixels>, inner: &Inner, high: Pixels) {
        self.go(beside).await;
        for _ in 0..60 {
            let at = inner.at.get();
            let off = at.center().y - high / 2.;
            if at.size.height > px(0.) && off.abs() < px(60.) {
                break;
            }
            self.turn(if at.size.height == px(0.) || off < px(0.) { 1 } else { -1 }).await;
        }
        self.settle(inner).await;
    }

    async fn all(&mut self, name: &str, beside: Point<Pixels>, inner: &Inner, high: Pixels) {
        self.find(beside, inner, high).await;
        self.go(inner.at.get().center()).await;
        self.check(&format!("{name}, down in the box"), inner, -2, (true, false)).await;
        self.check(&format!("{name}, up in the box"), inner, 1, (true, false)).await;
        self.check(&format!("{name}, down to the end of the box and on"), inner, -12, (true, false)).await;
        self.check(&format!("{name}, down again after a rest"), inner, -1, (false, true)).await;
        self.check(&format!("{name}, up again in the box"), inner, 2, (true, false)).await;
        self.go(point(beside.x, self.at.y)).await;
        self.check(&format!("{name}, beside the box"), inner, 1, (false, true)).await;
    }
}

fn main() {
    tracing_subscriber::fmt().with_max_level(tracing::Level::WARN).init();
    let camera: Vec<String> = std::env::args().skip(1).collect();
    gpui_kit::application().with_assets(hub_ui::Assets).run(move |cx| {
        hub_ui::init(cx);
        // Also where the system is told to keep still, as on a server.
        cx.set_reduce_motion(false);
        cx.activate(true);
        // It fits on the small screen of a server.
        let high = px(640.);
        let place = Bounds { origin: point(px(20.), px(20.)), size: size(px(960.), high) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(place)), ..window_options() };
        let (in_chat, in_page, sideways) = (Inner::default(), Inner::default(), Inner::default());
        let (chat_box, page_box, cards) = (in_chat.clone(), in_page.clone(), sideways.clone());
        let opening = gpui_kit::open_window(options, cx, |window, cx| {
            window.set_window_title("Test copy: scrolls");
            let chat = cx.new(|cx| MessageScrollerState::new(MESSAGES, cx));
            cx.new(|_| Page { chat, scroll: ScrollHandle::new(), in_chat, in_page, sideways })
        });
        cx.spawn(async move |cx| {
            let (window, _) = opening.await.expect("a window opens");
            let mut checks = Checks { window, cx, at: Point::default(), went_wrong: 0 };
            let picture = async |name: &str, checks: &Checks<'_>| {
                let Some((program, rest)) = camera.split_first() else { return };
                let mut take = Command::new(program);
                take.args(rest).arg(name);
                let taken = checks.cx.background_spawn(async move { take.status() }).await;
                println!("picture {name}: {taken:?}");
            };
            checks.wait(Duration::from_secs(2)).await;
            checks.all("chat", point(px(20.), high / 2.), &chat_box, high).await;
            checks.all("page", point(px(500.), high / 2.), &page_box, high).await;
            // Long enough for every bar that goes away.
            checks.go(point(px(20.), high - px(20.))).await;
            checks.wait(Duration::from_secs(2)).await;
            picture("rest", &checks).await;
            checks.find(point(px(500.), high / 2.), &cards, high).await;
            checks.go(cards.at.get().center()).await;
            checks.check("page, over a row that goes sideways", &cards, -1, (false, true)).await;
            let stays = cards.scroll.offset().x == px(0.);
            println!("{:>5}  the row stays where it is", if stays { "ok" } else { "WRONG" });
            picture("row", &checks).await;
            let went_wrong = checks.went_wrong + usize::from(!stays);
            println!("{went_wrong} of 14 went wrong");
            std::process::exit(i32::from(went_wrong > 0));
        })
        .detach();
    });
}
