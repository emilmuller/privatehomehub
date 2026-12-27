use std::{any::Any, cmp::Ordering, collections::HashMap, rc::Rc, time::Duration};

use crate::{
    ActiveStyle, Avatar, Button, Colors, Icon, LEAST_FACE, OnGlass, Picture, Scrolls, Sign, Style, StyledText,
    dialog::waiting_veil,
    focus::{KeyboardFocus, rings},
    form::{form_row, is_in_group, line_of_form},
    glass::glass,
    in_front::{MARGIN, leaves},
    knob::{Holds as _, held, knob},
    motion::{Appears, TINT},
    on_desktop::is_on_desktop,
    page_width,
    people::GROUP,
    region, search_key,
    style::{high, wide},
    tools::{Look, text_width},
};
use gpui_kit::component::date_picker::{DatePicker, DatePickerState};
use gpui_kit::component::time_field::{HourCycle, TimePrecision};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Selectable, Sizable};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, BorderStyle, Bounds, ClickEvent, Context, Div, ElementId, Entity, EntityId, FocusHandle,
    FontWeight, Global, Hitbox, HitboxBehavior, Hsla, Keystroke, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, Pose, Role, ScrollHandle, SharedString, Toggled,
    WeakEntity, Window, WindowId, anchored, canvas, div, outline, point, posed, px, relative, size,
};
use uuid::Uuid;
use web_time::Instant;

type OnPick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

const MENU_RADIUS: Pixels = px(12.);
/// How far what is in a menu is from its edge.
const INSET: Pixels = px(5.);
/// How high each thing in it is, and how much further it is from the one above a line.
const ROW: f32 = 26.;
const PARTED: f32 = 11.;
/// With a face in front, which needs a little air above and below.
const FACE_ROW: f32 = 36.;

/// What everything small that floats is drawn on.
pub fn floats() -> Div {
    points_at(None)
}

/// The same with an arrow to this place.
fn points_at(place: Option<Bounds<Pixels>>) -> Div {
    div().rounded(MENU_RADIUS).on_glass(glass(MENU_RADIUS).thick(0.6).points_at(place))
}

/// Whether something that hangs by this corner stands above what opened it.
fn goes_up(anchor: Anchor) -> bool {
    matches!(anchor, Anchor::BottomLeft | Anchor::BottomCenter | Anchor::BottomRight)
}

/// One of several things, from a list that opens under it.
#[derive(IntoElement)]
pub struct Choice {
    id: ElementId,
    label: Option<SharedString>,
    options: Vec<Picked>,
    selected: Option<usize>,
    placeholder: SharedString,
    width: Option<Pixels>,
    is_field: bool,
    on_pick: Option<OnPick>,
}

/// One entry of a [`Choice`] or a [`menu`].
#[derive(Clone)]
pub struct Picked {
    text: SharedString,
    color: Option<Hsla>,
    icon: Option<Icon>,
    avatar: Option<Avatar>,
    sign: Option<Sign>,
    note: Option<SharedString>,
    divided: bool,
    heading: Option<SharedString>,
    keys: Option<SharedString>,
    chosen: bool,
    font: Option<SharedString>,
    emoji: Option<SharedString>,
    is_deep: bool,
}

impl<T: Into<SharedString>> From<T> for Picked {
    fn from(text: T) -> Self {
        Self {
            text: text.into(),
            color: None,
            icon: None,
            avatar: None,
            sign: None,
            note: None,
            divided: false,
            heading: None,
            keys: None,
            chosen: false,
            font: None,
            emoji: None,
            is_deep: false,
        }
    }
}

impl Picked {
    /// With a dot in front.
    pub fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The same as a button, for where there are only a few of them and room for all.
    pub fn button(self, id: impl Into<ElementId>) -> Button {
        let button = Button::new(id, self.text);
        if let Some(icon) = self.icon { button.icon(icon) } else { button }
    }

    /// With the picture of the person whose name it is.
    pub fn person(mut self, person: impl Into<Option<Uuid>>) -> Self {
        self.avatar = Some(Avatar::new(self.text.clone()).of(person).size(LEAST_FACE));
        self
    }

    /// With what stands for something of theirs, such as the emoji of a group. Unlike an icon, it is there in every list,
    /// because people know it by that.
    pub fn sign(mut self, sign: Sign) -> Self {
        self.sign = Some(sign);
        self
    }

    /// With an emoji in front that says what it is, such as the flag of a country.
    pub fn emoji(mut self, emoji: impl Into<SharedString>) -> Self {
        self.emoji = Some(emoji.into());
        self
    }

    /// Only there for whoever searches for it, because the list would be too long with all of these.
    pub fn deep(mut self) -> Self {
        self.is_deep = true;
        self
    }

    /// With small words under it.
    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// With the keys that do the same, such as `Ctrl+N`, or with whatever else tells it from others at the end of its line.
    pub fn keys(mut self, keys: impl Into<SharedString>) -> Self {
        self.keys = Some(keys.into());
        self
    }

    /// Marks it as the way things are now, in a menu where several of them can be.
    pub fn chosen(mut self, chosen: bool) -> Self {
        self.chosen = chosen;
        self
    }

    /// In a font of its own, in a list of fonts.
    pub fn font(mut self, font: impl Into<SharedString>) -> Self {
        self.font = Some(font.into());
        self
    }

    /// With a few words above it that say what it and those after it are.
    pub fn heading(mut self, heading: impl Into<SharedString>) -> Self {
        self.heading = Some(heading.into());
        self
    }

    /// With a line above it.
    pub fn divided(mut self) -> Self {
        self.divided = true;
        self
    }
}

impl Choice {
    pub fn new(id: impl Into<ElementId>, options: Vec<Picked>, selected: Option<usize>) -> Self {
        let placeholder = "".into();
        Self { id: id.into(), label: None, options, selected, placeholder, width: None, is_field: false, on_pick: None }
    }

    /// Shown above it, like the label of a [`Field`](crate::Field).
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Without a label, but beside other fields of a form, and drawn like them. Otherwise one without a label is the last
    /// thing in a row that says what it is about, as in the settings.
    pub fn in_form(mut self) -> Self {
        self.is_field = true;
        self
    }

    /// Shown while nothing in the list is picked.
    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.placeholder = text.into();
        self
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(wide(width.into()));
        self
    }

    pub fn on_pick(mut self, on_pick: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_pick = Some(Rc::new(on_pick));
        self
    }
}

fn dot(color: Hsla) -> impl IntoElement {
    div().flex_none().size(px(10.)).rounded_full().bg(color)
}

impl RenderOnce for Choice {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let in_a_row = self.label.take_if(|_| is_in_group(window));
        if let Some(label) = in_a_row {
            self.is_field = false;
            // The menu starts where its words do.
            return form_row(label, div().min_w_0().mr(px(-2.)).child(self), cx);
        }
        let picked = self.selected.and_then(|index| self.options.get(index)).cloned();
        let shown = Shown {
            id: (self.id.clone(), "shown").into(),
            name: self.label.clone().unwrap_or_default(),
            text: picked.as_ref().map_or(self.placeholder, |picked| picked.text.clone()),
            emoji: picked.as_ref().and_then(|picked| picked.emoji.clone()),
            color: picked.and_then(|picked| picked.color),
            explained: None,
            is_field: self.is_field || self.label.is_some(),
            open: false,
        };
        let is_field = shown.is_field;
        let on_pick = self.on_pick;
        let list = Menu {
            id: self.id,
            trigger: Box::new(|open, _| shown.selected(open).into_any_element()),
            button: None,
            in_toolbar: None,
            anchor: Anchor::TopLeft,
            options: self.options,
            selected: self.selected,
            on_pick: Rc::new(move |index, window, cx| {
                if let Some(on_pick) = &on_pick {
                    on_pick(index, window, cx);
                }
            }),
            wide: true,
            words: Some(px(if is_field { FIELD_WORDS } else { ROW_WORDS })),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .map(|this| match self.width {
                Some(width) if is_field => this.w(width).flex_none(),
                // As wide as what it says, so that this ends where the row does.
                Some(width) => this.max_w(width).min_w_0(),
                None if is_field => this.w_full(),
                None => this.max_w_full().min_w_0(),
            })
            .children(self.label.map(|label| div().text_label(&style).child(label)))
            .child(list)
    }
}

/// Things to do or to pick, in a list that opens next to `trigger`.
pub fn menu(
    id: impl Into<ElementId>,
    trigger: impl Selectable + IntoElement + 'static,
    anchor: Anchor,
    options: Vec<Picked>,
    on_pick: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Menu {
    Menu {
        id: id.into(),
        button: (&trigger as &dyn Any).downcast_ref::<Button>().cloned(),
        in_toolbar: None,
        trigger: Box::new(|open, in_toolbar| {
            let mut trigger = trigger.selected(open);
            if let Some(look) = in_toolbar
                && let Some(button) = (&mut trigger as &mut dyn Any).downcast_mut::<Button>()
            {
                button.put_in_toolbar(look);
            }
            trigger.into_any_element()
        }),
        anchor,
        options,
        selected: None,
        on_pick: Rc::new(on_pick),
        wide: false,
        words: None,
    }
}

/// The list of a [`menu`] inside a [`flyout`], for one that stays after something was picked: because several can be, or
/// because it asks something next. The arrow keys work as soon as it is there, unless a field in there has the keyboard.
pub fn options(options: &[Picked], on_pick: impl Fn(usize, &mut Window, &mut App) + 'static, _: &App) -> Div {
    // The rows have room of their own around their words.
    div().mx(px(-10.)).child(MenuRows { takes_keys: Some(Takes::Inside), ..MenuRows::new(options.to_vec(), on_pick) })
}

/// Only the rows of a [`menu`], for a list on glass that has something else above it. The one under the pointer lights up
/// as in every menu, and so does the one that the arrow keys went to. All of them are one stop for the Tab key.
#[derive(IntoElement)]
pub struct MenuRows {
    options: Vec<Picked>,
    on_pick: OnPick,
    takes_keys: Option<Takes>,
}

/// When the keys go to the [`MenuRows`] as soon as they are there.
#[derive(Clone, Copy, PartialEq)]
enum Takes {
    /// If they already go to what is around them, such as a dialog.
    Inside,
    Always,
}

/// Which of the [`MenuRows`] lights up, and what gets the keys for them.
struct Lit {
    at: Option<usize>,
    focus: FocusHandle,
}

impl Lit {
    fn new(options: &[Picked], takes_keys: Option<Takes>, window: &Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle().tab_stop(true).tab_index(0);
        if let Some(takes) = takes_keys {
            // Only once it was drawn is it known what is around it.
            let (this, begins) = (cx.entity(), !options.iter().any(|option| option.chosen));
            window.on_next_frame(move |window, cx| {
                let focus = this.read(cx).focus.clone();
                let is_inside = |around: FocusHandle| around != focus && around.contains(&focus, window);
                if takes == Takes::Always || window.focused(cx).is_some_and(is_inside) {
                    window.focus(&focus, cx);
                    // As in every menu that was opened with a key. Of several to choose from, one is chosen already.
                    if begins && window.last_input_was_keyboard() {
                        this.update(cx, |this, cx| this.go(Some(0), cx));
                    }
                }
            });
        }
        Self { at: None, focus }
    }

    fn go(&mut self, at: Option<usize>, cx: &mut Context<Self>) {
        if self.at != at {
            self.at = at;
            cx.notify();
        }
    }
}

impl MenuRows {
    pub fn new(options: Vec<Picked>, on_pick: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        Self { options, on_pick: Rc::new(on_pick), takes_keys: None }
    }

    /// The keys go to it at once, as somebody opened it with one.
    pub fn takes_keys(self) -> Self {
        Self { takes_keys: Some(Takes::Always), ..self }
    }
}

impl RenderOnce for MenuRows {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        // There can be several lists on the same glass, with other things in them.
        let name = self.options.first().map(|option| option.text.clone()).unwrap_or_default();
        let id = (ElementId::from("menu-rows"), name);
        let lit =
            window.use_keyed_state(id.clone(), cx, |window, cx| Lit::new(&self.options, self.takes_keys, window, cx));
        let Lit { at, focus } = lit.read(cx);
        let (at, focus) = (at.filter(|at| *at < self.options.len()), focus.clone());
        let fronts = Fronts::of(&self.options, self.options.iter().any(|option| option.chosen));
        let rows = self.options.iter().enumerate().map(|(index, option)| {
            let (on_pick, lit) = (self.on_pick.clone(), lit.clone());
            let parted = index > 0 && option.divided && option.heading.is_none();
            let row = menu_row(("option", index), option, at == Some(index), fronts, option.chosen, parted, &style)
                .on_hover(move |is_over, _, cx| {
                    lit.update(cx, |lit, cx| match is_over {
                        true => lit.go(Some(index), cx),
                        // The next one may have said it first.
                        false if lit.at == Some(index) => lit.go(None, cx),
                        false => {}
                    })
                })
                .on_click(move |_, window, cx| on_pick(index, window, cx));
            let row = row.when(at == Some(index), |this| this.aria_active_descendant_of(&focus));
            div().flex().flex_col().flex_none().children(heading_above(index, option, &style)).child(row)
        });
        let rows = rows.collect::<Vec<_>>();
        let (count, on_pick, rings) = (rows.len(), self.on_pick, rings(&style));
        div()
            .id(id)
            .role(Role::Menu)
            .track_focus(&focus)
            .rounded(MENU_RADIUS - INSET)
            .when(at.is_none(), |this| this.focus_visible(move |this| this.shadow(rings)))
            .on_key_down(move |event, window, cx| {
                let next = match (event.keystroke.key.as_str(), at) {
                    _ if count == 0 || event.keystroke.modifiers.modified() => return,
                    ("down", at) => at.map_or(0, |at| (at + 1) % count),
                    ("up", at) => at.filter(|at| *at > 0).unwrap_or(count) - 1,
                    ("home", _) => 0,
                    ("end", _) => count - 1,
                    ("enter" | "space", Some(at)) if !event.is_held => {
                        cx.stop_propagation();
                        return on_pick(at, window, cx);
                    }
                    _ => return,
                };
                cx.stop_propagation();
                lit.update(cx, |lit, cx| lit.go(Some(next), cx));
            })
            .flex()
            .flex_col()
            .children(rows)
    }
}

/// What stands above an option that is the first of its kind.
fn heading_above(index: usize, option: &Picked, style: &Style) -> Option<Div> {
    let is_parted = index > 0 && option.divided;
    let heading = div()
        .px(px(11.))
        .pt(px(if index > 0 && !is_parted { 10. } else { 5. }))
        .pb(px(3.))
        .text_caption(style)
        .text_color(style.colors.text_tertiary)
        .child(option.heading.clone()?)
        // It belongs to what is below it.
        .when(is_parted, |this| this.relative().mt(px(PARTED)).child(parting(style)));
    Some(heading)
}

/// Opens a list with a click or from the keyboard, in the same layer as the menus of a right click.
#[derive(IntoElement)]
pub struct Menu {
    id: ElementId,
    trigger: Box<dyn FnOnce(bool, Option<Look>) -> AnyElement>,
    /// The same as what opens it, for a toolbar to know how wide that is.
    button: Option<Button>,
    in_toolbar: Option<Look>,
    /// The corner of the list that lies at the trigger: under it, or above it for the ones at the bottom.
    anchor: Anchor,
    options: Vec<Picked>,
    selected: Option<usize>,
    on_pick: OnPick,
    /// Takes all the room there is, and the list is at least as wide.
    wide: bool,
    /// How far from its left the words of a [`Choice`] begin, over which the list then lies.
    words: Option<Pixels>,
}

impl Menu {
    pub(crate) fn id(&self) -> &ElementId {
        &self.id
    }

    pub(crate) fn button(&self) -> Option<&Button> {
        self.button.as_ref()
    }

    /// The same as [`Button::put_in_toolbar`] for what opens it.
    pub(crate) fn put_in_toolbar(&mut self, look: Look) {
        self.in_toolbar = Some(look);
    }
}

/// The very press that closes a menu is also one on what opened it.
const SAME_PRESS: Duration = Duration::from_millis(100);

/// Somebody who holds the button for longer than this and moves away from the menu wants none of it.
const HOLDS: Duration = Duration::from_millis(500);

impl RenderOnce for Menu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let spot = window.use_keyed_state((self.id.clone(), "spot"), cx, |window, cx: &mut Context<Spot>| {
            let (here, id) = (cx.weak_entity(), window.window_handle().window_id());
            cx.default_global::<Spots>().0.push((id, here));
            Spot::default()
        });
        let (from, id) = (spot.entity_id(), window.window_handle().window_id());
        let is_open = cx.try_global::<OpenMenus>().and_then(|menus| menus.open.get(&id)?.from) == Some(from);
        let Self { anchor, options, selected, on_pick, wide, words, .. } = self;
        // A choice is about a setting, and not what can be done with a row.
        let offers = (!wide).then(|| (options.clone(), on_pick.clone()));
        spot.update(cx, |spot, _| spot.offers = offers);
        let open = {
            let spot = spot.clone();
            Rc::new(move |by_key: bool, pressed_at: Option<Point<Pixels>>, window: &mut Window, cx: &mut App| {
                let menus = cx.default_global::<OpenMenus>();
                let is_same_press =
                    |(closed, when): &(EntityId, Instant)| *closed == from && when.elapsed() < SAME_PRESS;
                if menus.closed.take().is_some_and(|closed| is_same_press(&closed)) {
                    return;
                }
                let target = spot.read(cx).bounds;
                let over =
                    words.zip(selected).and_then(|(words, at)| Place::over(target, words, &options, at, window, cx));
                let place = over.unwrap_or(Place::By { target, anchor, wide });
                let mut menu = OpenMenu::new(place, options.clone(), on_pick.clone());
                menu.from = Some(from);
                menu.held = pressed_at.map(|at| (at, Instant::now()));
                menu.stand.selected = selected;
                // The pointer is on it then, too.
                menu.stand.at = (by_key || over.is_some()).then(|| selected.unwrap_or(0));
                // In a long list the one that is chosen can be far down.
                if let Some(selected) = selected {
                    menu.stand.scroll.scroll_to_item(selected);
                }
                put_up(menu, window, cx);
            })
        };
        let (by_press, by_key) = (open.clone(), open.clone());
        div()
            .id(self.id)
            .relative()
            .when(wide, |this| this.w_full())
            .child((self.trigger)(is_open, self.in_toolbar))
            .child(
                canvas(move |bounds, _, cx| spot.update(cx, |spot, _| spot.bounds = bounds), |_, (), _, _| {})
                    .absolute()
                    .inset_0(),
            )
            // As in every menu of macOS and Windows, it opens with the press, and people can go on to an option and let go
            // there. What is behind doesn't begin a drag then.
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                cx.stop_propagation();
                by_press(false, Some(event.position), window, cx);
            })
            // Programs that read the screen to somebody click without a mouse.
            .on_click(move |event, window, cx| {
                if !matches!(event, ClickEvent::Mouse(_)) {
                    open(false, None, window, cx);
                }
            })
            .on_key_down(move |event, window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space" | "down") {
                    cx.stop_propagation();
                    by_key(true, None, window, cx);
                }
            })
    }
}

/// Where a [`Menu`] is, and what it offers.
#[derive(Default)]
struct Spot {
    bounds: Bounds<Pixels>,
    offers: Option<(Vec<Picked>, OnPick)>,
}

/// Those of every window. One that is no longer drawn is gone by itself.
#[derive(Default)]
struct Spots(Vec<(WindowId, WeakEntity<Spot>)>);

impl Global for Spots {}

/// Goes into a row that has three dots, as a child of it. A right click anywhere on the row then offers what they do.
pub fn dots_for_right_click() -> impl IntoElement {
    let paint = |bounds: Bounds<Pixels>, hitbox: Hitbox, window: &mut Window, _: &mut App| {
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if !phase.bubble() || event.button != MouseButton::Right || !hitbox.is_hovered(window) {
                return;
            }
            let here = window.window_handle().window_id();
            let spots = &mut cx.default_global::<Spots>().0;
            spots.retain(|(_, spot)| spot.upgrade().is_some());
            let spots: Vec<_> =
                spots.iter().filter(|(id, _)| *id == here).filter_map(|(_, spot)| spot.upgrade()).collect();
            let spots = spots.iter().map(|spot| spot.read(cx));
            let inside = spots.filter(|spot| spot.offers.is_some() && bounds.contains(&spot.bounds.center()));
            // They are at the end of the row.
            let dots = inside
                .max_by(|one, other| one.bounds.left().partial_cmp(&other.bounds.left()).unwrap_or(Ordering::Equal));
            if let Some((options, on_pick)) = dots.and_then(|spot| spot.offers.clone()) {
                cx.stop_propagation();
                put_up(OpenMenu::new(Place::At(event.position), options, on_pick), window, cx);
            }
        });
    };
    canvas(|bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal), paint).absolute().inset_0()
}

/// Whether these keys open the menu of what the keyboard is on.
pub(crate) fn is_for_menu(keys: &Keystroke) -> bool {
    match keys.key.as_str() {
        "menu" => true,
        "f10" => keys.modifiers.shift,
        _ => false,
    }
}

/// Clicks on something with the right button for those who use the keyboard, and goes to the first entry of its menu.
pub(crate) fn right_click(on: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let position = point(on.left() + px(24.).min(on.size.width / 2.), on.center().y);
    window.defer(cx, move |window, cx| {
        let (before, button, modifiers) = (window.mouse_position(), MouseButton::Right, Modifiers::default());
        let id = window.window_handle().window_id();
        let turns = |cx: &mut App| cx.default_global::<OpenMenus>().turns;
        let known = turns(cx);
        let down = MouseDownEvent { button, position, modifiers, click_count: 1, first_mouse: false };
        window.dispatch_event(PlatformInput::MouseDown(down), cx);
        window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position, modifiers, click_count: 1 }), cx);
        // The pointer has not moved.
        let back = MouseMoveEvent { position: before, pressed_button: None, modifiers };
        window.dispatch_event(PlatformInput::MouseMove(back), cx);
        if turns(cx) != known
            && let Some(menu) = cx.global_mut::<OpenMenus>().open.get_mut(&id)
        {
            menu.stand.at = Some(0);
            window.draw_changed();
        }
    });
}

/// The same list at some place on the window, for a right click. `on_close` is called when it should go away, also after
/// something was picked.
pub fn menu_at(
    place: Point<Pixels>,
    options: &[Picked],
    on_pick: impl Fn(usize, &mut Window, &mut App) + 'static,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
    window: &Window,
    cx: &App,
) -> AnyElement {
    list_at(&Place::At(place), options, &Stand::default(), 0, Stage::Open, on_pick, on_close, window, cx)
}

#[derive(Clone, Copy)]
enum Place {
    /// Where somebody clicked.
    At(Point<Pixels>),
    By {
        target: Bounds<Pixels>,
        anchor: Anchor,
        wide: bool,
    },
    /// On top of a [`Choice`], so that the option that is chosen lies where it stood before, as in macOS. `at` is the corner
    /// of the list.
    Over {
        at: Point<Pixels>,
        width: Pixels,
    },
    /// Above something, with an arrow to the middle of it.
    Above(Bounds<Pixels>),
}

/// How far a menu with an arrow is from what that points at. Measured on the Dock of macOS 27.
const ABOVE: Pixels = px(9.5);

/// How far from the left of a list with check marks its words begin.
const LIST_WORDS: f32 = 31.;

/// The same for the two looks of a [`Choice`].
const FIELD_WORDS: f32 = 14.;
const ROW_WORDS: f32 = 8.;
/// How round a [`Choice`] in a row is under the mouse.
const ROW_CORNER: f32 = 6.;

/// How high an option is with what stands above it. One line of small words under it is counted, if it has them.
fn height_of(index: usize, option: &Picked, style: &Style) -> Pixels {
    let note = if option.note.is_some() { style.metrics.caption.line + px(12.) } else { px(0.) };
    let parting = px(if index > 0 && option.divided { PARTED } else { 0. });
    let heading = match option.heading.is_some() {
        true => style.metrics.caption.line + px(if index > 0 && !option.divided { 13. } else { 8. }),
        false => px(0.),
    };
    let least = px(if option.avatar.is_some() { FACE_ROW } else { ROW });
    (style.metrics.body.line + note).max(least) + parting + heading
}

impl Place {
    /// Not if the list is so long that it scrolls, or has words of more than one line above the option.
    fn over(
        target: Bounds<Pixels>,
        words: Pixels,
        options: &[Picked],
        selected: usize,
        window: &Window,
        cx: &App,
    ) -> Option<Self> {
        let style = cx.style();
        let heights = options.iter().enumerate().map(|(index, option)| height_of(index, option, &style));
        let heights: Vec<_> = heights.collect();
        let sum = |heights: &[Pixels]| heights.iter().fold(INSET, |sum, height| sum + *height);
        let is_plain = options.iter().take(selected + 1).all(|option| option.note.is_none());
        if !is_plain || options.len() > MANY || sum(&heights) + INSET > longest(window) {
            return None;
        }
        let row = style.metrics.body.line.max(px(ROW));
        let middle = sum(heights.get(..=selected)?) - row / 2.;
        let left = target.left() + words - px(LIST_WORDS);
        let at = point(left, target.center().y - middle);
        Some(Self::Over { at, width: target.right() - left + INSET })
    }

    /// Whether a list with these options has room there inside of the window, about.
    fn has_room(&self, options: &[Picked], width: Pixels, style: &Style, window: &Window) -> bool {
        let heights = options.iter().enumerate().map(|(index, option)| height_of(index, option, style));
        let height = heights.fold(INSET * 2., |sum, height| sum + height).min(longest(window)) + MARGIN;
        let width = width + MARGIN;
        let window = window.viewport_size();
        match *self {
            Self::At(at) => at.x + width <= window.width && at.y + height <= window.height,
            Self::Over { at, .. } => {
                at.x >= MARGIN && at.y >= MARGIN && at.x + width <= window.width && at.y + height <= window.height
            }
            Self::Above(target) => target.top() - ABOVE >= height && width <= window.width,
            Self::By { target, anchor, .. } => {
                let has_height = match goes_up(anchor) {
                    true => target.top() >= height,
                    false => target.bottom() + height <= window.height,
                };
                has_height && target.left() + width.min(target.size.width) <= window.width && width <= window.width
            }
        }
    }
}

/// Where somebody is in a list.
#[derive(Clone, Default)]
struct Stand {
    /// The one under the pointer, or that they went to with the keyboard.
    at: Option<usize>,
    /// The one that is chosen now, in a list of which one is.
    selected: Option<usize>,
    /// What they look for, if the list is long enough for that.
    search: Option<String>,
    scroll: ScrollHandle,
}

impl Stand {
    /// The options that are in the list now.
    fn found(&self, options: &[Picked]) -> Vec<usize> {
        let search = search_key(self.search.as_deref().unwrap_or_default());
        let is_found = |option: &Picked| {
            if search.trim().is_empty() {
                return !option.is_deep;
            }
            let text = search_key(&option.text) + " " + &option.note.as_deref().map(search_key).unwrap_or_default();
            search.split_whitespace().all(|word| text.contains(word))
        };
        (0..options.len()).filter(|index| is_found(&options[*index])).collect()
    }

    /// Goes to one of `found`.
    fn go(&mut self, place: usize, found: &[usize]) {
        self.at = found.get(place).copied();
        self.scroll.scroll_to_item(place);
    }

    fn look_for(&mut self, search: String, options: &[Picked]) {
        self.search = Some(search);
        self.go(0, &self.found(options));
    }
}

/// The pointer came to one of the options of the open menu, or left it. It is the one that Enter picks then, so that only
/// one is ever lit.
fn point_at(index: usize, is_over: bool, window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let Some(menu) = cx.default_global::<OpenMenus>().open.get_mut(&id) else { return };
    let at = &mut menu.stand.at;
    if is_over || *at == Some(index) {
        *at = is_over.then_some(index);
        window.draw_changed();
    }
}

/// Longer lists scroll. It fits on every screen, and menus can be larger than their window on Windows and macOS.
fn longest(window: &Window) -> Pixels {
    let most = px(640.);
    if cfg!(target_os = "linux") { most.min(window.viewport_size().height - MARGIN * 2.) } else { most }
}

/// How high a list with a search is.
const SEARCHED: Pixels = px(420.);

/// Lists with more than this have a search.
const MANY: usize = 25;

/// The small words under an option go on in the next line from here, so that a menu never gets wide.
const WIDEST: Pixels = px(320.);
/// With only short words in it, a menu would be too small to hit.
const LEAST: Pixels = px(120.);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Open,
    /// Somebody has picked something. It says so for a moment, and nothing in it can be clicked any more.
    Picked,
}

fn list_at(
    place: &Place,
    options: &[Picked],
    stand: &Stand,
    turn: usize,
    stage: Stage,
    on_pick: impl Fn(usize, &mut Window, &mut App) + 'static,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let style = cx.style();
    let Stand { at, selected, search, scroll } = stand;
    let on_pick = Rc::new(on_pick);
    let found = stand.found(options);
    // The headings and lines are for the whole list.
    let is_whole = search.as_deref().unwrap_or_default().trim().is_empty();
    let nothing = found.is_empty().then(|| div().px(px(11.)).py(px(5.)).text_caption(&style).child("No results"));
    let fronts = Fronts::of(options, selected.is_some() || options.iter().any(|option| option.chosen));
    // Next to pictures, the others have their icons as well, so that all words begin at the same place.
    let has_icons = selected.is_some() || options.iter().any(|option| option.sign.is_some());
    let rows = found.into_iter().map(|index| {
        let option = &options[index];
        let on_pick = on_pick.clone();
        // There is nothing above the first one to part it from.
        let is_parted = index > 0 && option.divided && is_whole;
        let has_heading = option.heading.is_some() && is_whole;
        let is_here = *at == Some(index);
        let is_picked = *selected == Some(index) || option.chosen;
        let option = match !has_icons && option.icon.is_some_and(|icon| !keeps_icon(icon)) {
            true => &Picked { icon: None, ..option.clone() },
            false => option,
        };
        let is_parted_here = is_parted && !has_heading;
        let row = menu_row(("option", index), option, is_here, fronts, is_picked, is_parted_here, &style)
            .on_hover(move |is_over, window, cx| point_at(index, *is_over, window, cx))
            .on_click(move |_, window, cx| on_pick(index, window, cx))
            // All keys go to it, though what had the focus before still has it.
            .when(is_here && stage == Stage::Open, |this| this.aria_focused());
        let heading = heading_above(index, option, &style).filter(|_| is_whole);
        div().flex().flex_col().flex_none().children(heading).child(row)
    });
    // As wide as its words, and a list of choices at least as wide as the field that it belongs to.
    let width = match place {
        Place::By { target, wide: true, .. } => target.size.width.max(LEAST),
        Place::Over { width, .. } => *width,
        _ => LEAST,
    };
    let has_notes = options.iter().any(|option| option.note.is_some());
    let search = search.as_ref().map(|search| search_line(search, &style));
    // Nobody knows yet how wide the words are.
    let about = if search.is_some() { WIDEST } else { px(210.) };
    let has_room = place.has_room(options, about.max(width), &style, window);
    let ground = points_at(if let Place::Above(target) = place { Some(*target) } else { None });
    let list = ground.id(("menu-at", turn)).role(Role::Menu).map(|this| {
        let list = div()
            .id("options")
            .flex()
            .flex_col()
            .scrolls()
            .track_scroll(scroll)
            .p(INSET)
            .children(rows.collect::<Vec<_>>())
            .children(nothing);
        match search {
            // It keeps its size while the list gets shorter.
            Some(search) => {
                let list = list.w(WIDEST.max(width)).h(SEARCHED.min(longest(window)));
                this.child(search).child(list)
            }
            None => {
                let list = list.min_w(width).max_h(longest(window));
                this.child(list.when(has_notes, |this| this.max_w(WIDEST.max(width))))
            }
        }
    });
    let list = match stage {
        Stage::Open => list.occlude().on_mouse_down_out(move |_, window, cx| on_close(window, cx)),
        Stage::Picked => list,
    };
    // Each one leaves by itself, also when another one opens right after it.
    let list = list.fades_out(("menu", turn));
    let at = match *place {
        Place::At(place) | Place::Over { at: place, .. } => anchored().position(place),
        Place::Above(target) => {
            anchored().attach(target, Anchor::TopLeft).anchor(Anchor::BottomLeft).offset(point(px(0.), -ABOVE))
        }
        Place::By { target, anchor, .. } => {
            let (corner, down) = match anchor {
                Anchor::TopLeft => (Anchor::BottomLeft, 1.),
                Anchor::TopRight => (Anchor::BottomRight, 1.),
                Anchor::TopCenter => (Anchor::BottomCenter, 1.),
                Anchor::BottomLeft => (Anchor::TopLeft, -1.),
                Anchor::BottomRight => (Anchor::TopRight, -1.),
                Anchor::BottomCenter => (Anchor::TopCenter, -1.),
                side => (side, 0.),
            };
            anchored().attach(target, corner).anchor(anchor).offset(point(px(0.), px(4. * down)))
        }
    };
    let has_to_leave = !has_room || is_on_desktop(window, cx);
    leaves(at.snap_to_window_with_margin(MARGIN).child(list), has_to_leave).into_any_element()
}

/// What somebody looks for in a long list. All keys go to an open menu, so this only shows what they typed.
fn search_line(search: &str, style: &Style) -> Div {
    let c = &style.colors;
    let caret = || div().flex_none().w(px(1.)).h(px(16.)).bg(c.accent);
    let words = div().text_body(style).min_w_0().truncate();
    let line = div().flex().items_center().gap(px(10.)).h(px(38.)).px(px(15.)).border_b_1().border_color(c.divider);
    let line = line.child(Icon::Search.size(px(16.)).text_color(c.text_secondary));
    if search.is_empty() {
        line.child(div().flex().child(caret()).child(words.text_color(c.text_tertiary).child("Search")))
    } else {
        let search = SharedString::from(search.to_owned());
        line.child(div().flex().min_w_0().items_center().child(words.child(search)).child(caret()))
    }
}

/// The menu that is open in a window.
struct OpenMenu {
    place: Place,
    options: Vec<Picked>,
    on_pick: OnPick,
    stand: Stand,
    /// The [`Menu`] that opened it.
    from: Option<EntityId>,
    /// Where and when the press began that opened it, as long as the button is held.
    held: Option<(Point<Pixels>, Instant)>,
    turn: usize,
}

impl OpenMenu {
    fn new(place: Place, mut options: Vec<Picked>, on_pick: OnPick) -> Self {
        // What keeps its icon has a group of its own, so that the words of all others begin at the same place.
        let keeps = |option: &Picked| option.icon.is_some_and(keeps_icon);
        for index in 1..options.len() {
            options[index].divided |= keeps(&options[index]) || keeps(&options[index - 1]);
        }
        let search = (options.len() > MANY).then(String::new);
        Self { place, options, on_pick, stand: Stand { search, ..Stand::default() }, from: None, held: None, turn: 0 }
    }
}

#[derive(Default)]
struct OpenMenus {
    open: HashMap<WindowId, OpenMenu>,
    /// The last one of a window in which somebody picked something, and when.
    picked: HashMap<WindowId, (OpenMenu, Instant)>,
    /// Which one a click elsewhere closed last.
    closed: Option<(EntityId, Instant)>,
    turns: usize,
}

impl OpenMenus {
    fn close(&mut self, id: WindowId) {
        self.open.remove(&id);
        self.picked.remove(&id);
    }
}

/// The row that somebody picks goes out and on again before the menu goes, so that everybody sees that it took it. What it
/// does begins at once.
const GOES_OUT: Duration = Duration::from_millis(30);
const COMES_ON: Duration = Duration::from_millis(180);
const GOES: Duration = Duration::from_millis(310);

/// Does what the menu of a window has at this place.
fn pick(index: usize, window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let is_still = cx.reduce_motion();
    let menus = cx.default_global::<OpenMenus>();
    let Some(mut menu) = menus.open.remove(&id) else { return };
    let on_pick = menu.on_pick.clone();
    menu.stand.at = Some(index);
    let turn = menu.turn;
    if !is_still {
        let since = Instant::now();
        menus.picked.insert(id, (menu, since));
        let blinks = window.spawn(cx, async move |cx| {
            for at in [GOES_OUT, COMES_ON, GOES] {
                cx.background_executor().timer(at.saturating_sub(since.elapsed())).await;
                let _ = cx.update(|window, cx| {
                    // What is seen of it goes by the time.
                    cx.default_global::<OpenMenus>();
                    window.draw_changed();
                });
            }
            let _ = cx.update(|_, cx| {
                let picked = &mut cx.default_global::<OpenMenus>().picked;
                if picked.get(&id).is_some_and(|(menu, _)| menu.turn == turn) {
                    picked.remove(&id);
                }
            });
        });
        blinks.detach();
    }
    window.draw_changed();
    on_pick(index, window, cx);
}

impl Global for OpenMenus {}

/// Opens a list of things to do where somebody clicked with the right button. The window draws it with [`menu_layer`].
pub fn open_menu(
    place: Point<Pixels>,
    options: Vec<Picked>,
    on_pick: impl Fn(usize, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    put_up(OpenMenu::new(Place::At(place), options, Rc::new(on_pick)), window, cx);
}

/// A menu that somebody opened, for whatever has to look different until it's closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Opened(usize);

impl Opened {
    pub fn is_open(self, window: &Window, cx: &App) -> bool {
        let id = window.window_handle().window_id();
        cx.try_global::<OpenMenus>().and_then(|menus| menus.open.get(&id)).is_some_and(|menu| menu.turn == self.0)
    }
}

/// The same above something in the window, with an arrow to the middle of it, as in the Dock of macOS.
pub fn open_menu_above(
    target: Bounds<Pixels>,
    options: Vec<Picked>,
    on_pick: impl Fn(usize, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> Opened {
    put_up(OpenMenu::new(Place::Above(target), options, Rc::new(on_pick)), window, cx);
    Opened(cx.default_global::<OpenMenus>().turns)
}

/// A line around the row that an open menu is about, for a child of the row. The menu lies beside it and doesn't say it.
pub(crate) fn asked_about(radius: Pixels) -> impl IntoElement {
    let line = move |bounds: Bounds<Pixels>, (), window: &mut Window, cx: &mut App| {
        let id = window.window_handle().window_id();
        let Some(menu) = cx.try_global::<OpenMenus>().and_then(|menus| menus.open.get(&id)) else { return };
        if matches!(menu.place, Place::At(place) if bounds.contains(&place)) {
            let line = outline(bounds, cx.style().colors.accent, BorderStyle::Solid);
            window.paint_quad(line.corner_radii(radius).border_widths(px(2.)));
        }
    };
    canvas(|_, _, _| {}, line).absolute().inset_0()
}

/// For rows and cards. What a click with the right button offers is the same as under the three dots, so both ask one
/// function.
pub trait RightClickMenu: InteractiveElement + Sized {
    fn right_click_menu<Run>(self, make: impl Fn(&mut Window, &mut App) -> (Vec<Picked>, Run) + 'static) -> Self
    where
        Run: Fn(usize, &mut Window, &mut App) + 'static,
    {
        self.on_mouse_down(MouseButton::Right, move |event, window, cx| {
            // Not for what is around it as well.
            cx.stop_propagation();
            let (options, run) = make(window, cx);
            open_menu(event.position, options, run, window, cx);
        })
    }
}

impl<E: InteractiveElement> RightClickMenu for E {}

fn put_up(menu: OpenMenu, window: &mut Window, cx: &mut App) {
    if !menu.options.is_empty() {
        if is_on_desktop(window, cx) {
            // A click doesn't make such a window active. Without that, the menu has no keys, and it stays open when
            // somebody clicks beside it.
            window.activate_window();
        }
        let id = window.window_handle().window_id();
        let menus = cx.default_global::<OpenMenus>();
        menus.turns += 1;
        // The one before it leaves at the same time.
        menus.close(id);
        menus.open.insert(id, OpenMenu { turn: menus.turns, ..menu });
        window.draw_changed();
    }
}

/// Lets people use an open menu from the keyboard. Nothing else gets the keys until then.
pub(crate) fn init(cx: &mut App) {
    cx.intercept_keystrokes(|event, window, cx| {
        let id = window.window_handle().window_id();
        let Some(menus) = cx.try_global::<OpenMenus>().filter(|menus| menus.open.contains_key(&id)) else { return };
        let menu = &menus.open[&id];
        let found = menu.stand.found(&menu.options);
        let at = menu.stand.at.and_then(|at| found.iter().position(|index| *index == at));
        let last = found.len().saturating_sub(1);
        let change = |change: &dyn Fn(&mut OpenMenu), cx: &mut App| {
            if let Some(menu) = cx.global_mut::<OpenMenus>().open.get_mut(&id) {
                change(menu);
            }
        };
        let go = |to: usize, cx: &mut App| change(&|menu| menu.stand.go(to, &found), cx);
        let look_for = |search: String, cx: &mut App| {
            change(&|menu| menu.stand.look_for(search.clone(), &menu.options), cx);
        };
        let search = menu.stand.search.clone();
        let is_searching = search.as_ref().is_some_and(|search| !search.is_empty());
        match event.keystroke.key.as_str() {
            "down" | "tab" => go(at.filter(|at| *at < last).map_or(0, |at| at + 1), cx),
            "up" => go(at.filter(|at| *at > 0).map_or(last, |at| at - 1), cx),
            "home" => go(0, cx),
            "end" => go(last, cx),
            "escape" => cx.global_mut::<OpenMenus>().close(id),
            key if key == "enter" || key == "space" && !is_searching => {
                if let Some(at) = at {
                    pick(found[at], window, cx);
                }
            }
            "backspace" => {
                if let Some(mut search) = search.filter(|search| !search.is_empty()) {
                    search.pop();
                    look_for(search, cx);
                }
            }
            key => {
                let typed = if key == "space" { Some(" ".into()) } else { event.keystroke.key_char.clone() };
                let typed = typed.filter(|typed| !typed.chars().any(char::is_control));
                match (typed, search) {
                    (Some(typed), Some(search)) => look_for(search + &typed, cx),
                    // In a short list a letter goes to the next one that begins with it.
                    (Some(typed), None) if !typed.trim().is_empty() => {
                        let typed = typed.to_lowercase();
                        let begins = |index: &usize| menu.options[*index].text.to_lowercase().starts_with(&typed);
                        let after = at.or(menu.stand.selected).map_or(0, |at| at + 1);
                        if let Some(next) = (after..=last).chain(0..after.min(last + 1)).find(begins) {
                            go(next, cx);
                        }
                    }
                    _ => {}
                }
            }
        }
        window.draw_changed();
        cx.stop_propagation();
    })
    .detach();
}

/// The button was let go that opened the menu of a window. On an option that picks it, like a click.
fn let_go(at: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let menus = cx.default_global::<OpenMenus>();
    let Some(menu) = menus.open.get_mut(&id) else { return };
    let Some((from, when)) = menu.held.take() else { return };
    // Whoever only presses slowly wants the menu to stay, also where it comes out right under the pointer.
    if (at - from).magnitude() < 6. {
        return;
    }
    match menu.stand.at {
        Some(option) => return pick(option, window, cx),
        None if when.elapsed() > HOLDS => menus.close(id),
        None => return,
    }
    window.draw_changed();
}

/// Hears where the button is let go, see [`let_go`].
fn until_let_go() -> impl IntoElement {
    let paint = |_, (), window: &mut Window, _: &mut App| {
        window.on_mouse_event(|event: &MouseUpEvent, phase, window, cx| {
            if phase.capture() && event.button == MouseButton::Left {
                let_go(event.position, window, cx);
            }
        });
    };
    canvas(|_, _, _| {}, paint).absolute()
}

/// Whether a menu is open in this window, which has a use for the next key.
pub fn is_menu_open(window: &Window, cx: &App) -> bool {
    let id = window.window_handle().window_id();
    cx.try_global::<OpenMenus>().is_some_and(|menus| menus.open.contains_key(&id))
}

/// The menu that is open in this window. Every window of the app has this on top.
pub fn menu_layer(window: &Window, cx: &App) -> Vec<AnyElement> {
    let id = window.window_handle().window_id();
    let veil = waiting_veil(window, cx);
    let Some(menus) = cx.try_global::<OpenMenus>() else { return veil.into_iter().collect() };
    let picked = menus.picked.get(&id).filter(|(_, since)| since.elapsed() < GOES).map(|(menu, since)| {
        let is_out = (GOES_OUT..COMES_ON).contains(&since.elapsed());
        let stand = Stand { at: menu.stand.at.filter(|_| !is_out), ..menu.stand.clone() };
        let (turn, stage) = (menu.turn, Stage::Picked);
        list_at(&menu.place, &menu.options, &stand, turn, stage, |_, _, _| {}, |_, _| {}, window, cx)
    });
    let open = menus.open.get(&id).map(|menu| {
        let from = menu.from;
        let close = move |window: &mut Window, cx: &mut App| {
            let menus = cx.default_global::<OpenMenus>();
            menus.close(id);
            menus.closed = from.map(|from| (from, Instant::now()));
            window.draw_changed();
        };
        list_at(&menu.place, &menu.options, &menu.stand, menu.turn, Stage::Open, pick, close, window, cx)
    });
    let is_held = menus.open.get(&id).is_some_and(|menu| menu.held.is_some());
    let held = is_held.then(|| until_let_go().into_any_element());
    veil.into_iter().chain(picked).chain(open).chain(held).collect()
}

/// The line above what is parted from the rest.
fn parting(style: &Style) -> Div {
    div().absolute().top(px(-PARTED / 2. - 0.5)).left(px(11.)).right(px(11.)).h(px(1.)).bg(style.colors.divider)
}

/// Whether something in a menu has its icon in front. As in macOS 27, words are enough for most, and those that hand
/// something on to somewhere else stand out by it.
fn keeps_icon(icon: Icon) -> bool {
    matches!(icon, Icon::Named("share" | "print" | "qr-code"))
}

/// What the options of a list have in front of their words. What some of them have, the others leave room for.
#[derive(Clone, Copy)]
struct Fronts {
    checks: bool,
    /// Those with a line below their name have room for the picture that people know a group by.
    pictures: bool,
}

impl Fronts {
    fn of(options: &[Picked], checks: bool) -> Self {
        Self { checks, pictures: options.iter().any(|option| option.note.is_some() && option.sign.is_some()) }
    }

    /// As large as the pictures of people, so that all names begin at the same place.
    fn picture(option: &Picked, c: &Colors) -> AnyElement {
        let icon = match &option.sign {
            Some(Sign::Icon(icon)) => Some(*icon),
            Some(sign) => return sign.size(LEAST_FACE - px(2.)),
            None => option.icon,
        };
        let icon = icon.map(|icon| icon.size(px(16.)).plain().text_color(c.text));
        let ground = div().flex().items_center().justify_center().size(LEAST_FACE).rounded(LEAST_FACE * GROUP);
        ground.bg(c.control).children(icon).into_any_element()
    }
}

/// `is_here` is the one under the pointer, or that the arrow keys went to.
fn menu_row(
    id: impl Into<ElementId>,
    option: &Picked,
    is_here: bool,
    fronts: Fronts,
    is_picked: bool,
    parted: bool,
    style: &Style,
) -> gpui_kit::Stateful<Div> {
    let c = if is_here { &style.colors.on_selected() } else { &style.colors };
    let check = fronts.checks.then(|| {
        let mark = is_picked.then(|| Icon::Check.size(px(13.)).plain().text_color(c.text));
        div().flex().flex_none().justify_center().w(px(13.)).ml(px(-3.)).mr(px(-4.)).children(mark)
    });
    div()
        .id(id.into())
        .map(|this| match fronts.checks {
            true => this.role(Role::MenuItemRadio).aria_toggled(if is_picked { Toggled::True } else { Toggled::False }),
            false => this.role(Role::MenuItem),
        })
        .aria_label(option.text.clone())
        // As it lights up at once under the pointer, a press adds nothing.
        .active(|this| this)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(9.))
        .min_h(px(if option.avatar.is_some() || fronts.pictures { FACE_ROW } else { ROW }))
        .px(px(11.))
        .rounded(MENU_RADIUS - INSET)
        .text_body(style)
        .text_color(c.text)
        .when(option.note.is_some(), |this| this.py(px(6.)))
        .when(parted, |this| this.mt(px(PARTED)))
        .when(is_here, |this| this.bg(style.colors.accent_ground))
        .when(parted, |this| this.child(parting(style)))
        .children(check)
        .children(option.color.map(dot))
        .children(option.emoji.as_ref().map(|emoji| Picture::new(emoji).size(px(16.))))
        .children(option.avatar.clone())
        .map(|this| match fronts.pictures {
            true => this.child(div().flex_none().child(Fronts::picture(option, c))),
            // A picture is a little larger than an icon, but the names stay in line.
            false => this
                .children(option.icon.map(|icon| icon.size(px(16.)).plain().text_color(c.text)))
                .children(option.sign.as_ref().map(|sign| div().flex_none().mx(px(-1.)).child(sign.small()))),
        })
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .when_some(option.font.clone(), |this, font| this.font_family(font))
                        .child(option.text.clone()),
                )
                .children(
                    option.note.clone().map(|note| div().text_caption(style).text_color(c.text_secondary).child(note)),
                ),
        )
        .children(
            option
                .keys
                .clone()
                .map(|keys| div().flex_none().pl(px(18.)).text_body(style).text_color(c.text_tertiary).child(keys)),
        )
}

/// The closed state of a [`Choice`], also for what opens something else than a list, such as a [`flyout`](crate::flyout).
#[derive(IntoElement)]
pub struct Shown {
    id: ElementId,
    name: SharedString,
    text: SharedString,
    color: Option<Hsla>,
    emoji: Option<SharedString>,
    /// Whether it stands in a form, under what it is called. Otherwise it is the last thing in a row that says so already.
    is_field: bool,
    explained: Option<SharedString>,
    open: bool,
}

impl Shown {
    /// `name` is what it is about, and `text` what is chosen. It stands at the end of a row that says its name.
    pub fn new(id: impl Into<ElementId>, name: impl Into<SharedString>, text: impl Into<SharedString>) -> Self {
        let (id, name, text) = (id.into(), name.into(), text.into());
        Self { id, name, text, color: None, emoji: None, is_field: false, explained: None, open: false }
    }

    /// Beside other fields of a form, and as wide as there is room.
    pub fn in_form(mut self) -> Self {
        self.is_field = true;
        self
    }

    /// What there is to know about it, for whoever points at it.
    pub fn explained(mut self, words: impl Into<SharedString>) -> Self {
        self.explained = Some(words.into());
        self
    }
}

impl Selectable for Shown {
    fn selected(mut self, selected: bool) -> Self {
        self.open = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.open
    }
}

impl RenderOnce for Shown {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let focus = KeyboardFocus::of(&self.id, window, cx);
        let c = &style.colors;
        let ground = if self.open { c.control_pressed } else { c.control };
        let arrows = |size| Icon::Named("more-up-down").size(px(size)).plain();
        let height = style.metrics.control_height + if self.is_field { px(4.) } else { px(0.) };
        let this = div()
            .id(self.id)
            .role(Role::ComboBox)
            .aria_label(self.name)
            .aria_value(self.text.clone())
            .group("choice")
            .relative()
            .flex()
            .items_center()
            .h(height)
            .rounded(height / 2.)
            .track_focus(&focus.handle)
            .text_body(&style)
            .when_some(self.explained, |this, words| {
                this.tooltip(move |window, cx| Tooltip::new(words.clone()).build(window, cx))
            })
            .children(self.color.map(dot))
            .children(self.emoji.map(|emoji| Picture::new(&emoji).size(px(16.))));
        let text = div().min_w_0().truncate().child(self.text);
        let this = match self.is_field {
            true => this
                .gap(px(10.))
                .w_full()
                .pl(px(FIELD_WORDS))
                .pr(px(10.))
                .bg(ground)
                .when(!self.open, |this| this.hover(|this| this.bg(c.control_hover)))
                .child(text.flex_1())
                .child(arrows(14.).text_color(c.text_secondary)),
            // Only its words and a small button, as in the settings of macOS. Under the mouse all of it is the button.
            false => this
                .gap(px(8.))
                .h(high(24.))
                .rounded(px(ROW_CORNER))
                .pl(px(ROW_WORDS))
                .pr(px(2.))
                .map(|this| match self.open {
                    true => this.bg(ground),
                    false => this.hover(|this| this.bg(ground)),
                })
                .child(text)
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(high(20.))
                        .rounded_full()
                        .when(!self.open, |this| this.bg(ground))
                        .group_hover("choice", |this| this.bg(gpui_kit::transparent_black()))
                        .child(arrows(13.).text_color(c.text)),
                ),
        };
        let corner = if self.is_field { height / 2. } else { px(ROW_CORNER) };
        this.children(focus.ring(corner, &style))
    }
}

/// A few ways to look at the same thing, side by side.
#[derive(IntoElement, Clone)]
pub struct Segmented {
    id: ElementId,
    options: Vec<SharedString>,
    notes: Vec<SharedString>,
    selected: usize,
    on_pick: OnPick,
    in_toolbar: bool,
    folded: bool,
}

impl Segmented {
    pub fn new(
        id: &'static str,
        options: &'static [&'static str],
        selected: usize,
        on_pick: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self::of(id, options.iter().map(|&name| name.into()).collect(), selected, on_pick)
    }

    /// The same for words that are only known while the app runs.
    pub fn of(
        id: impl Into<ElementId>,
        options: Vec<SharedString>,
        selected: usize,
        on_pick: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        let (id, on_pick) = (id.into(), Rc::new(on_pick));
        Self { id, options, notes: Vec::new(), selected, on_pick, in_toolbar: false, folded: false }
    }

    /// One button with the picked option on it, which opens a menu with all of them.
    fn folded(self) -> Menu {
        let name = self.options.get(self.selected).cloned().unwrap_or_default();
        let options = self.options.into_iter().enumerate();
        let options = options.map(|(index, name)| Picked::from(name).chosen(index == self.selected)).collect();
        let button = Button::new((self.id.clone(), "folded"), name).opens_menu();
        let mut menu = menu(self.id, button, Anchor::TopRight, options, move |index, window, cx| {
            (self.on_pick)(index, window, cx);
        });
        if self.in_toolbar {
            menu.put_in_toolbar(Look { in_group: true, folded: None });
        }
        menu
    }

    pub(crate) fn id(&self) -> &ElementId {
        &self.id
    }

    /// As high as everything on a [`Toolbar`](crate::Toolbar), which brings the ground for it. Without enough room there it
    /// [folds](Self::folded).
    pub(crate) fn put_in_toolbar(&mut self, look: Look) {
        self.in_toolbar = true;
        self.folded = look.folded == Some(true);
    }

    /// What each option leads to, in the same order. It shows while the mouse rests on one, before anybody picks it.
    pub fn notes(mut self, notes: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        self.notes = notes.into_iter().map(Into::into).collect();
        self
    }
}

impl RenderOnce for Segmented {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        const EVEN: f32 = 350.;
        // On a toolbar the ground goes around the light. Elsewhere that covers it up to its edge.
        let edge = if self.in_toolbar { 2. } else { 0. };
        if self.folded {
            return self.folded().into_any_element();
        }
        let style = cx.style();
        let c = &style.colors;
        let height = if self.in_toolbar { style.metrics.tool_height } else { style.metrics.control_height };
        let radius = height / 2.;
        let inner = radius - px(edge);

        // The light under the picked one is an element of its own, so it has to know where everything is.
        let widths = self.options.iter().map(|name| {
            let text = text_width(name, style.metrics.body.size, FontWeight::MEDIUM, &style, window);
            text.as_f32().ceil() + 24.
        });
        let mut widths: Vec<f32> = widths.collect();
        // All as wide as the widest, as long as that takes no more room than most lines have.
        let widest = widths.iter().copied().fold(0., f32::max);
        if widest * widths.len() as f32 <= wide(EVEN).as_f32() {
            widths.fill(widest);
        }
        let mut end = 0.;
        let places = widths.into_iter().map(|width| {
            end += width;
            (end - width, width)
        });
        let places: Vec<_> = places.collect();

        let mut buttons: Vec<AnyElement> = Vec::new();
        for (index, (name, (_, width))) in self.options.iter().zip(&places).enumerate() {
            let (on_pick, picked) = (self.on_pick.clone(), index == self.selected);
            let id = ElementId::from((self.id.clone(), SharedString::from(index.to_string())));
            let focus = KeyboardFocus::of(&id, window, cx);
            let button = div()
                .id(id)
                .role(Role::Tab)
                .aria_label(name.clone())
                .aria_selected(picked)
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .h_full()
                .w(px(*width))
                .rounded(inner)
                .text_body(&style)
                .font_weight(FontWeight::MEDIUM)
                .text_color(if picked && !self.in_toolbar { c.on_accent } else { c.text })
                .when(!picked, |this| this.active(|this| this.bg(c.subtle_pressed)))
                .track_focus(&focus.handle)
                .on_click(move |_: &ClickEvent, window, cx| on_pick(index, window, cx))
                .child(name.clone())
                .children(focus.ring(inner, &style))
                .when_some(self.notes.get(index).cloned(), |this, note| {
                    this.tooltip(move |window, cx| Tooltip::new(note.clone()).build(window, cx))
                });
            buttons.push(button.into_any_element());
        }

        let light = places.get(self.selected).map(|&(left, width)| {
            let light = div().absolute().left(px(edge + left)).w(px(width)).top(px(edge)).bottom(px(edge));
            light.rounded(inner).bg(if self.in_toolbar { c.control } else { c.accent_ground })
        });
        // The light parts the picked one from the others, and a line parts those from each other.
        let is_parted = |index: usize| !self.in_toolbar && index != self.selected && index != self.selected + 1;
        let lines = places.iter().enumerate().skip(1).filter(|(index, _)| is_parted(*index)).map(|(_, (left, _))| {
            div().absolute().left(px(*left)).w(px(1.)).top(relative(0.25)).bottom(relative(0.25)).bg(c.text_disabled)
        });
        let lines: Vec<_> = lines.collect();
        div()
            .id(self.id)
            .role(Role::TabList)
            .relative()
            .flex()
            .flex_none()
            .h(height)
            .p(px(edge))
            .rounded(radius)
            .when(!self.in_toolbar, |this| this.bg(c.control))
            .children(lines)
            .children(light)
            .children(buttons)
            .into_any_element()
    }
}

/// A few options side by side, each with a small picture of what it does. For what is easier to see than to say.
#[derive(IntoElement)]
pub struct Pictured {
    id: ElementId,
    label: SharedString,
    options: Vec<(SharedString, AnyElement)>,
    notes: Vec<SharedString>,
    /// How narrow each may be before they take another line.
    least: Pixels,
    selected: Option<usize>,
    on_pick: OnPick,
}

impl Pictured {
    /// `label` is what is chosen here, for those who do not see it.
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        options: Vec<(SharedString, AnyElement)>,
        selected: impl Into<Option<usize>>,
        on_pick: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        let selected = selected.into();
        let (notes, least) = (Vec::new(), px(190.));
        Self { id: id.into(), label: label.into(), options, notes, least, selected, on_pick: Rc::new(on_pick) }
    }

    /// For pictures that say enough when they are smaller, so that more of them fit side by side.
    pub fn at_least(mut self, width: Pixels) -> Self {
        self.least = width;
        self
    }

    /// With small words under each name.
    pub fn notes(mut self, notes: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        self.notes = notes.into_iter().map(Into::into).collect();
        self
    }
}

impl RenderOnce for Pictured {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let radius = px(12.);
        let mut buttons: Vec<AnyElement> = Vec::new();
        for (index, (name, picture)) in self.options.into_iter().enumerate() {
            let (on_pick, picked) = (self.on_pick.clone(), Some(index) == self.selected);
            let id = ElementId::from((self.id.clone(), SharedString::from(index.to_string())));
            let focus = KeyboardFocus::of(&id, window, cx);
            let note = self.notes.get(index).cloned();
            let dot = div().flex_none().size(px(16.)).rounded_full().map(|this| match picked {
                true => this.border(px(4.5)).border_color(c.accent_ground).bg(c.on_accent),
                false => this.border_1().border_color(c.text_tertiary),
            });
            let button = div()
                .id(id)
                .role(Role::RadioButton)
                .aria_label(name.clone())
                .aria_toggled(if picked { Toggled::True } else { Toggled::False })
                .relative()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(10.))
                .p(px(8.))
                .pb(px(10.))
                .rounded(radius)
                .border_1()
                .cursor_pointer()
                .map(|this| match picked {
                    true => this.bg(c.selected).border_color(c.accent),
                    false => this.border_color(c.control_border).hover(|this| this.bg(c.subtle_hover)),
                })
                .track_focus(&focus.handle)
                .on_click(move |_: &ClickEvent, window, cx| on_pick(index, window, cx))
                .child(picture)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(4.))
                        .text_body(&style)
                        .when(picked, |this| this.font_weight(FontWeight::SEMIBOLD))
                        .child(dot)
                        .child(div().min_w_0().child(name)),
                )
                .children(note.map(|note| div().pl(px(28.)).mt(px(-8.)).text_caption(&style).child(note)))
                .children(focus.ring(radius, &style));
            buttons.push(button.into_any_element());
        }
        let room = window.use_keyed_state((self.id.clone(), "room"), cx, |_, _| None::<Pixels>);
        // Before it was drawn once, nobody knows how wide it is.
        let wide = room.read(cx).unwrap_or_else(|| page_width(window, cx).min(px(860.)));
        let columns = columns(buttons.len(), wide, self.least);
        let measure = canvas(
            move |bounds: Bounds<Pixels>, _, cx: &mut App| {
                if *room.read(cx) != Some(bounds.size.width) {
                    room.update(cx, |room, cx| {
                        *room = Some(bounds.size.width);
                        cx.notify();
                    });
                }
            },
            |_, (), _, _| (),
        );
        div()
            .id(self.id)
            .role(Role::RadioGroup)
            .aria_label(self.label)
            .relative()
            .grid()
            .grid_cols(columns)
            .gap(BETWEEN_PICTURES)
            .children(buttons)
            .child(measure.absolute().inset_0())
    }
}

/// Between pictures to choose from.
const BETWEEN_PICTURES: Pixels = px(12.);

/// How many of `count` stand side by side, each at least this wide. The last row is as full as it can be.
fn columns(count: usize, room: Pixels, least: Pixels) -> u16 {
    let fit = ((room + BETWEEN_PICTURES) / (least + BETWEEN_PICTURES)).floor() as usize;
    let most = fit.clamp(1, count.max(1));
    let free = |columns: &usize| (columns - count % columns) % columns;
    (most.min(2)..=most).rev().min_by_key(free).unwrap_or(1) as u16
}

/// On or off, takes effect right away. The whole of it can be clicked, words included.
pub fn switch(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    _: &App,
    on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let label = label.into();
    Switch { id: id.into(), name: label.clone(), label, on, on_change: Rc::new(on_change) }
}

/// The same for a row that says already what it turns on. `name` is that, for those who do not see the row.
pub fn on_off(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    on: bool,
    _: &App,
    on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    Switch { id: id.into(), name: name.into(), label: SharedString::default(), on, on_change: Rc::new(on_change) }
}

/// How wide that is, for a line in a list that has none.
pub const ON_OFF: Pixels = px(TRACK);

/// With the proportions that a switch has on a Mac.
const TRACK: f32 = 50.;

#[derive(IntoElement)]
struct Switch {
    id: ElementId,
    name: SharedString,
    label: SharedString,
    on: bool,
    on_change: Rc<dyn Fn(bool, &mut Window, &mut App)>,
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        const HIGH: f32 = 22.;
        const EDGE: f32 = 2.;
        const KNOB: f32 = 31.;
        /// How much larger the glass is that the knob turns to.
        const GROWS: f32 = 1.6;
        let style = cx.style();
        let focus = KeyboardFocus::of(&self.id, window, cx);
        let (on, on_change, c) = (self.on, self.on_change, &style.colors);
        let held = held(&self.id, window, cx);
        let light = div().size_full().rounded_full().bg(c.accent);
        let light = posed("light", light).at(if on { Pose::REST } else { Pose::AWAY }, TINT);
        let at = |on: bool| if on { px(TRACK - 2. * EDGE - KNOB) } else { px(0.) };
        let knob = knob(size(px(KNOB), px(HIGH - 2. * EDGE)), GROWS, *held.read(cx), at(on), at(!on));
        let track = div()
            .relative()
            .flex_none()
            .w(px(TRACK))
            .h(px(HIGH))
            .rounded_full()
            .bg(c.control_pressed)
            .child(div().absolute().inset_0().child(light))
            .child(div().absolute().top(px(EDGE)).left(px(EDGE)).child(knob));
        let track = div().relative().flex_none().child(track).children(focus.ring(px(HIGH / 2.), &style));
        let label = (!self.label.is_empty()).then(|| div().min_w_0().child(self.label));
        let this = match label.is_some() && is_in_group(window) {
            true => line_of_form(&style).children(label.map(|label| label.flex_1())).child(track),
            false => {
                let this = div().flex().flex_none().max_w_full().items_center().gap(px(10.)).text_body(&style);
                this.child(track).children(label)
            }
        };
        this.id(self.id)
            .role(Role::Switch)
            .aria_label(self.name)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .track_focus(&focus.handle)
            .holds(&held)
            // The knob shows that.
            .active(|this| this)
            .on_click(move |_, window, cx| on_change(!on, window, cx))
    }
}

/// A day, or a day and a time, to go with [`DateField`].
pub fn date_state(with_time: bool, window: &mut Window, cx: &mut App) -> Entity<DatePickerState> {
    cx.new(|cx: &mut Context<DatePickerState>| {
        let state = DatePickerState::new(window, cx).first_day_of_week(region().first_weekday);
        if with_time {
            let (cycle, format) = if region().clock_24 {
                (HourCycle::H23, "%a %-d %b %Y, %H:%M")
            } else {
                (HourCycle::H12, "%a %-d %b %Y, %-I:%M %P")
            };
            state.time_precision(TimePrecision::Minute).hour_cycle(cycle).date_format(format)
        } else {
            state.date_format("%a %-d %b %Y")
        }
    })
}

/// A field to pick a day in. Make the state with [`date_state`].
#[derive(IntoElement)]
pub struct DateField {
    state: Entity<DatePickerState>,
    label: SharedString,
    without: Option<SharedString>,
    aside: Option<AnyElement>,
}

impl DateField {
    pub fn new(state: &Entity<DatePickerState>, label: impl Into<SharedString>) -> Self {
        Self { state: state.clone(), label: label.into(), without: None, aside: None }
    }

    /// There does not have to be a day. `without` says what that means, such as `Always`.
    pub fn optional(mut self, without: impl Into<SharedString>) -> Self {
        self.without = Some(without.into());
        self
    }

    /// In a row of a form, with a small button in front of the field.
    pub fn aside(mut self, aside: Option<impl IntoElement>) -> Self {
        self.aside = aside.map(IntoElement::into_any_element);
        self
    }
}

impl RenderOnce for DateField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let picker = DatePicker::new(&self.state)
            .appearance(false)
            .with_size(style.metrics.body.size / 0.875)
            .accessibility_label(self.label.clone())
            .when_some(self.without, |this, words| this.placeholder(words).cleanable(true));
        if is_in_group(window) && !self.label.is_empty() {
            let height = style.metrics.control_height - px(2.);
            let picker = div()
                .flex()
                .items_center()
                .h(height)
                .rounded(height / 2.)
                .bg(c.control)
                .hover(|this| this.bg(c.control_hover))
                .child(picker.w_auto());
            let value = div().flex().items_center().gap(px(4.)).children(self.aside).child(picker);
            return form_row(self.label, value, cx);
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(5.))
            .when(!self.label.is_empty(), |this| this.child(div().text_label(&style).child(self.label)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(style.metrics.control_height + px(4.))
                    .px(px(4.))
                    .rounded(style.metrics.control_radius)
                    .border_1()
                    .border_color(c.field_edge)
                    .bg(c.field)
                    .hover(|this| this.bg(c.control_hover))
                    .child(picker),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_row_of_pictures_is_not_left_nearly_empty() {
        let columns = |count, room| columns(count, px(room), px(190.));
        assert_eq!(columns(4, 860.), 4);
        // Not three of them with one below.
        assert_eq!(columns(4, 700.), 2);
        assert_eq!(columns(5, 860.), 3);
        assert_eq!(columns(3, 300.), 1);
        assert_eq!(columns(2, 2000.), 2);
    }
}
