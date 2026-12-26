// Added for Private Home Hub.
//! How elements look while the pointer is over them and while they are pressed, and how they get there.
//!
//! Upstream builds the view around an element again when the pointer comes to it, leaves it, presses or lets go, for the
//! element to be painted in its `hover` or `active` style. A view can be a whole page, so moving the pointer across a page
//! builds all of it many times a second. And the element jumps from one style to the other.
//!
//! Most of these styles only change colors, how much can be seen through an element, or its shadow. Such an element is always
//! painted as if nobody pointed at it, and the frame keeps what is different in its other styles, which are its looks here.
//! When the pointer does something, no view is built: the frame is drawn again from the last one, and what was painted for
//! the element is changed on its way to the screen ([`present`]). That can be a little more in each frame, so an element
//! goes softly from one look to the other, as [`LookGlides`] says.
//!
//! What is changed is put back before the next frame is drawn ([`restore`]). So every frame begins with what was painted, and
//! an element that lies in another one can have looks as well.

use crate::{
    App, Background, BackgroundTag, Bounds, BoxShadow, Corners, Edges, ElementClickedState,
    ElementHoverState, Fill, HitboxId, Hsla, InteractiveElementState, Interactivity, PaintQuad,
    Pixels, Quad, Rgba, SpringConfig, SpringState, Style, StyleRefinement, Window, quad,
    scene::{PaintOperation, Primitive, Scene},
};
use gpui_scheduler::Instant;
use gpui_util::collections::FxHashMap;
use refineable::Refineable as _;
use smallvec::SmallVec;
use std::{
    cell::{Cell, RefCell},
    cmp::Reverse,
    mem,
    ops::Range,
    rc::Rc,
    time::Duration,
};

/// What begins to glide is this far already in its first frame, so that it answers at once.
pub(super) const HEAD_START: Duration = Duration::from_millis(8);

/// How something gets from one look to another.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Glide {
    /// It is there with the next frame.
    #[default]
    AtOnce,
    /// It takes this long, along a curve from 0, 0 to 1, 1 with these two control points.
    Curve(Duration, [f32; 4]),
    /// It goes there like something on a spring.
    Spring(SpringConfig),
}

impl SpringConfig {
    /// See [`Glide::spring`].
    pub const fn answers(response: f32, damping: f32) -> Self {
        let speed = std::f32::consts::TAU / response;
        Self::new(speed * speed, 2. * damping * speed, 1.)
    }
}

impl Glide {
    /// Takes so many milliseconds, along a curve with the four numbers that CSS has for it.
    pub const fn curve(milliseconds: u64, points: [f32; 4]) -> Self {
        Self::Curve(Duration::from_millis(milliseconds), points)
    }

    /// A spring as SwiftUI describes it: about how many seconds it takes to answer, and how much it is held back. With 1
    /// or more it never goes too far.
    pub const fn spring(response: f32, damping: f32) -> Self {
        Self::Spring(SpringConfig::answers(response, damping))
    }

    /// Where something is that began to go from `from` to `to` so long ago, and how fast it still goes per second. `near`
    /// is how close to the end counts as there. Then it stands still.
    pub fn at(self, from: SpringState, to: f32, gone: Duration, near: f32) -> SpringState {
        let there = SpringState {
            position: to,
            velocity: 0.,
        };
        match self {
            Self::AtOnce => there,
            Self::Curve(takes, _) if gone >= takes => there,
            Self::Curve(takes, points) => {
                let share = along(points, gone.as_secs_f32() / takes.as_secs_f32());
                SpringState {
                    position: from.position + (to - from.position) * share,
                    velocity: 0.,
                }
            }
            Self::Spring(spring) => {
                let now = spring.step(from, to, gone.as_secs_f32());
                if spring.is_settled(now, to, near) {
                    there
                } else {
                    now
                }
            }
        }
    }
}

/// How elements get from one look to another, see [`App::set_look_glides`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LookGlides {
    /// When the pointer comes to an element, or to its group.
    pub come: Glide,
    /// When it leaves.
    pub leave: Glide,
    /// When the element is pressed.
    pub press: Glide,
    /// When it is let go.
    pub release: Glide,
}

impl App {
    /// Says how all elements get from one look to another, when the pointer comes, leaves, presses or lets go. An element can
    /// say something else with [`InteractiveElement::look_glides`](crate::InteractiveElement::look_glides). If the person
    /// prefers less motion, all of it happens at once.
    pub fn set_look_glides(&mut self, glides: LookGlides) {
        self.look_glides = glides;
    }
}

/// Why an element has another look, in the order in which they lie on top of each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reason {
    GroupHover,
    Hover,
    GroupActive,
    Active,
}

const REASONS: [Reason; 4] = [
    Reason::GroupHover,
    Reason::Hover,
    Reason::GroupActive,
    Reason::Active,
];

/// How much of the look of each reason shows, from 0 to 1.
type Lights = [f32; REASONS.len()];

/// How much of a look shows, from 0 to 1.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Light {
    is_on: bool,
    now: SpringState,
    /// Where it was when it began to move, and when that was. Nothing if it doesn't move.
    began: Option<(f32, Instant)>,
    at: Option<Instant>,
}

impl Light {
    fn still(is_on: bool) -> Self {
        let now = SpringState {
            position: if is_on { 1. } else { 0. },
            velocity: 0.,
        };
        Self {
            is_on,
            now,
            began: None,
            at: None,
        }
    }

    /// Goes on to where it is at `now`, on its way to on or off. With no time, it is there at once.
    fn go(&mut self, is_on: bool, now: Option<Instant>, glide: Glide) -> f32 {
        let Some(now) = now.filter(|_| glide != Glide::AtOnce) else {
            *self = Self::still(is_on);
            return self.now.position;
        };
        if self.is_on != is_on {
            self.is_on = is_on;
            let begins = now - HEAD_START;
            self.began = Some((self.now.position, begins));
            self.at.get_or_insert(begins);
        }
        let (Some((from, began)), Some(at)) = (self.began, self.at) else {
            return self.now.position;
        };
        let to = if is_on { 1. } else { 0. };
        let is_there = match glide {
            Glide::AtOnce => true,
            Glide::Curve(takes, curve) => {
                let gone = now.saturating_duration_since(began).as_secs_f32() / takes.as_secs_f32();
                self.now.position = from + (to - from) * along(curve, gone);
                gone >= 1.
            }
            Glide::Spring(spring) => {
                let since = now.saturating_duration_since(at).as_secs_f32();
                self.now = spring.step(self.now, to, since);
                (self.now.position - to).abs() < 0.005 && self.now.velocity.abs() < 0.1
            }
        };
        if is_there {
            *self = Self::still(is_on);
        } else {
            self.at = Some(now);
        }
        self.now.position.clamp(0., 1.)
    }
}

/// How far something is after `gone` of its time, along a curve from 0, 0 to 1, 1 with these two control points.
pub(super) fn along([x1, y1, x2, y2]: [f32; 4], gone: f32) -> f32 {
    if gone <= 0. || gone >= 1. {
        return gone.clamp(0., 1.);
    }
    let at = |a: f32, b: f32, t: f32| {
        let u = 1. - t;
        3. * u * u * t * a + 3. * u * t * t * b + t * t * t
    };
    // The curve always goes on to the right, so the place is found by halving.
    let (mut low, mut high) = (0., 1.);
    for _ in 0..20 {
        let middle = (low + high) / 2.;
        if at(x1, x2, middle) < gone {
            low = middle
        } else {
            high = middle
        }
    }
    at(y1, y2, (low + high) / 2.)
}

/// What gives an element its looks.
pub(crate) struct LitBy {
    hitbox: Option<HitboxId>,
    /// The groups that its styles for hover and for active go by.
    groups: [Option<HitboxId>; 2],
    hovered: Option<Rc<RefCell<ElementHoverState>>>,
    clicked: Option<Rc<RefCell<ElementClickedState>>>,
    /// The element keeps them when its view is built again.
    lights: Rc<RefCell<[Light; REASONS.len()]>>,
    glides: LookGlides,
    /// Whether the element isn't there any more, and only its last picture is.
    is_kept: Cell<bool>,
}

impl LitBy {
    /// Whether there is a reason for a look right now, without the view that is painted depending on the answer.
    fn is_on(&self, reason: Reason, window: &Window) -> bool {
        let is_over = |hitbox: Option<HitboxId>| {
            window.retained_state.dragged.is_none()
                && hitbox.is_some_and(|hitbox| hitbox.hovered_now(window))
        };
        let is_clicked = |which: fn(&ElementClickedState) -> bool| {
            self.clicked
                .as_ref()
                .is_some_and(|clicked| which(&clicked.borrow()))
        };
        // What is pressed only looks like it while the pointer is on it, as on a Mac.
        match reason {
            Reason::GroupHover => !window.last_input_was_touch() && is_over(self.groups[0]),
            Reason::Hover => !window.last_input_was_touch() && is_over(self.hitbox),
            Reason::GroupActive => is_clicked(|clicked| clicked.group) && is_over(self.groups[1]),
            Reason::Active => is_clicked(|clicked| clicked.element) && is_over(self.hitbox),
        }
    }

    /// How much each look shows in this frame.
    fn lights(&self, window: &mut Window) -> Lights {
        if self.is_kept.get() {
            return self
                .lights
                .borrow()
                .map(|light| light.now.position.clamp(0., 1.));
        }
        let is_on = REASONS.map(|reason| self.is_on(reason, window));
        if let Some(hovered) = &self.hovered {
            *hovered.borrow_mut() = ElementHoverState {
                group: is_on[0],
                element: is_on[1],
            };
        }
        let LookGlides {
            come,
            leave,
            press,
            release,
        } = self.glides;
        let lights = &mut *self.lights.borrow_mut();
        let mut shown = [0.; REASONS.len()];
        for (index, light) in lights.iter_mut().enumerate() {
            let is_hover = matches!(REASONS[index], Reason::GroupHover | Reason::Hover);
            let glide = match (is_hover, is_on[index]) {
                (true, true) => come,
                (true, false) => leave,
                (false, true) => press,
                (false, false) => release,
            };
            shown[index] = light.go(is_on[index], window.retained_state.glides_at, glide);
        }
        if lights.iter().any(|light| light.began.is_some()) {
            go_on(window);
        }
        shown
    }
}

/// Has another frame drawn after this one, because something still glides.
pub(super) fn go_on(window: &mut Window) {
    if !mem::replace(&mut window.retained_state.looks_glide, true) {
        window.on_next_frame(|window, _| crate::fast::retained::draw_next_frame(window));
    }
}

/// What the looks of an element have instead of what it has without them.
type Instead<T> = SmallVec<[(Reason, T); 2]>;

/// Something about what was painted that is different in some look.
enum Change {
    Background(Instead<Background>),
    Border(Instead<Hsla>),
    /// What is written in the element in its own color.
    Text {
        from: Hsla,
        instead: Instead<Hsla>,
    },
    /// The element was painted as clearly as it ever gets.
    Opacity {
        painted: f32,
        rests_at: f32,
        instead: Instead<f32>,
    },
    /// A shadow that only one look has, or none if nothing is there. The others have shadows of their own.
    Shadow {
        of: Option<Reason>,
        others: SmallVec<[Reason; 2]>,
    },
}

/// Something that was painted, and what is different about it in some look.
pub(crate) struct Look {
    lit_by: Rc<LitBy>,
    changes: SmallVec<[Change; 1]>,
}

/// Where a look begins among the paint operations of a frame, or ends. They lie inside each other like brackets, so a view
/// between them can be painted again or taken from the last frame.
#[derive(Clone)]
pub(crate) struct LookMark {
    at: usize,
    begins: Option<Rc<Look>>,
}

/// The looks of a frame.
#[derive(Default)]
pub(crate) struct FrameLooks {
    pub(crate) marks: Vec<LookMark>,
    /// What was painted, where [`present`] changed something.
    painted: Vec<(usize, PaintOperation)>,
    /// Whether something was painted to be seen that nobody sees without a look.
    has_stand_ins: bool,
    /// Whether [`present`] changed anything.
    has_changed: bool,
}

impl FrameLooks {
    pub(crate) fn clear(&mut self) {
        self.marks.clear();
        self.painted.clear();
        self.has_stand_ins = false;
        self.has_changed = false;
    }
}

/// What the element that is painted next has in its looks.
pub(crate) struct NextLook {
    lit_by: Rc<LitBy>,
    backgrounds: Instead<Option<Fill>>,
    borders: Instead<Option<Hsla>>,
    shadows: Instead<Vec<BoxShadow>>,
    around: SmallVec<[Change; 1]>,
}

/// Whether nothing of `quad` can be seen. It keeps its place among the paint operations, but isn't drawn.
#[inline]
pub(crate) fn is_invisible(quad: &Quad) -> bool {
    quad.background.is_transparent() && quad.border_color.is_transparent()
}

/// Finds out whether the styles for hover and active of an element only change what can be changed after it was painted. Then
/// it is laid out and painted without them.
pub(crate) fn note_styles(element: &mut Interactivity, _window: &Window) {
    #[cfg(test)]
    if _window.retained_state.without_looks {
        return;
    }
    let mut has_any = false;
    let mut are_looks = true;
    let hover = element
        .hover_style
        .as_deref_mut()
        .map(|style| (style, true));
    let others = [
        element
            .group_hover_style
            .as_mut()
            .map(|group| &mut *group.style),
        element
            .group_active_style
            .as_mut()
            .map(|group| &mut *group.style),
        element.active_style.as_deref_mut(),
    ];
    for (style, is_hover) in hover
        .into_iter()
        .chain(others.into_iter().flatten().map(|style| (style, false)))
    {
        has_any = true;
        are_looks &= is_look(style, is_hover);
    }
    element.has_looks = has_any && are_looks;
}

/// Whether a style only says something about colors, opacity and shadow. The cursor of a hover style only shows over the
/// element anyway.
fn is_look(style: &mut StyleRefinement, is_hover: bool) -> bool {
    let background = style.background.take();
    let border_color = style.border_color.take();
    let text_color = style.text.color.take();
    let opacity = style.opacity.take();
    let shadow = style.box_shadow.take();
    let cursor = if is_hover {
        style.mouse_cursor.take()
    } else {
        None
    };
    let is_all = *style == StyleRefinement::default();
    if is_hover {
        style.mouse_cursor = cursor;
    }
    style.background = background;
    style.border_color = border_color;
    style.text.color = text_color;
    style.opacity = opacity;
    style.box_shadow = shadow;
    is_all
}

/// Computes the style to lay out `element` with, and to paint it if it has no looks.
pub(crate) fn style_at_rest(
    element: &Interactivity,
    hitbox: Option<&crate::Hitbox>,
    state: Option<&mut InteractiveElementState>,
    window: &mut Window,
    cx: &mut App,
) -> Style {
    let before = mem::replace(&mut window.retained_state.at_rest, element.has_looks);
    let style = element.compute_style_internal(hitbox, state, window, cx);
    window.retained_state.at_rest = before;
    style
}

/// Computes the style to paint `element` with. If it has looks, that is the style without any of them, and [`take_next`] has
/// the rest.
pub(crate) fn compute_style(
    element: &mut Interactivity,
    hitbox: Option<&crate::Hitbox>,
    mut state: Option<&mut InteractiveElementState>,
    window: &mut Window,
    cx: &mut App,
) -> Style {
    element.is_look = false;
    if !element.has_looks {
        return element.compute_style_internal(hitbox, state, window, cx);
    }
    let mut style = style_at_rest(element, hitbox, state.as_deref_mut(), window, cx);
    if !can_look(element, window, cx) {
        let now = element.compute_style_internal(hitbox, state, window, cx);
        if let Some(color) = now
            .text
            .color
            .filter(|_| now.text.color != style.text.color)
        {
            let laid_out = style
                .text
                .color
                .unwrap_or_else(|| window.text_style().color);
            window.retained_state.other_text = Some((laid_out, color));
        }
        return now;
    }
    element.is_look = true;
    let looks = [
        (
            Reason::GroupHover,
            element
                .group_hover_style
                .as_ref()
                .map(|group| &*group.style),
        ),
        (Reason::Hover, element.hover_style.as_deref()),
        (
            Reason::GroupActive,
            element
                .group_active_style
                .as_ref()
                .map(|group| &*group.style),
        ),
        (Reason::Active, element.active_style.as_deref()),
    ];
    let looks = looks
        .into_iter()
        .filter_map(|(reason, look)| Some((reason, look?)));
    if let Some(cursor) = element
        .hover_style
        .as_ref()
        .and_then(|hover| hover.mouse_cursor)
    {
        style.mouse_cursor = Some(cursor);
    }

    let (mut backgrounds, mut borders, mut shadows) =
        (Instead::new(), Instead::new(), Instead::new());
    let (mut texts, mut opacities) = (Instead::new(), Instead::new());
    let mut so_far = style.clone();
    for (reason, look) in looks {
        so_far.refine(look);
        // Whatever isn't in a look stays as the looks below it have it.
        if look.background.is_some() {
            backgrounds.push((reason, so_far.background.clone()));
        }
        if look.border_color.is_some() {
            borders.push((reason, so_far.border_color));
        }
        if look.box_shadow.is_some() {
            shadows.push((reason, so_far.box_shadow.clone()));
        }
        if let Some(color) = look.text.color {
            texts.push((reason, color));
        }
        if let Some(opacity) = look.opacity {
            opacities.push((reason, opacity));
        }
    }
    let mut around = SmallVec::new();
    if !texts.is_empty() {
        let from = style
            .text
            .color
            .unwrap_or_else(|| window.text_style().color);
        if texts.iter().any(|(_, color)| *color != from) {
            around.push(Change::Text {
                from,
                instead: texts,
            });
        }
    }
    if !opacities.is_empty() {
        let rests_at = style.opacity.unwrap_or(1.);
        let painted = painted_opacity(element, rests_at);
        style.opacity = Some(painted);
        around.push(Change::Opacity {
            painted,
            rests_at,
            instead: opacities,
        });
    }

    let mut group = |name: Option<&crate::SharedString>| {
        name.and_then(|name| crate::elements::GroupHitboxes::get(name, cx))
    };
    let mut groups = [
        group(element.group_hover_style.as_ref().map(|it| &it.group)),
        group(element.group_active_style.as_ref().map(|it| &it.group)),
    ];
    let before = state.as_ref().and_then(|state| state.lit_by.clone());
    if let Some(before) = &before {
        // A view that is built on its own, inside one that stays, doesn't come by its groups. They are still where they were.
        for (group, before) in groups.iter_mut().zip(before.groups) {
            *group = group.or(before);
        }
    }
    let mut lit_by = LitBy {
        hitbox: hitbox.map(|hitbox| hitbox.id),
        groups,
        hovered: None,
        clicked: None,
        lights: Rc::default(),
        glides: element.look_glides.unwrap_or(cx.look_glides),
        is_kept: Cell::new(false),
    };
    if let Some(state) = &mut state {
        lit_by.hovered = Some(state.hover_state.get_or_insert_with(Rc::default).clone());
        lit_by.clicked = Some(state.clicked_state.get_or_insert_with(Rc::default).clone());
    }
    // What just came has the look at once that it has now.
    lit_by.lights = match before {
        Some(before) => before.lights.clone(),
        None => Rc::new(RefCell::new(
            REASONS.map(|reason| Light::still(lit_by.is_on(reason, window))),
        )),
    };
    let lit_by = Rc::new(lit_by);
    if let Some(state) = state {
        state.lit_by = Some(lit_by.clone());
    }
    window.retained_state.next_look = Some(NextLook {
        lit_by,
        backgrounds,
        borders,
        shadows,
        around,
    });
    style
}

/// An element whose looks differ in opacity is painted as it is when there is most of it. The others make less of that.
fn painted_opacity(element: &Interactivity, rests_at: f32) -> f32 {
    let of_groups = [&element.group_hover_style, &element.group_active_style]
        .into_iter()
        .filter_map(|group| group.as_ref()?.style.opacity);
    let own = [&element.hover_style, &element.active_style]
        .into_iter()
        .filter_map(|look| look.as_ref()?.opacity);
    of_groups.chain(own).fold(rests_at, f32::max)
}

/// The opacity that `element` is going to be painted with, for what is in it to know when it is prepainted. `at_rest` is
/// what it has without any look.
pub(crate) fn opacity_to_come(
    element: &Interactivity,
    at_rest: Option<f32>,
    window: &Window,
    cx: &App,
) -> Option<f32> {
    if !element.has_looks || !can_look(element, window, cx) {
        return at_rest;
    }
    let painted = painted_opacity(element, at_rest.unwrap_or(1.));
    at_rest
        .map(|_| painted)
        .or((painted != 1.).then_some(painted))
}

fn can_look(element: &Interactivity, window: &Window, cx: &App) -> bool {
    // A scroll layer paints its content into tiles, which are painted again as a whole.
    !cx.has_active_drag()
        && element.scroll_offset.is_none()
        && !crate::fast::layers::paint::inside_layer(window)
        && window.next_frame.scene.fast_purpose == crate::fast::scene::ScenePurpose::Draw
}

/// Takes what [`compute_style`] left for the element that is painted now.
#[inline(always)]
pub(crate) fn take_next(window: &mut Window) -> Option<NextLook> {
    window.retained_state.next_look.take()
}

/// The same for an element that isn't painted after all.
pub(crate) fn forget_next(window: &mut Window) {
    window.retained_state.next_look = None;
    window.retained_state.other_text = None;
}

/// Paints an element, and notes what is different about all of it in its looks.
pub(crate) fn paint_all(window: &mut Window, paint: impl FnOnce(&mut Window)) {
    if let Some((from, to)) = window.retained_state.other_text.take() {
        return paint_in_color(from, to, window, paint);
    }
    let around = window
        .retained_state
        .next_look
        .as_mut()
        .map(|next| (mem::take(&mut next.around), next.lit_by.clone()));
    match around {
        Some((changes, lit_by)) if !changes.is_empty() => {
            within(Look { lit_by, changes }, window, paint);
        }
        _ => paint(window),
    }
}

/// Paints an element that can't get another look later. What is written in it was laid out in the color that it has at rest.
#[cold]
fn paint_in_color(from: Hsla, to: Hsla, window: &mut Window, paint: impl FnOnce(&mut Window)) {
    let start = window.next_frame.scene.len();
    paint(window);
    let change = Change::Text {
        from,
        instead: smallvec::smallvec![(Reason::Active, to)],
    };
    let start = start.min(window.next_frame.scene.len());
    for operation in &mut window.next_frame.scene.paint_operations[start..] {
        if let PaintOperation::Primitive(primitive) = operation
            && change.is_for(primitive)
        {
            change.apply(primitive, &[1.; REASONS.len()]);
        }
    }
    window.next_frame.looks.has_stand_ins = true;
}

/// Notes a look for everything that is painted in between.
fn within(look: Look, window: &mut Window, paint: impl FnOnce(&mut Window)) {
    let begins = LookMark {
        at: window.next_frame.scene.len(),
        begins: Some(Rc::new(look)),
    };
    window.next_frame.looks.marks.push(begins);
    paint(window);
    let at = window.next_frame.scene.len();
    window
        .next_frame
        .looks
        .marks
        .push(LookMark { at, begins: None });
}

impl NextLook {
    fn within(&self, change: Change, window: &mut Window, paint: impl FnOnce(&mut Window)) {
        let look = Look {
            lit_by: self.lit_by.clone(),
            changes: SmallVec::from_buf([change]),
        };
        within(look, window, paint);
    }

    /// Paints the shadows of the element, and those of its looks. Returns whether there are any.
    pub(crate) fn paint_shadows(
        &self,
        style: &Style,
        window: &mut Window,
        paint: impl Fn(&[BoxShadow], &mut Window),
    ) -> bool {
        if self.shadows.is_empty() {
            return false;
        }
        let reasons = |from: usize| {
            self.shadows[from..]
                .iter()
                .map(|(reason, _)| *reason)
                .collect()
        };
        let at_rest = Change::Shadow {
            of: None,
            others: reasons(0),
        };
        self.within(at_rest, window, |window| paint(&style.box_shadow, window));
        for (index, (reason, shadows)) in self.shadows.iter().enumerate() {
            let change = Change::Shadow {
                of: Some(*reason),
                others: reasons(index + 1),
            };
            self.within(change, window, |window| paint(shadows, window));
        }
        true
    }

    /// Paints the background of the element if some look has another one, and returns whether.
    pub(crate) fn paint_background(
        &self,
        style: &Style,
        bounds: Bounds<Pixels>,
        corners: Corners<Pixels>,
        window: &mut Window,
    ) -> bool {
        if self.backgrounds.is_empty() {
            return false;
        }
        let color_of =
            |fill: &Option<Fill>| fill.as_ref().and_then(Fill::color).unwrap_or_default();
        let quad_of = |color: Background| {
            quad(
                bounds,
                corners,
                color,
                Edges::default(),
                no_border(&color),
                style.border_style,
            )
        };
        let opacity = window.element_opacity();
        let at_rest = color_of(&style.background);
        let colors = self
            .backgrounds
            .iter()
            .map(|(reason, fill)| (*reason, color_of(fill)));
        let colors: Instead<Background> = colors.collect();
        let stand_in = colors
            .iter()
            .map(|(_, color)| *color)
            .find(|color| !color.is_transparent());
        let instead = colors
            .iter()
            .map(|(reason, color)| (*reason, color.opacity(opacity)));
        let change = Change::Background(instead.collect());
        self.paint_quad(
            quad_of(at_rest),
            stand_in.map(quad_of),
            false,
            change,
            window,
        );
        true
    }

    /// The same for its border.
    pub(crate) fn paint_border(
        &self,
        style: &Style,
        bounds: Bounds<Pixels>,
        corners: Corners<Pixels>,
        window: &mut Window,
    ) -> bool {
        if self.borders.is_empty() {
            return false;
        }
        if !style.border_widths.any(|length| !length.is_zero()) {
            return true;
        }
        let widths = style.border_widths.to_pixels(window.rem_size());
        let quad_of = |color: Hsla| {
            quad(
                bounds,
                corners,
                Hsla { a: 0., ..color },
                widths,
                color,
                style.border_style,
            )
        };
        let opacity = window.element_opacity();
        let at_rest = style.border_color.unwrap_or_default();
        let colors = self
            .borders
            .iter()
            .map(|(reason, color)| (*reason, color.unwrap_or_default()));
        let colors: Instead<Hsla> = colors.collect();
        let stand_in = colors
            .iter()
            .map(|(_, color)| *color)
            .find(|color| !color.is_transparent());
        let instead = colors
            .iter()
            .map(|(reason, color)| (*reason, color.opacity(opacity)));
        let change = Change::Border(instead.collect());
        self.paint_quad(
            quad_of(at_rest),
            stand_in.map(quad_of),
            true,
            change,
            window,
        );
        true
    }

    /// Paints a quad that has other colors in some look. One that nobody can see isn't painted at all, so then the one of a
    /// look takes its place, and gets its colors.
    fn paint_quad(
        &self,
        at_rest: PaintQuad,
        stand_in: Option<PaintQuad>,
        is_border: bool,
        change: Change,
        window: &mut Window,
    ) {
        let opacity = window.element_opacity();
        let is_seen = match is_border {
            true => !at_rest.border_color.is_transparent(),
            false => !at_rest.background.is_transparent(),
        };
        if is_seen {
            return self.within(change, window, |window| window.paint_quad(at_rest));
        }
        let Some(stand_in) = stand_in else { return };
        let start = window.next_frame.scene.len();
        self.within(change, window, |window| window.paint_quad(stand_in));
        let colors = (
            at_rest.background.opacity(opacity),
            at_rest.border_color.opacity(opacity),
        );
        for operation in &mut window.next_frame.scene.paint_operations[start..] {
            if let PaintOperation::Primitive(Primitive::Quad(piece)) = operation {
                match is_border {
                    true => color_border(piece, colors.1),
                    false => (piece.background, piece.border_color) = colors,
                }
            }
        }
        window.next_frame.looks.has_stand_ins = true;
    }
}

/// Takes the looks over that last frame has in `range`, right before what was painted there is copied.
pub(crate) fn reuse(window: &mut Window, range: &Range<crate::window::PaintIndex>) {
    let marks = range.start.fast.look_marks..range.end.fast.look_marks;
    copy_marks(window, marks, range.start.scene_index);
}

/// The same for the last picture of something that isn't there any more, see [`crate::fast::pose`]. The pointer means
/// nothing to it, so it stays as it was.
pub(super) fn keep_as_they_are(window: &mut Window, marks: Range<usize>, from: usize) {
    let looks = window.rendered_frame.looks.marks[marks.clone()].iter();
    for look in looks.filter_map(|mark| mark.begins.as_ref()) {
        look.lit_by.is_kept.set(true);
    }
    copy_marks(window, marks, from);
}

/// Copies marks from last frame for what was painted there `from` this operation on.
fn copy_marks(window: &mut Window, marks: Range<usize>, from: usize) {
    if marks.is_empty() {
        return;
    }
    let to = window.next_frame.scene.len();
    let marks = window.rendered_frame.looks.marks[marks].iter();
    let moved = marks.map(|mark| LookMark {
        at: mark.at - from + to,
        begins: mark.begins.clone(),
    });
    window.next_frame.looks.marks.extend(moved);
}

/// Puts back what was painted in the last frame, before anything of it is used for the next one.
pub(crate) fn restore(window: &mut Window) {
    let frame = &mut window.rendered_frame;
    for (index, painted) in frame.looks.painted.drain(..) {
        frame.scene.paint_operations[index] = painted;
    }
}

/// Which kinds of what was painted have to be collected again for the renderer.
#[derive(Clone, Copy, Default)]
struct Kinds {
    shadows: bool,
    quads: bool,
    glyphs: bool,
    rest: bool,
}

/// Gives everything that was painted in this frame the look it has right now, before the frame is finished.
pub(crate) fn present(window: &mut Window) {
    let marks = mem::take(&mut window.next_frame.looks.marks);
    let stand_ins = mem::take(&mut window.next_frame.looks.has_stand_ins);
    let mut kinds = Kinds {
        quads: stand_ins,
        glyphs: stand_ins,
        ..Kinds::default()
    };

    let mut open = Vec::new();
    let mut spans = Vec::<(Range<usize>, &Look, Lights)>::new();
    for mark in &marks {
        match &mark.begins {
            Some(look) => {
                open.push(spans.len());
                spans.push((mark.at..mark.at, look, look.lit_by.lights(window)));
            }
            None => {
                let begun = open.pop().expect("looks lie inside each other");
                spans[begun].0.end = mark.at;
            }
        }
    }
    debug_assert!(open.is_empty(), "looks lie inside each other");
    // What lies around something else comes first, and gives way to what is inside.
    spans.retain(|(range, look, lights)| {
        !range.is_empty() && look.changes.iter().any(|change| change.is_seen(lights))
    });
    spans.sort_by_key(|(range, ..)| (range.start, Reverse(range.end)));

    let operations = &mut window.next_frame.scene.paint_operations;
    let mut painted = FxHashMap::<usize, PaintOperation>::default();
    // Colors first, because opacity makes less of whatever is there.
    for is_opacity in [false, true] {
        for (range, look, lights) in &spans {
            for change in look.changes.iter().filter(|change| change.is_seen(lights)) {
                if change.is_opacity() != is_opacity {
                    continue;
                }
                for index in range.clone() {
                    let PaintOperation::Primitive(primitive) = &mut operations[index] else {
                        continue;
                    };
                    if !change.is_for(primitive) {
                        continue;
                    }
                    painted
                        .entry(index)
                        .or_insert_with(|| PaintOperation::Primitive(primitive.clone()));
                    change.apply(primitive, lights);
                    kinds.note(primitive);
                }
            }
        }
    }
    drop(spans);
    let has_poses = crate::fast::pose::apply(window, |index, operation| {
        painted.entry(index).or_insert_with(|| operation.clone());
    });
    let scene = &mut window.next_frame.scene;
    // What the platform shows in a window of its own is only drawn again there if this frame painted it.
    if !painted.is_empty() || window.rendered_frame.looks.has_changed {
        scene.fast_popups.reused.clear();
    }
    window.next_frame.looks.has_changed = !painted.is_empty();
    window.next_frame.looks.painted = painted.into_iter().collect();
    window.next_frame.looks.marks = marks;
    if has_poses {
        // Something may lie above other things now, so everything gets its place in the drawing order again.
        scene.fast_rounded_clip.has_moved = true;
    } else {
        kinds.collect_again(scene);
    }
}

impl Change {
    fn is_opacity(&self) -> bool {
        matches!(self, Self::Opacity { .. } | Self::Shadow { .. })
    }

    /// Whether anything looks different from what was painted.
    fn is_seen(&self, lights: &Lights) -> bool {
        let is_on = |reason: &Reason| lights[*reason as usize] > 0.;
        match self {
            Self::Background(instead) => instead.iter().any(|(reason, _)| is_on(reason)),
            Self::Border(instead) => instead.iter().any(|(reason, _)| is_on(reason)),
            Self::Text { instead, .. } => instead.iter().any(|(reason, _)| is_on(reason)),
            Self::Opacity { .. } | Self::Shadow { .. } => self.share(lights) != 1.,
        }
    }

    /// How much is left of what was painted.
    fn share(&self, lights: &Lights) -> f32 {
        match self {
            Self::Opacity {
                painted,
                rests_at,
                instead,
            } if *painted > 0. => {
                let mix = |now: f32, (reason, to): &(Reason, f32)| {
                    now + (to - now) * lights[*reason as usize]
                };
                instead.iter().fold(*rests_at, mix) / painted
            }
            Self::Shadow { of, others } => {
                let own = of.map_or(1., |reason| lights[reason as usize]);
                others
                    .iter()
                    .fold(own, |left, reason| left * (1. - lights[*reason as usize]))
            }
            _ => 1.,
        }
    }

    fn is_for(&self, primitive: &Primitive) -> bool {
        match self {
            Self::Background(_) | Self::Border(_) => matches!(primitive, Primitive::Quad(_)),
            Self::Text { from, .. } => color_of_text(primitive).is_some_and(|color| {
                (color.h, color.s, color.l) == (from.h, from.s, from.l) && from.a > 0.
            }),
            Self::Opacity { .. } => {
                !matches!(primitive, Primitive::Surface(_) | Primitive::NativeView(_))
            }
            Self::Shadow { .. } => matches!(primitive, Primitive::Shadow(_)),
        }
    }

    fn apply(&self, primitive: &mut Primitive, lights: &Lights) {
        match (self, primitive) {
            (Self::Background(instead), Primitive::Quad(piece)) => {
                for (reason, color) in instead {
                    piece.background = between(piece.background, *color, lights[*reason as usize]);
                }
                piece.border_color = no_border(&piece.background);
            }
            (Self::Border(instead), Primitive::Quad(piece)) => {
                let color = instead
                    .iter()
                    .fold(piece.border_color, |now, (reason, color)| {
                        blend(now, *color, lights[*reason as usize])
                    });
                color_border(piece, color);
            }
            (Self::Text { from, instead }, primitive) => {
                // Each of them is as clear as the text was painted.
                let Some(before) = color_of_text(primitive) else {
                    return;
                };
                let share = before.a / from.a;
                let mut now = before;
                for (reason, color) in instead {
                    now = blend(now, color.opacity(share), lights[*reason as usize]);
                }
                set_color_of_text(primitive, now);
            }
            (Self::Opacity { .. } | Self::Shadow { .. }, primitive) => {
                fade(primitive, self.share(lights));
            }
            _ => {}
        }
    }
}

fn color_of_text(primitive: &Primitive) -> Option<Hsla> {
    match primitive {
        Primitive::MonochromeSprite(sprite) => Some(sprite.color),
        Primitive::SubpixelSprite(sprite) => Some(sprite.color),
        Primitive::Underline(line) => Some(line.color),
        _ => None,
    }
}

fn set_color_of_text(primitive: &mut Primitive, color: Hsla) {
    match primitive {
        Primitive::MonochromeSprite(sprite) => sprite.color = color,
        Primitive::SubpixelSprite(sprite) => sprite.color = color,
        Primitive::Underline(line) => line.color = color,
        _ => {}
    }
}

/// Leaves a share of something, down to nothing.
pub(super) fn fade(primitive: &mut Primitive, share: f32) {
    if share == 1. {
        return;
    }
    match primitive {
        Primitive::Shadow(shadow) => shadow.color.a *= share,
        Primitive::Quad(quad) => {
            quad.background = quad.background.opacity(share);
            quad.border_color.a *= share;
        }
        Primitive::Path(path) => path.paint.color = path.paint.color.opacity(share),
        Primitive::Underline(line) => line.color.a *= share,
        Primitive::MonochromeSprite(sprite) => sprite.color.a *= share,
        Primitive::SubpixelSprite(sprite) => sprite.color.a *= share,
        Primitive::PolychromeSprite(sprite) => sprite.opacity *= share,
        Primitive::Surface(_) | Primitive::NativeView(_) => {}
    }
}

/// The color of the border around a background that has none, as in `Style::paint`.
fn no_border(background: &Background) -> Hsla {
    let color = match background.tag {
        BackgroundTag::Solid | BackgroundTag::PatternSlash | BackgroundTag::Checkerboard => {
            background.solid
        }
        BackgroundTag::LinearGradient => background.colors[0].color,
    };
    Hsla { a: 0., ..color }
}

/// Gives one of the pieces of a border its color. Those around square corners are plain rectangles.
fn color_border(piece: &mut Quad, color: Hsla) {
    let is_plain = piece.border_widths == Edges::default();
    piece.border_color = color;
    piece.background = if is_plain {
        color
    } else {
        Hsla { a: 0., ..color }
    }
    .into();
}

/// What is `light` of the way from one background to the other.
fn between(from: Background, to: Background, light: f32) -> Background {
    let is_solid = |background: &Background| background.tag == BackgroundTag::Solid;
    if light <= 0. {
        from
    } else if light >= 1. {
        to
    } else if is_solid(&from) && is_solid(&to) {
        blend(from.solid, to.solid, light).into()
    } else if from.is_transparent() {
        to.opacity(light)
    } else if to.is_transparent() {
        from.opacity(1. - light)
    } else if light < 0.5 {
        from
    } else {
        to
    }
}

/// Between two colors. The more see-through one is, the less it counts.
fn blend(from: Hsla, to: Hsla, share: f32) -> Hsla {
    if share <= 0. {
        return from;
    }
    if share >= 1. {
        return to;
    }
    let (from, to) = (Rgba::from(from), Rgba::from(to));
    let a = from.a + (to.a - from.a) * share;
    if a <= 0. {
        return Hsla::default();
    }
    let mix = |x: f32, y: f32| (x * from.a * (1. - share) + y * to.a * share) / a;
    let (r, g, b) = (mix(from.r, to.r), mix(from.g, to.g), mix(from.b, to.b));
    Rgba { r, g, b, a }.into()
}

impl Kinds {
    fn note(&mut self, primitive: &Primitive) {
        match primitive {
            Primitive::Shadow(_) => self.shadows = true,
            Primitive::Quad(_) => self.quads = true,
            Primitive::MonochromeSprite(_) | Primitive::SubpixelSprite(_) => self.glyphs = true,
            _ => self.rest = true,
        }
    }

    /// The renderer goes by lists of each kind, which were filled while the frame was painted. What nobody can see is left out.
    fn collect_again(self, scene: &mut Scene) {
        if !(self.shadows || self.quads || self.glyphs || self.rest) {
            return;
        }
        if self.shadows {
            scene.shadows.clear();
        }
        if self.quads {
            scene.quads.clear();
        }
        if self.glyphs {
            scene.monochrome_sprites.clear();
            scene.subpixel_sprites.clear();
        }
        if self.rest {
            scene.paths.clear();
            scene.underlines.clear();
            scene.polychrome_sprites.clear();
        }
        for operation in &scene.paint_operations {
            let PaintOperation::Primitive(primitive) = operation else {
                continue;
            };
            match primitive {
                Primitive::Shadow(shadow) if self.shadows && shadow.color.a > 0. => {
                    scene.shadows.push(shadow.clone());
                }
                Primitive::Quad(quad) if self.quads && !is_invisible(quad) => {
                    scene.quads.push(*quad)
                }
                Primitive::MonochromeSprite(sprite) if self.glyphs && sprite.color.a > 0. => {
                    scene.monochrome_sprites.push(*sprite);
                }
                Primitive::SubpixelSprite(sprite) if self.glyphs && sprite.color.a > 0. => {
                    scene.subpixel_sprites.push(*sprite);
                }
                Primitive::Path(path) if self.rest => scene.paths.push(path.clone()),
                Primitive::Underline(line) if self.rest && line.color.a > 0. => {
                    scene.underlines.push(line.clone());
                }
                Primitive::PolychromeSprite(sprite) if self.rest && sprite.opacity > 0. => {
                    scene.polychrome_sprites.push(*sprite);
                }
                _ => {}
            }
        }
    }
}

/// Asks for a frame if the pointer did something that gives an element another look.
pub(crate) fn follow_pointer(window: &mut Window) {
    let mut looks = window
        .rendered_frame
        .looks
        .marks
        .iter()
        .filter_map(|mark| mark.begins.as_ref());
    let has_other = |look: &Rc<Look>| {
        if look.lit_by.is_kept.get() {
            return false;
        }
        let lights = look.lit_by.lights.borrow();
        REASONS
            .into_iter()
            .any(|reason| lights[reason as usize].is_on != look.lit_by.is_on(reason, window))
    };
    if looks.any(has_other) || crate::fast::pose::follows_pointer(window) {
        crate::fast::retained::draw_next_frame(window);
    }
}
