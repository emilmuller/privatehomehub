//! The start window: what the app shows when somebody opens the app itself, where there is no Home. It is a window like
//! all others, so it stays where somebody puts it until they close it, and what they open from it opens over it.
//!
//! For whoever has not chosen any widgets yet there are a few below the apps, because nobody looks for something that they
//! don't know of.

use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyWindowHandle, App, Bounds, Context, Div, Entity, Global, Pixels, Task, WeakEntity, Window, WindowBounds,
    WindowOptions, div, point, px, size,
};
use hub_app::{Account, app_id, follow_start_window, known_place, remember_window, show_window};
use hub_day_ui::{Front, Today};
use hub_pages_ui::{
    behind::{Behind, framed},
    home::background_menu,
};
use hub_ui::{
    ActiveStyle, Backdrop, RightClickMenu, Scrolls, TILE_RADIUS, app_window_options, buttons_without_maximize,
    clear_glass, drag_area, left_of_window, over_photo, screen_in_use,
};

use super::{BESIDE, Finder, Look, WIDTH};
use crate::{NAME, leaves};

/// The name under which its place is remembered.
const PLACE: &str = "start";
/// Space between two panes on a picture.
const GAP: f32 = 8.;
/// Without widgets to add, and with them.
const HIGH: Pixels = px(600.);
const HIGHER: Pixels = px(780.);

#[derive(Default)]
struct Start {
    open: Option<(AnyWindowHandle, WeakEntity<Finder>)>,
    is_coming: bool,
}

impl Global for Start {}

/// Opens it, or brings it to the front. Done when it is there.
pub fn open(cx: &mut App) -> Task<()> {
    /// It opens with what needs somebody and with their background, so it waits for that, though not for a hub that does
    /// not answer.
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
    let (today, front, asked) = (Today::of(cx), Front::of(cx), Instant::now());
    let is_known = move |cx: &mut App| today.read(cx).has_day() && front.read(cx).page().is_some();
    cx.spawn(async move |cx| {
        while !cx.update(&is_known) && asked.elapsed() < LONGEST {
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

/// Clear glass on the picture, for what there is to read.
fn pane() -> Div {
    div().relative().flex().flex_none().flex_col().rounded(TILE_RADIUS).child(clear_glass(TILE_RADIUS))
}

impl Finder {
    fn staying(window: &mut Window, cx: &mut Context<Self>) -> Self {
        follow_start_window(window, cx).detach();
        remember_window(PLACE.into(), window, cx).detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.leaves = leaves::all();
                this.go_to_field(window, cx);
            }
        })
        .detach();
        let backdrop = cx.new(|cx| Backdrop::new(window, cx));
        backdrop.update(cx, |backdrop, cx| backdrop.come_down(cx));
        let behind = cx.new(|cx| Behind::new(backdrop, window, cx));
        cx.observe(&behind, |_, _, cx| cx.notify()).detach();
        Self::new(None, Some(behind), window, cx)
    }

    /// Whether each group stands on the picture by itself. What somebody searches for is one long list.
    pub(super) fn is_in_parts(&self, cx: &App) -> bool {
        self.behind.as_ref().is_some_and(|behind| behind.read(cx).is_picture()) && !self.has_words(cx)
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

    pub(super) fn whole_window(
        &self,
        behind: &Entity<Behind>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (backdrop, is_picture) = (behind.read(cx).backdrop().clone(), behind.read(cx).is_picture());
        let page = match is_picture {
            true => over_photo(cx, |cx| self.page(behind, window, cx)).into_any_element(),
            false => self.page(behind, window, cx).into_any_element(),
        };
        let content = div().relative().size_full().child(backdrop).child(div().absolute().inset_0().child(page));
        framed(is_picture, content, window, cx)
    }

    fn page(&self, behind: &Entity<Behind>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let style = cx.style();
        let head = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .h(style.metrics.title_bar_height)
            .pl(left_of_window(cx).max(px(12. + BESIDE)))
            .when(!style.on_photo, |this| this.border_b_1().border_color(style.colors.divider))
            .child(self.field(cx))
            // Room to take hold of the window.
            .child(div().flex_none().w(px(40.)))
            .children(buttons_without_maximize(window, cx));
        let list =
            div().id("hits").relative().flex().flex_col().flex_1().min_h_0().scrolls().track_scroll(&self.scroll);
        let list = match self.is_in_parts(cx) {
            // The picture is there to be seen, so only what somebody reads has glass below it.
            true => list.gap(px(GAP)).pb(px(GAP)).px(px(BESIDE)).children(self.parts(cx).into_iter().map(
                |(look, lines)| match look {
                    Look::Apps => div().flex_none().children(lines),
                    Look::Widgets => pane().pb(px(BESIDE)).children(lines),
                    Look::Lines | Look::Add | Look::Photos => pane().p(px(BESIDE)).children(lines),
                },
            )),
            false => list.p(px(BESIDE)).children(self.list(cx)),
        };
        let has_pane = style.on_photo && !self.is_in_parts(cx);
        let list = match has_pane {
            true => pane().flex_1().min_h_0().mx(px(BESIDE)).mb(px(GAP)).overflow_hidden().child(list),
            false => div().flex().flex_col().flex_1().min_h_0().child(list),
        };
        let whole = div()
            .id("start")
            .relative()
            .flex()
            .flex_col()
            .size_full()
            // One that rests where the window opens doesn't count.
            .on_mouse_move(cx.listener(|this, _, _, _| this.is_under_pointer = true))
            .right_click_menu({
                let behind = behind.clone();
                move |_, cx| background_menu(&behind, cx)
            })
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
        self.with_keys(div().size_full().child(whole), cx)
    }
}
