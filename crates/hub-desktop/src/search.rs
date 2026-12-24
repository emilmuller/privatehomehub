//! One search for everything: places, things in every section, what can be made, and the AI if nothing else fits.

use std::{rc::Rc, time::Duration};

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Animation, AnimationExt, AnyElement, AnyWindowHandle, App, Bounds, Context, Entity, Global, KeyBinding,
    MouseButton, Pixels, Role, ScrollHandle, SharedString, Subscription, Task, Window, WindowBackgroundAppearance,
    WindowBounds, WindowKind, WindowOptions, actions, div, point, px, size,
};
use hub_app::{Account, Hit, bring_back, gather, go_to_and, open_window_set, show_twice, window_sets};
use hub_screens_ui::Screens;
use hub_ui::{
    ActiveStyle, FLOATING_SHADOW, Icon, Style, StyledText, floating_sheet,
    motion::{PAGE, settle},
    remove_system_shadow, see_through,
};

use crate::{
    commands::keys,
    desk,
    sections::{places, sections},
    window_menu,
};

actions!(finder, [Up, Down, Take, Leave]);

/// Where the keys of the search count.
const CONTEXT: &str = "Finder";
const WIDTH: Pixels = px(640.);
const HEIGHT: Pixels = px(500.);
const LINE: Pixels = px(38.);
/// Between the last letter and the question to the hub.
const PAUSE: Duration = Duration::from_millis(120);
/// How many places and commands come before what is in them.
const PLACES: usize = 5;

/// The window with the search, while it is open.
#[derive(Default)]
struct Open(Option<AnyWindowHandle>);

impl Global for Open {}

pub fn init(cx: &mut App) {
    let keys = format!("{CONTEXT} > Input");
    cx.bind_keys([
        KeyBinding::new("up", Up, Some(&keys)),
        KeyBinding::new("down", Down, Some(&keys)),
        KeyBinding::new("enter", Take, Some(&keys)),
        KeyBinding::new("escape", Leave, Some(&keys)),
    ]);
}

/// Opens it over the window that is in front, or closes it again.
pub fn open(cx: &mut App) {
    if let Some(open) = cx.default_global::<Open>().0.take() {
        cx.defer(move |cx| drop(open.update(cx, |_, window, _| window.remove_window())));
        return;
    }
    if !Account::is_in(cx) {
        return desk::show_home(cx);
    }
    let from = cx.active_window();
    // The window in front may be the one that asks.
    cx.defer(move |cx| {
        let over = from.and_then(|from| from.update(cx, |_, window, cx| (window.bounds(), window.display(cx))).ok());
        let (over, display) = match over {
            Some((bounds, display)) => (Some(bounds), display),
            None => (None, cx.primary_display()),
        };
        let screen = display.as_ref().map_or_else(Bounds::default, |display| display.visible_bounds());
        let over = over.unwrap_or(screen);
        let whole = size(WIDTH + FLOATING_SHADOW * 2., HEIGHT + FLOATING_SHADOW * 2.);
        let mut origin = point(over.center().x - whole.width / 2., over.top() + over.size.height * 0.14);
        origin.x = origin.x.min(screen.right() - whole.width).max(screen.left());
        origin.y = origin.y.min(screen.bottom() - whole.height).max(screen.top());
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds { origin, size: whole })),
            titlebar: None,
            // X11 gives no keys to windows that pop up.
            kind: if cfg!(target_os = "linux") { WindowKind::Floating } else { WindowKind::PopUp },
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            display_id: display.map(|display| display.id()),
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let opening = gpui_kit::open_window(options, cx, move |window, cx| {
            remove_system_shadow(window);
            see_through(window, cx);
            cx.new(|cx| Finder::new(from, window, cx))
        });
        cx.spawn(async move |cx| match opening.await {
            Ok((window, _)) => cx.update(|cx| {
                cx.default_global::<Open>().0 = Some(window);
                let _ = window.update(cx, |_, window, _| window.activate_window());
            }),
            Err(error) => tracing::error!(%error, "the search could not be opened"),
        })
        .detach();
    });
}

/// What was found in one section.
#[derive(Clone)]
struct Group {
    name: &'static str,
    hits: Vec<Hit>,
}

struct Finder {
    words: Entity<InputState>,
    /// Where somebody was when they began to search.
    from: Option<AnyWindowHandle>,
    /// In a fixed order, so that nothing jumps when one section is faster than another.
    groups: Vec<Group>,
    chosen: usize,
    asking: Vec<Task<()>>,
    scroll: ScrollHandle,
    was_active: bool,
    _follows: [Subscription; 5],
}

impl Finder {
    fn new(from: Option<AnyWindowHandle>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let words = cx.new(|cx| InputState::new(window, cx).placeholder("Search or ask anything"));
        words.update(cx, |words, cx| words.focus(window, cx));
        cx.subscribe_in(&words, window, |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.look(cx);
            }
        })
        .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.was_active = true;
            } else if this.was_active {
                Self::close(window, cx);
            }
        })
        .detach();
        let mut this = Self {
            words,
            from,
            groups: Vec::new(),
            chosen: 0,
            asking: Vec::new(),
            scroll: ScrollHandle::new(),
            was_active: false,
            _follows: Style::follow_system(window, cx),
        };
        this.look(cx);
        this
    }

    fn close(window: &mut Window, cx: &mut Context<Self>) {
        cx.default_global::<Open>().0 = None;
        window.remove_window();
    }

    /// Looks for what somebody typed, everywhere at once.
    fn look(&mut self, cx: &mut Context<Self>) {
        let words = self.words.read(cx).value().trim().to_lowercase();
        self.chosen = 0;
        self.scroll.scroll_to_item(0);
        let mut known = known(cx);
        if !words.is_empty() {
            // What begins with it comes first.
            known.retain(|hit| hit.title.to_lowercase().contains(&words));
            known.sort_by_key(|hit| !hit.title.to_lowercase().starts_with(&words));
            known.truncate(PLACES);
        }
        let before = std::mem::take(&mut self.groups);
        self.groups.push(Group { name: "Go to", hits: known });
        self.asking.clear();
        cx.notify();
        if words.is_empty() {
            return;
        }
        for section in sections().filter(|section| section.is_for_me(cx)) {
            let Some(find) = section.find else { continue };
            // Until the answer is there, the last one stays, so that nothing flickers.
            let hits = before.iter().find(|group| group.name == section.name).map(|group| group.hits.clone());
            let at = self.groups.len();
            self.groups.push(Group { name: section.name, hits: hits.unwrap_or_default() });
            let words = words.clone();
            self.asking.push(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(PAUSE).await;
                let found = cx.update(|cx| find(&words, cx)).await;
                let _ = this.update(cx, |this, cx| {
                    this.groups[at].hits = found;
                    this.chosen = this.chosen.min(this.hits(cx).len().saturating_sub(1));
                    cx.notify();
                });
            }));
        }
    }

    /// Everything in the list, in its order. To ask comes last if somebody looks for something, and first if they say a
    /// whole sentence, because that is what Enter does.
    fn groups(&self, cx: &App) -> Vec<Group> {
        let mut groups: Vec<_> = self.groups.iter().filter(|group| !group.hits.is_empty()).cloned().collect();
        let words = self.words.read(cx).value().trim().to_owned();
        if words.is_empty() {
            return groups;
        }
        let is_place = self
            .groups
            .first()
            .is_some_and(|known| known.hits.iter().any(|hit| hit.title.to_lowercase() == words.to_lowercase()));
        let at = if is_said_to_somebody(&words) && !is_place { 0 } else { groups.len() };
        let ask = Hit {
            icon: Icon::Sparkle,
            color: Some(cx.style().colors.accent_text),
            title: format!("Ask your assistant: {words}").into(),
            note: "".into(),
            open: Rc::new(move |_, cx| hub_chat_ui::ask(words.clone(), cx)),
        };
        groups.insert(at, Group { name: "", hits: vec![ask] });
        groups
    }

    fn hits(&self, cx: &App) -> Vec<Hit> {
        self.groups(cx).into_iter().flat_map(|group| group.hits).collect()
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.hits(cx).len() as isize;
        if count > 0 {
            self.chosen = (self.chosen as isize + by).rem_euclid(count) as usize;
            // The words over each group are lines in the list too.
            let mut left = self.chosen;
            let mut line = 0;
            for group in self.groups(cx) {
                line += usize::from(!group.name.is_empty());
                if left < group.hits.len() {
                    break;
                }
                left -= group.hits.len();
                line += group.hits.len();
            }
            self.scroll.scroll_to_item(if self.chosen == 0 { 0 } else { line + left });
            cx.notify();
        }
    }

    fn take(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hit) = self.hits(cx).into_iter().nth(index) else { return };
        let (from, here) = (self.from, window.window_handle());
        Self::close(window, cx);
        cx.defer(move |cx| {
            // Without another window, this one is still there for a moment.
            let there = from.is_some_and(|from| from.update(cx, |_, window, cx| (hit.open)(window, cx)).is_ok());
            if !there {
                let _ = here.update(cx, |_, window, cx| (hit.open)(window, cx));
            }
        });
    }

    fn line(&self, index: usize, hit: &Hit, cx: &mut Context<Self>) -> AnyElement {
        let style = cx.style();
        let c = &style.colors;
        let is_chosen = index == self.chosen;
        div()
            .id(("hit", index))
            .role(Role::ListItem)
            .aria_label(hit.title.clone())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .h(LINE)
            .px(px(12.))
            .rounded(style.metrics.control_radius)
            .when(is_chosen, |this| this.bg(c.selected))
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if this.chosen != index {
                    this.chosen = index;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| this.take(index, window, cx)))
            .child(hit.icon.size(px(16.)).flex_none().text_color(hit.color.unwrap_or(c.text_secondary)))
            .child(div().flex_1().min_w_0().truncate().text_body(&style).child(hit.title.clone()))
            .child(
                div()
                    .flex_none()
                    .max_w(px(240.))
                    .truncate()
                    .text_caption(&style)
                    .text_color(c.text_tertiary)
                    .child(hit.note.clone()),
            )
            .into_any_element()
    }
}

/// Whether this is a question or something to do, and not a few words to look for. It goes by the form alone, so that it
/// works in every language.
fn is_said_to_somebody(words: &str) -> bool {
    const SENTENCE: usize = 4;
    words.ends_with(['?', '？', '؟']) || words.split_whitespace().count() >= SENTENCE
}

/// Every place to go and everything that can be made, whoever looks for it.
fn known(cx: &mut App) -> Vec<Hit> {
    let hit = |icon, title: SharedString, note: SharedString, open: Rc<dyn Fn(&mut Window, &mut App)>| Hit {
        icon,
        color: None,
        title,
        note,
        open,
    };
    let mine = || sections().filter(|section| section.is_for_me(cx));
    let mut known = Vec::new();
    known.push(hit(Icon::Home, "Home".into(), keys("Ctrl+1").into(), Rc::new(|_, cx| desk::show_home(cx))));
    let mut places = places(cx);
    // What is part of another one, or not on Home, can be gone to as well, but has no number.
    let numbered = places.len();
    places.extend(mine().filter(|section| section.within.is_some() || section.unlisted));
    for (index, section) in places.into_iter().enumerate() {
        let number = index + 2;
        let note = if index < numbered && number <= 9 { keys(&format!("Ctrl+{number}")) } else { String::new() };
        let id = section.id;
        known.push(hit(section.icon, section.name.into(), note.into(), Rc::new(move |_, cx| hub_app::go_to(id, cx))));
    }
    for section in mine() {
        if let Some(create) = section.create {
            let id = section.id;
            let make = move |_: &mut Window, cx: &mut App| {
                go_to_and(id, move |window, cx| (create.make)(window, cx), cx);
            };
            known.push(hit(Icon::Add, create.name.into(), section.name.into(), Rc::new(make)));
        }
    }
    for section in mine() {
        for part in section.parts {
            let id = section.id;
            let go = move |_: &mut Window, cx: &mut App| match part.enter {
                Some(enter) => go_to_and(id, enter, cx),
                None => hub_app::go_to(id, cx),
            };
            known.push(hit(part.icon, part.name.into(), section.name.into(), Rc::new(go)));
        }
    }
    let settings: Vec<_> = mine().filter(|section| section.setting).copied().collect();
    let screens = Screens::all(cx).read(cx).list().to_vec();
    for screen in screens {
        let id = screen.id;
        let icon = hub_screens_ui::icon(&screen.icon);
        known.push(hit(icon, screen.name.into(), "".into(), Rc::new(move |_, cx| hub_app::go_to_screen(id, cx))));
    }
    for section in settings {
        let go = move |_: &mut Window, cx: &mut App| hub_app::go_to(section.id, cx);
        known.push(hit(section.icon, section.name.into(), "Settings".into(), Rc::new(go)));
    }
    for name in window_sets(cx) {
        let title = format!("Open “{name}”").into();
        let open = Rc::new(move |_: &mut Window, cx: &mut App| open_window_set(&name, cx));
        known.push(hit(Icon::Named("window-set"), title, "Saved layout".into(), open));
    }
    let mut command = |icon, title: &'static str, shortcut: &str, open: fn(&mut Window, &mut App)| {
        known.push(hit(icon, title.into(), keys(shortcut).into(), Rc::new(open)));
    };
    command(Icon::Window, "Duplicate window", "Ctrl+Shift+N", show_twice);
    command(Icon::Undo, "Reopen closed tab", "Ctrl+Shift+T", |_, cx| bring_back(cx));
    command(Icon::Panel, "Merge all windows", "", gather);
    command(Icon::Named("window-set"), "Save window layout", "", window_menu::remember);
    command(Icon::Named("keyboard"), "Keyboard shortcuts", "Ctrl+/", crate::shortcuts::show);
    known
}

impl Render for Finder {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let radius = style.metrics.card_radius;
        let mut lines = Vec::new();
        let mut index = 0;
        for group in self.groups(cx) {
            let name = (!group.name.is_empty()).then(|| {
                div()
                    .flex_none()
                    .px(px(12.))
                    .pt(px(if index == 0 { 4. } else { 12. }))
                    .pb(px(4.))
                    .text_caption(&style)
                    .text_color(c.text_tertiary)
                    .child(group.name)
                    .into_any_element()
            });
            lines.extend(name);
            for hit in &group.hits {
                lines.push(self.line(index, hit, cx));
                index += 1;
            }
        }
        let card = div()
            .relative()
            .flex()
            .flex_col()
            .w(WIDTH)
            .max_h(HEIGHT)
            .rounded(radius)
            // What is next to the card is nothing, but a click in it is not for nothing.
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(floating_sheet(radius))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(54.))
                    .px(px(12.))
                    .border_b_1()
                    .border_color(c.divider)
                    .gap(px(12.))
                    .child(Icon::Search.size(px(16.)).flex_none().text_color(c.text_secondary))
                    .child(
                        Input::new(&self.words)
                            .appearance(false)
                            .bordered(false)
                            .focus_bordered(false)
                            .aria_label("Search")
                            .px(px(0.))
                            .text_size(px(17.))
                            .line_height(px(26.)),
                    ),
            )
            .child(
                div()
                    .id("hits")
                    .relative()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .p(px(6.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(lines),
            );
        div()
            .key_context(CONTEXT)
            .size_full()
            .p(FLOATING_SHADOW)
            .font_family(style.text_font.clone())
            .text_body(&style)
            .text_color(c.text)
            .on_action(cx.listener(|this, _: &Up, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &Take, window, cx| this.take(this.chosen, window, cx)))
            .on_action(cx.listener(|_, _: &Leave, window, cx| Self::close(window, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(|_, _, window, cx| Self::close(window, cx)))
            .child(card)
            .with_animation("comes-in", Animation::new(PAGE).with_easing(settle), |this, t| {
                this.opacity(t).relative().top(px(-8. * (1. - t)))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sentence_is_for_the_ai_and_a_few_words_are_looked_for() {
        for words in ["What should we do this weekend?", "sunset?", "remind me to water the plants", "Når er det jul?"]
        {
            assert!(is_said_to_somebody(words), "{words}");
        }
        for words in ["dentist", "dentist with leo", "New event"] {
            assert!(!is_said_to_somebody(words), "{words}");
        }
    }
}
