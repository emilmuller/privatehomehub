//! Says how smoothly things open and close: what floats beside a button, a menu, a list to choose from, the words that
//! explain a button, and a dialog. It opens a window of its own, clicks in it by itself, and prints a line for each, first
//! for the first time and then for the times after that.
//!
//! ```sh
//! cargo run --release -p hub-ui --example opens              # with the effects that suit this computer
//! cargo run --release -p hub-ui --example opens -- all       # or reduced, or off
//! ```

use std::time::{Duration, Instant};

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyWindowHandle, App, AsyncApp, Bounds, Context, Entity, FocusHandle, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, Task, Window, WindowBounds,
    WindowOptions, div, point,
    profiler::{
        journal::{ForegroundEvent, ForegroundJournalCollector, ForegroundJournalEntry, IntervalBoundary},
        set_trace_enabled,
    },
    px, size,
};
use hub_ui::{
    ActiveStyle, Button, Choice, Coming, Effects, EffectsChoice, Field, Icon, Picked, StyledText, about_effects,
    close_dialogs, dialog_buttons, dialog_content, flyout, init_effects, menu, menu_layer, open_dialog, window_options,
};

/// Each button is as wide as this, side by side.
const STEP: f32 = 180.;
const TOP: f32 = 60.;
/// Nothing is here.
const NOWHERE: Point<Pixels> = Point { x: px(1000.), y: px(30.) };
/// So long after a click everything stands still.
const REST: Duration = Duration::from_millis(900);
const TIMES: usize = 6;

/// A page as long as the one of a person, with a button for each.
struct Page {
    name: Entity<InputState>,
    /// The page knows whether its sheet is open, as most do, so it is built again for that.
    asks: bool,
    chosen: usize,
}

impl Page {
    fn ask(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (this, name) = (cx.entity(), self.name.clone());
        let content = move |_: &mut Window, cx: &mut App| {
            let style = cx.style();
            div()
                .w(px(320.))
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(Field::new(&name, "Birthday").hint("Such as 14 March 1986"))
                .child(div().text_note(&style).child("Everyone at home gets a reminder the day before."))
                .child(div().flex().justify_end().child(Button::new("save", "Save").primary()))
        };
        let trigger = Button::new("ask", "Add birthday").icon(Icon::Add);
        flyout("ask-flyout", trigger, Anchor::TopCenter, content).open(self.asks).on_open_change(
            move |open, window, cx| {
                this.update(cx, |this, cx| {
                    this.asks = *open;
                    if *open {
                        this.name.update(cx, |name, cx| name.focus(window, cx));
                    }
                    cx.notify();
                });
            },
        )
    }

    fn buttons(&self, cx: &mut Context<Self>) -> [gpui_kit::AnyElement; 5] {
        let options = || ["Edit", "Copy", "Move to", "Share with", "Remove"].map(Picked::from).to_vec();
        let page = cx.entity();
        let pick = move |at: usize, _: &mut Window, cx: &mut App| {
            page.update(cx, |page, cx| {
                page.chosen = at;
                cx.notify();
            });
        };
        [
            self.ask(cx).into_any_element(),
            menu("more", Button::new("more-button", "More").opens_menu(), Anchor::TopLeft, options(), |_, _, _| {})
                .into_any_element(),
            Choice::new("which", options(), Some(self.chosen)).width(px(150.)).on_pick(pick).into_any_element(),
            Button::icon_only("explained", Icon::Settings, "Settings").into_any_element(),
            Button::new("dialog", "New event").on_click(|_, window, cx| open(window, cx)).into_any_element(),
        ]
    }
}

impl Render for Page {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let row = |row: usize| {
            let id = ("copy", row);
            div()
                .flex()
                .items_center()
                .justify_between()
                .p(px(8.))
                .rounded(px(8.))
                .bg(style.colors.subtle_hover)
                .child(div().text_body(&style).child(format!("{row}: what somebody wrote down about a person")))
                .child(Button::icon_only(id, Icon::Copy, "Copy").small())
        };
        let buttons = self.buttons(cx).into_iter().enumerate();
        let buttons =
            buttons.map(|(at, button)| div().absolute().left(px(20. + at as f32 * STEP)).top(px(TOP)).child(button));
        div()
            .relative()
            .size_full()
            .bg(style.colors.window)
            .text_color(style.colors.text)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .pt(px(130.))
                    .px(px(20.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .children((0..14).map(row)),
            )
            .children(buttons)
            .children(menu_layer(window, cx))
    }
}

struct Event {
    name: Entity<InputState>,
    focus: FocusHandle,
}

impl Render for Event {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let main = Button::new("save-event", "Save").primary();
        let buttons = dialog_buttons(main, Button::cancel("cancel-event"), None, cx).into_any_element();
        let fields = div().flex().flex_col().gap(px(12.)).child(Field::new(&self.name, "Name")).child(buttons);
        dialog_content(fields.track_focus(&self.focus), window, cx)
    }
}

fn open(window: &mut Window, cx: &mut App) {
    let make = |window: &mut Window, cx: &mut App| {
        cx.new(|cx| Event { name: cx.new(|cx| InputState::new(window, cx)), focus: cx.focus_handle() })
    };
    open_dialog("New event", px(420.), make, window, cx);
}

/// As a dialog that asks the hub: it gets most of its rows a moment after it was made.
struct Asks {
    rows: usize,
    _answer: Task<()>,
}

impl Asks {
    /// How long the hub takes. It is less than anybody waits for.
    const TAKES: Duration = Duration::from_millis(120);

    fn new(cx: &mut Context<Self>) -> Self {
        let coming = Coming::new(cx);
        let answer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Self::TAKES).await;
            let _ = this.update(cx, |this, cx| {
                this.rows = 8;
                cx.notify();
            });
            drop(coming);
        });
        Self { rows: 1, _answer: answer }
    }
}

impl Render for Asks {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        div().children((0..self.rows).map(|row| div().h(px(40.)).text_body(&style).child(format!("Row {row}"))))
    }
}

/// Says when a dialog shows itself that waits for an answer, and whether it has its size by then.
async fn wait_for_answer(window: AnyWindowHandle, cx: &mut AsyncApp) {
    for _ in 0..TIMES {
        let since = Instant::now();
        let _ = window.update(cx, |_, window, cx| {
            open_dialog("A question to the hub", px(420.), |_, cx| cx.new(Asks::new), window, cx);
        });
        let mut seen = None;
        while seen.is_none() && since.elapsed() < REST {
            cx.background_executor().timer(Duration::from_millis(4)).await;
            seen = high(window, cx).filter(|(is_active, _)| *is_active).map(|(_, high)| (since.elapsed(), high));
        }
        rest(cx).await;
        let after = high(window, cx).map(|(_, high)| high);
        match (seen, after) {
            (Some((after_click, at_first)), Some(in_the_end)) => println!(
                "a dialog that waits for an answer: seen after {}, {at_first} high at first and {in_the_end} in the end",
                ms(after_click)
            ),
            _ => println!("a dialog that waits for an answer: never seen, {after:?} high"),
        }
        cx.update(close_dialogs);
        rest(cx).await;
    }
}

/// Whether the other window is in front, and how high it is.
fn high(window: AnyWindowHandle, cx: &mut AsyncApp) -> Option<(bool, Pixels)> {
    let dialog = cx.update(|cx| cx.windows().into_iter().find(|other| other.window_id() != window.window_id()))?;
    dialog.update(cx, |_, window, _| (window.is_window_active(), window.viewport_size().height)).ok()
}

/// What came to the screen after a click.
struct Seen {
    /// From the click to the first picture.
    first: Duration,
    /// How long building that one took.
    built: Duration,
    /// From each picture to the next.
    between: Vec<Duration>,
    /// The longest that building any of the others took.
    longest: Duration,
}

fn seen(since: Instant, journal: &mut ForegroundJournalCollector) -> Option<Seen> {
    let (mut drawn, mut shown) = (Vec::new(), Vec::new());
    for entry in journal.collect_unseen().entries {
        match entry {
            ForegroundJournalEntry::Event(ForegroundEvent::Draw(frame)) if frame.draw_end > since => {
                drawn.push(frame.draw_end - frame.draw_start);
            }
            ForegroundJournalEntry::Boundary(IntervalBoundary::Presented(it))
                if it.presentation.present_end > since =>
            {
                shown.push(it.presentation.present_end);
            }
            _ => {}
        }
    }
    let between = shown.windows(2).map(|two| two[1] - two[0]).collect();
    let (first, built) = (*shown.first()? - since, *drawn.first()?);
    Some(Seen { first, built, between, longest: drawn.iter().skip(1).max().copied().unwrap_or_default() })
}

fn ms(time: Duration) -> String {
    format!("{:.1}", time.as_secs_f32() * 1000.)
}

fn say(what: &str, all: &[Seen]) {
    let Some(((first, last), rest)) = all.first().zip(all.last()).zip(all.get(1..)) else {
        return println!("{what}: nothing was drawn");
    };
    let line = |which: &str, all: &[&Seen]| {
        let most = |of: fn(&Seen) -> Duration| ms(all.iter().map(|seen| of(seen)).max().unwrap_or_default());
        // What moves, without the last pictures, which come when something else changes.
        let mut between: Vec<_> = all.iter().flat_map(|seen| seen.between.iter().take(20)).copied().collect();
        between.sort();
        let typical = between.get(between.len() / 2).copied().unwrap_or_default();
        let late = between.iter().filter(|it| **it > typical.mul_f32(1.6)).count();
        println!(
            "{what}, {which}: the first picture after {} ms ({} to build), then one each {} ms, {late} of {} late, the \
             longest wait {} ms, the others take {} ms at most to build",
            most(|seen| seen.first),
            most(|seen| seen.built),
            ms(typical),
            between.len(),
            ms(between.last().copied().unwrap_or_default()),
            most(|seen| seen.longest),
        );
    };
    line("the first time", &[first]);
    line("after that", &rest.iter().collect::<Vec<_>>());
    let pictures: Vec<_> = last.between.iter().take(24).map(|it| ms(*it)).collect();
    println!("    from picture to picture, the last time: {}", pictures.join(" "));
}

fn button(at: usize) -> Point<Pixels> {
    point(px(20. + at as f32 * STEP + 16.), px(TOP + 14.))
}

fn go(window: AnyWindowHandle, to: Point<Pixels>, cx: &mut AsyncApp) {
    let moves = MouseMoveEvent { position: to, pressed_button: None, modifiers: Modifiers::default() };
    _ = window.update(cx, |_, window, cx| window.dispatch_event(PlatformInput::MouseMove(moves), cx));
}

fn click(window: AnyWindowHandle, at: Point<Pixels>, cx: &mut AsyncApp) {
    let (button, modifiers) = (MouseButton::Left, Modifiers::default());
    let down = MouseDownEvent { button, position: at, modifiers, click_count: 1, first_mouse: false };
    let up = MouseUpEvent { button, position: at, modifiers, click_count: 1 };
    _ = window.update(cx, |_, window, cx| {
        window.dispatch_event(PlatformInput::MouseDown(down), cx);
        window.dispatch_event(PlatformInput::MouseUp(up), cx);
    });
}

async fn rest(cx: &AsyncApp) {
    cx.background_executor().timer(REST).await;
}

async fn measure(window: AnyWindowHandle, cx: &mut AsyncApp) {
    // The first pictures of the window have nothing to do with this.
    cx.background_executor().timer(Duration::from_secs(3)).await;
    let mut journal = cx.update(|cx| cx.foreground_journal().collector());
    if let Ok(about) = window.update(cx, |_, window, cx| about_effects(window, cx)) {
        println!("effects: {about:?}");
    }
    for (at, what) in ["a popover with a field", "a menu", "a list to choose from", "words about a button", "a dialog"]
        .into_iter()
        .enumerate()
    {
        let (mut opens, mut closes) = (Vec::new(), Vec::new());
        for _ in 0..TIMES {
            go(window, button(at), cx);
            let is_words = at == 3;
            if !is_words {
                rest(cx).await;
            }
            journal.collect_unseen();
            let since = Instant::now();
            if !is_words {
                click(window, button(at), cx);
            }
            rest(cx).await;
            if is_words {
                // They wait for a moment before they come.
                rest(cx).await;
            }
            opens.extend(seen(since, &mut journal));
            let since = Instant::now();
            match at {
                3 => go(window, NOWHERE, cx),
                4 => cx.update(close_dialogs),
                _ => {
                    go(window, NOWHERE, cx);
                    click(window, NOWHERE, cx);
                }
            }
            rest(cx).await;
            closes.extend(seen(since, &mut journal));
            go(window, NOWHERE, cx);
            rest(cx).await;
        }
        say(&format!("{what} opens"), &opens);
        say(&format!("{what} closes"), &closes);
    }
    wait_for_answer(window, cx).await;
}

fn main() {
    tracing_subscriber::fmt().with_max_level(tracing::Level::WARN).init();
    let effects = match std::env::args().nth(1).as_deref() {
        Some("all") => EffectsChoice::Always(Effects::All),
        Some("reduced") => EffectsChoice::Always(Effects::Reduced),
        Some("off") => EffectsChoice::Always(Effects::Off),
        _ => EffectsChoice::Automatic,
    };
    gpui_kit::application().with_assets(hub_ui::Assets).run(move |cx| {
        hub_ui::init(cx);
        init_effects(effects, None, cx);
        // Also where Windows is told to keep still, as on a server.
        cx.set_reduce_motion(false);
        set_trace_enabled(true);
        cx.activate(true);
        let place = Bounds { origin: point(px(40.), px(40.)), size: size(px(1080.), px(720.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(place)), ..window_options() };
        let opening = gpui_kit::open_window(options, cx, |window, cx| {
            window.set_window_title("Test copy: opens");
            let name = cx.new(|cx| InputState::new(window, cx));
            cx.new(|_| Page { name, asks: false, chosen: 0 })
        });
        cx.spawn(async move |cx| {
            let (window, _) = opening.await.expect("a window opens");
            measure(window.into(), cx).await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}
