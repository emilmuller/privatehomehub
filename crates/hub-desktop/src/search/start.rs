//! The start window: what the app shows when somebody opens the app itself, where there is no Home. It is a window like
//! all others, so it stays where somebody puts it until they close it, and what they open from it opens over it.
//!
//! For whoever has not chosen any widgets yet there are a few below the apps, because nobody looks for something that they
//! don't know of.

use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyWindowHandle, App, Bounds, Context, Div, Global, Pixels, Task, WeakEntity, Window, WindowBounds, WindowOptions,
    div, point, px, size,
};
use hub_app::{Account, app_id, follow_start_window, frame, known_place, remember_window, show_window};
use hub_day_ui::Today;
use hub_ui::{
    ActiveStyle, Scrolls, app_window_options, buttons_without_maximize, drag_area, left_of_window, screen_in_use,
};

use super::{BESIDE, Finder, WIDTH};
use crate::{NAME, remember};

/// The name under which its place is remembered.
const PLACE: &str = "start";
/// Without widgets to add, and with them.
const HIGH: Pixels = px(600.);
const HIGHER: Pixels = px(740.);

#[derive(Default)]
struct Start {
    open: Option<(AnyWindowHandle, WeakEntity<Finder>)>,
    is_coming: bool,
}

impl Global for Start {}

/// Opens it, or brings it to the front. Done when it is there.
pub fn open(cx: &mut App) -> Task<()> {
    /// It opens with what needs somebody, so it waits for that, though not for a hub that does not answer.
    const LONGEST: Duration = Duration::from_secs(2);

    let is_in = Account::is_in(cx);
    let start = cx.default_global::<Start>();
    let there = start.open.as_ref().filter(|(_, finder)| finder.upgrade().is_some());
    if let Some((window, _)) = there {
        show_window(*window, cx);
        return Task::ready(());
    }
    if !is_in || std::mem::replace(&mut start.is_coming, true) {
        return Task::ready(());
    }
    let (today, asked) = (Today::of(cx), Instant::now());
    cx.spawn(async move |cx| {
        while !cx.update(|cx| today.read(cx).has_day()) && asked.elapsed() < LONGEST {
            cx.background_executor().timer(Duration::from_millis(30)).await;
        }
        let opening = cx.update(|cx| {
            // They may have left meanwhile.
            Account::is_in(cx).then(|| {
                let options = options(cx);
                gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Finder::staying(window, cx)))
            })
        });
        let opened = match opening {
            Some(opening) => opening.await.map(|(window, finder)| Some((window, finder.downgrade()))),
            None => Ok(None),
        };
        let open = opened.unwrap_or_else(|error| {
            tracing::error!(%error, "the start window could not be opened");
            None
        });
        cx.update(|cx| {
            cx.set_global(Start { open, is_coming: false });
            if !Account::is_in(cx) {
                close(cx);
            }
        });
    })
}

/// Closes it, because whoever it is for has left.
pub fn close(cx: &mut App) {
    if let Some((window, _)) = cx.default_global::<Start>().open.take() {
        cx.defer(move |cx| drop(window.update(cx, |_, window, _| window.remove_window())));
    }
}

/// Goes to its field if it is the window in front. Says whether it is.
pub(super) fn go_to_field(cx: &mut App) -> bool {
    let Some((window, finder)) = cx.default_global::<Start>().open.clone() else { return false };
    let is_in_front = cx.active_window() == Some(window);
    if is_in_front {
        // It may be busy with the key that asked for this.
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| finder.update(cx, |finder, cx| finder.go_to_field(window, cx)));
        });
    }
    is_in_front
}

/// It is where it was last, or else a bit above the middle of the screen that somebody works on.
fn options(cx: &mut App) -> WindowOptions {
    let wanted = size(WIDTH, if hub_widgets_ui::has_offers(cx) { HIGHER } else { HIGH });
    let known = known_place(PLACE, cx).map(|place| place.get_bounds().origin);
    let screens = cx.displays();
    let there = known.and_then(|known| {
        let middle = known + point(wanted.width / 2., px(20.));
        screens.into_iter().find(|screen| screen.bounds().contains(&middle))
    });
    let screen = there.or_else(|| screen_in_use(cx));
    let room = screen.as_ref().map(|screen| screen.visible_bounds()).unwrap_or_default();
    let whole = size(wanted.width, wanted.height.min(room.size.height - px(16.)));
    let left = room.size - whole;
    let usual = room.origin + point(left.width / 2., left.height * 0.4);
    let origin = known.unwrap_or(usual);
    // A smaller screen, or widgets to add, may leave less room below it than it had.
    let origin = point(origin.x, origin.y.min(room.bottom() - whole.height).max(room.top()));
    let bounds = WindowBounds::Windowed(Bounds { origin, size: whole });
    WindowOptions {
        is_resizable: false,
        display_id: screen.map(|screen| screen.id()),
        ..app_window_options(NAME.into(), app_id(), bounds, whole)
    }
}

impl Finder {
    fn staying(window: &mut Window, cx: &mut Context<Self>) -> Self {
        follow_start_window(window, cx).detach();
        remember_window(PLACE.into(), window, cx).detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.people = remember::people();
                this.go_to_field(window, cx);
            }
        })
        .detach();
        Self::new(None, true, window, cx)
    }

    /// Whoever comes back to it can type something else right away.
    fn go_to_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.words.update(cx, |words, cx| {
            words.focus(window, cx);
            words.select_all(window, cx);
        });
    }

    /// Escape empties the field first, and then closes the window.
    pub(super) fn step_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_words(cx) {
            self.words.update(cx, |words, cx| words.set_value("", window, cx));
            self.look(cx);
        } else {
            window.remove_window();
        }
    }

    pub(super) fn whole_window(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = cx.style();
        let lines = self.list(cx);
        let head = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .h(style.metrics.title_bar_height)
            .pl(left_of_window(cx).max(px(12. + BESIDE)))
            .border_b_1()
            .border_color(style.colors.divider)
            .child(self.field(cx))
            // Room to take hold of the window.
            .child(div().flex_none().w(px(40.)))
            .children(buttons_without_maximize(window, cx));
        let list = div()
            .id("hits")
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p(px(BESIDE))
            .scrolls()
            .track_scroll(&self.scroll)
            .children(lines);
        let whole = div()
            .id("start")
            .relative()
            .flex()
            .flex_col()
            .size_full()
            // One that rests where the window opens doesn't count.
            .on_mouse_move(cx.listener(|this, _, _, _| this.is_under_pointer = true))
            .on_hover(cx.listener(|this, is_over: &bool, _, cx| {
                if !is_over {
                    this.pointer_leaves(cx);
                }
            }))
            .child(drag_area())
            .child(head)
            .child(div().relative().flex_none().child(self.filters(cx)))
            .child(list)
            .child(self.foot(cx).relative());
        let whole: Div = self.with_keys(div().size_full().child(whole), cx);
        frame(whole, window, cx)
    }
}
