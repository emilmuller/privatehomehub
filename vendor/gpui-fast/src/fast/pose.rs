// Added for Private Home Hub.
//! Where, how large and how clearly an element is shown, and how it gets from one to the other ([`posed`]).
//!
//! An animation builds and lays out its view for every picture. That is a lot of work for something that only grows, moves
//! or fades as a whole, such as a popover that comes out of a button. So the element is laid out and painted once, where it
//! belongs. What was painted is then changed on its way to the screen ([`apply`]), as the looks of
//! [`crate::fast::hover_look`] are, and no view is built until it is there. It can be used from the first moment, because
//! what the pointer hits goes by the layout.
//!
//! Something that is taken away has nothing left that could paint it. Its last picture is painted again until it is gone
//! ([`find_leaving`]). Nothing of it can be clicked any more, so whoever closes something never waits.

use crate::{
    AnyElement, App, Bounds, ContentMask, Corners, Edges, Element, ElementId, Glide,
    GlobalElementId, HitboxBehavior, HitboxId, InspectorElementId, IntoElement, LayoutId,
    MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, ScaledPixels, Scene, SpringState,
    TransformationMatrix, Window,
    fast::{
        hover_look::{HEAD_START, along},
        rounded_clip::ClipOperation,
    },
    point, px,
    scene::{PaintOperation, Primitive},
    window::PaintIndex,
};
use gpui_scheduler::Instant;
use gpui_util::collections::FxHashSet;
use std::{
    any::TypeId,
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
};

/// How something is shown, compared to how it was laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// How large it is.
    pub scale: f32,
    /// How far it is from its place.
    pub moved: Point<Pixels>,
    /// How much of it can be seen, from 0 to 1.
    pub opacity: f32,
}

impl Default for Pose {
    fn default() -> Self {
        Self::REST
    }
}

impl Pose {
    /// Where it was laid out.
    pub const REST: Self = Self {
        scale: 1.,
        moved: Point {
            x: Pixels::ZERO,
            y: Pixels::ZERO,
        },
        opacity: 1.,
    };

    /// Nothing of it can be seen.
    pub const AWAY: Self = Self {
        opacity: 0.,
        ..Self::REST
    };

    /// The same this many times as large.
    pub const fn scaled(self, scale: f32) -> Self {
        Self { scale, ..self }
    }

    /// The same somewhere else.
    pub const fn moved(self, x: Pixels, y: Pixels) -> Self {
        Self {
            moved: Point { x, y },
            ..self
        }
    }

    /// The same, but one sees this much of it.
    pub const fn faded(self, opacity: f32) -> Self {
        Self { opacity, ..self }
    }

    /// What is laid out in there is shown in these bounds.
    fn before(self, shown: Bounds<Pixels>, around: Point<Pixels>) -> Bounds<Pixels> {
        // Hardly anything is left of what is smaller.
        let scale = self.scale.max(0.05);
        Bounds {
            origin: around + (shown.origin - self.moved - around) / scale,
            size: shown.size.map(|length| length / scale),
        }
    }

    fn parts(self) -> [f32; 4] {
        [self.scale, self.moved.x.0, self.moved.y.0, self.opacity]
    }

    fn of([scale, x, y, opacity]: [f32; 4]) -> Self {
        Self {
            scale: scale.max(0.),
            moved: point(px(x), px(y)),
            opacity: opacity.clamp(0., 1.),
        }
    }
}

/// How close each part of a pose has to be to count as there.
const CLOSE: [f32; 4] = [0.0005, 0.05, 0.05, 0.002];

/// The point that stays where it is when something grows.
#[derive(Clone, Copy, Debug)]
enum Around {
    /// As a share of its own size.
    Share(Point<f32>),
    /// The one of these bounds that is closest to it, such as where its arrow touches a button.
    Near(Bounds<Pixels>),
}

/// Shows `child` in a pose that can change from one frame to the next, and has it glide there. `id` says which one it is
/// from frame to frame.
///
/// ```ignore
/// posed("menu", menu).goes(Pose::AWAY, Glide::Curve(Duration::from_millis(250), [0.25, 0.1, 0.25, 1.]))
/// ```
pub fn posed(id: impl Into<ElementId>, child: impl IntoElement) -> Posed {
    Posed {
        id: id.into(),
        child: child.into_any_element(),
        at: (Pose::REST, Glide::AtOnce),
        starts: None,
        comes: None,
        goes: None,
        around: Around::Share(point(0.5, 0.5)),
        swells: None,
        comes_into_view: false,
    }
}

/// See [`posed`].
pub struct Posed {
    id: ElementId,
    child: AnyElement,
    at: (Pose, Glide),
    starts: Option<Pose>,
    comes: Option<(Pose, Glide)>,
    goes: Option<Goes>,
    around: Around,
    swells: Option<(Pixels, Glide)>,
    comes_into_view: bool,
}

/// What an element does when it is taken away.
#[derive(Clone)]
struct Goes {
    to: Pose,
    glide: Glide,
    when: When,
}

/// When an element goes in its own way. It is gone at once otherwise.
#[derive(Clone)]
enum When {
    Always,
    /// Only while the element around it is there.
    IsPart,
    Allowed(MayLeave),
}

/// Belongs to a page that knows why something isn't on it any more. What was deleted leaves in its own way, but what was
/// scrolled out of view, or was on the page before, doesn't.
#[derive(Clone, Default)]
pub struct MayLeave(Rc<Cell<u64>>);

impl MayLeave {
    /// Whether what isn't there in this frame any more may leave in its own way. Say it in each frame in which it's true,
    /// so nothing does once the page itself is gone.
    pub fn set(&self, may_leave: bool, window: &Window) {
        self.0.set(if may_leave {
            window.next_frame.poses.number
        } else {
            0
        });
    }
}

impl Posed {
    /// The pose it has now, and how it gets there from the one before.
    pub fn at(mut self, pose: Pose, glide: Glide) -> Self {
        self.at = (pose, glide);
        self
    }

    /// Is in this pose now, whatever it was before, and goes on from there. For something that is laid out in another
    /// place from one frame to the next and has to be seen going there. Only say it in the frame in which it begins.
    pub fn starts(mut self, from: Pose) -> Self {
        self.starts = Some(from);
        self
    }

    /// The pose it comes from when it is new, and how. Without this it is there at once.
    pub fn comes(mut self, from: Pose, glide: Glide) -> Self {
        self.comes = Some((from, glide));
        self
    }

    /// The pose it goes to when it is taken away, and how. Without this it is gone at once. So it is when it lies in
    /// another posed element that is taken away with it, such as a page.
    pub fn goes(mut self, to: Pose, glide: Glide) -> Self {
        self.goes = Some(Goes {
            to,
            glide,
            when: When::Always,
        });
        self
    }

    /// The same for a part of something, such as a line of a list. When the element around it, which has to keep
    /// something from frame to frame, is taken away as well, it is gone at once.
    pub fn goes_from_within(mut self, to: Pose, glide: Glide) -> Self {
        self.goes = Some(Goes {
            to,
            glide,
            when: When::IsPart,
        });
        self
    }

    /// The same, but the page decides in the frame in which it is taken away.
    pub fn goes_if(mut self, allowed: &MayLeave, to: Pose, glide: Glide) -> Self {
        self.goes = Some(Goes {
            to,
            glide,
            when: When::Allowed(allowed.clone()),
        });
        self
    }

    /// Grows and shrinks around this point, as a share of its size. Without this that is its middle.
    pub fn around(mut self, share: Point<f32>) -> Self {
        self.around = Around::Share(share);
        self
    }

    /// Grows out of something in the window, such as the button that opens it, and shrinks back into it. The point of that
    /// which is closest stays where it is, so an arrow stays at its button.
    pub fn out_of(mut self, bounds: Bounds<Pixels>) -> Self {
        self.around = Around::Near(bounds);
        self
    }

    /// Gets this much wider while somebody holds the left mouse button on it, and higher by the same share.
    pub fn swells_when_pressed(mut self, by: Pixels, glide: Glide) -> Self {
        self.swells = Some((by, glide));
        self
    }

    /// While it moves, it is also painted where it would be cut off in its place, such as at the edge of a list. For
    /// something that comes from far away or changes its size a lot, so that more of it is in view on the way.
    pub fn comes_into_view(mut self) -> Self {
        self.comes_into_view = true;
        self
    }

    /// What has to be painted of it now, if that is more than what is in view where it was laid out.
    fn paints(
        &self,
        going: &Going,
        bounds: Bounds<Pixels>,
        window: &Window,
    ) -> Option<ContentMask<Pixels>> {
        let clip = window.content_mask().bounds;
        if !self.comes_into_view || !going.moves || bounds.is_contained_within(&clip) {
            return None;
        }
        let around = self.around.point(bounds);
        let now = Pose::of(going.now.map(|part| part.position));
        let bounds = clip
            .union(&now.before(clip, around))
            .union(&going.to.before(clip, around));
        Some(ContentMask { bounds })
    }
}

impl Around {
    fn point(self, bounds: Bounds<Pixels>) -> Point<Pixels> {
        match self {
            Self::Share(share) => {
                bounds.origin + point(bounds.size.width * share.x, bounds.size.height * share.y)
            }
            Self::Near(other) => {
                let within = |at: Point<Pixels>, bounds: Bounds<Pixels>| {
                    point(
                        at.x.clamp(bounds.left(), bounds.right()),
                        at.y.clamp(bounds.top(), bounds.bottom()),
                    )
                };
                within(within(other.center(), bounds), other)
            }
        }
    }
}

/// The pose of an element right now, and where it is on its way to. The element keeps it from frame to frame.
#[derive(Debug)]
struct Going {
    now: [SpringState; 4],
    from: [f32; 4],
    to: Pose,
    glide: Glide,
    moves: bool,
    /// When it began to move, and where in time `now` is. Nothing before its first picture.
    began: Option<(Instant, Instant)>,
    is_leaving: bool,
    /// Whether somebody holds the left mouse button that went down on it, and whether it shows that.
    is_down: Rc<Cell<bool>>,
    is_pressed: bool,
}

impl Going {
    fn new(pose: Pose) -> Self {
        Self {
            now: still(pose),
            from: pose.parts(),
            to: pose,
            glide: Glide::AtOnce,
            moves: false,
            began: None,
            is_leaving: false,
            is_down: Rc::default(),
            is_pressed: false,
        }
    }

    fn send(&mut self, to: Pose, glide: Glide) {
        if self.to == to {
            return;
        }
        // Only a spring has a speed that something else can go on with.
        let keeps_speed = matches!((self.glide, glide), (Glide::Spring(_), Glide::Spring(_)));
        if !keeps_speed {
            self.now.iter_mut().for_each(|part| part.velocity = 0.);
        }
        let last = self.began.map(|(_, last)| last).filter(|_| self.moves);
        (self.from, self.to, self.glide) = (self.now.map(|part| part.position), to, glide);
        self.moves = true;
        self.began = last.map(|last| (last, last));
    }

    /// Goes on to where it is at `now`. With no time, it is there at once.
    fn step(&mut self, now: Option<Instant>) -> Pose {
        if !self.moves {
            return self.to;
        }
        let Some(now) = now.filter(|_| self.glide != Glide::AtOnce) else {
            return self.rest();
        };
        let (began, last) = *self
            .began
            .get_or_insert((now - HEAD_START, now - HEAD_START));
        let to = self.to.parts();
        let is_there = match self.glide {
            Glide::AtOnce => true,
            Glide::Curve(takes, curve) => {
                let gone = now.saturating_duration_since(began).as_secs_f32() / takes.as_secs_f32();
                let share = along(curve, gone);
                for (index, part) in self.now.iter_mut().enumerate() {
                    part.position = self.from[index] + (to[index] - self.from[index]) * share;
                }
                gone >= 1.
            }
            Glide::Spring(spring) => {
                let since = now.saturating_duration_since(last).as_secs_f32();
                let mut is_there = true;
                for (index, part) in self.now.iter_mut().enumerate() {
                    *part = spring.step(*part, to[index], since);
                    is_there &= spring.is_settled(*part, to[index], CLOSE[index]);
                }
                is_there
            }
        };
        if is_there {
            return self.rest();
        }
        self.began = Some((began, now));
        Pose::of(self.now.map(|part| part.position))
    }

    fn rest(&mut self) -> Pose {
        self.now = still(self.to);
        (self.moves, self.began) = (false, None);
        self.to
    }
}

fn still(pose: Pose) -> [SpringState; 4] {
    pose.parts().map(|position| SpringState {
        position,
        velocity: 0.,
    })
}

type Kept = Rc<RefCell<Going>>;

/// What a posed element knows about itself between its layout and its paint.
pub struct Placed {
    kept: Kept,
    hitbox: Option<HitboxId>,
    /// If more of it is painted than what is in view.
    paints: Option<ContentMask<Pixels>>,
}

/// How an element answers to a press.
struct Swells {
    by: Pixels,
    glide: Glide,
    hitbox: HitboxId,
    is_down: Rc<Cell<bool>>,
}

impl Swells {
    fn is_pressed(&self, window: &Window) -> bool {
        self.is_down.get() && self.hitbox.hovered_now(window)
    }
}

impl Element for Posed {
    type RequestLayoutState = ();
    type PrepaintState = Placed;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Placed {
        let id = id.expect("it has an id");
        let kept = window.with_element_state(id, |kept: Option<Kept>, _| {
            let kept = match (kept, self.comes) {
                (Some(kept), _) => {
                    let mut going = kept.borrow_mut();
                    // Something that comes back before it is gone turns around.
                    let glide = match self.comes.filter(|_| going.is_leaving) {
                        Some((_, comes)) => comes,
                        None => self.at.1,
                    };
                    going.is_leaving = false;
                    // What is held keeps its size until the frame finds out that it isn't any more.
                    if !going.is_pressed {
                        going.send(self.at.0, glide);
                    }
                    drop(going);
                    kept
                }
                (None, Some((from, glide))) => {
                    let mut going = Going::new(from);
                    going.send(self.at.0, glide);
                    Rc::new(RefCell::new(going))
                }
                (None, None) => Rc::new(RefCell::new(Going::new(self.at.0))),
            };
            if let Some(from) = self.starts {
                let mut going = kept.borrow_mut();
                let is_down = going.is_down.clone();
                *going = Going {
                    is_down,
                    ..Going::new(from)
                };
                going.send(self.at.0, self.at.1);
            }
            (kept.clone(), kept)
        });
        let hitbox = self
            .swells
            .map(|_| window.insert_hitbox(bounds, HitboxBehavior::Normal).id);
        let paints = self.paints(&kept.borrow(), bounds, window);
        let mut prepaint = |window: &mut Window| {
            self.child.prepaint(window, cx);
        };
        match paints {
            Some(paints) => paint_all_in(paints, window, prepaint),
            None => prepaint(window),
        }
        Placed {
            kept,
            hitbox,
            paints,
        }
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        Placed {
            kept,
            hitbox,
            paints,
        }: &mut Placed,
        window: &mut Window,
        cx: &mut App,
    ) {
        let swells = self.swells.zip(*hitbox).map(|((by, glide), hitbox)| {
            let is_down = kept.borrow().is_down.clone();
            follow_press(hitbox, &is_down, window);
            Swells {
                by,
                glide,
                hitbox,
                is_down,
            }
        });
        let span = Rc::new(Span {
            id: id.expect("it has an id").clone(),
            going: kept.clone(),
            goes: self.goes.take(),
            around: self.around.point(bounds),
            at: self.at,
            width: bounds.size.width,
            swells,
            clip: window.content_mask(),
            is_cut_later: paints.is_some(),
            scale_factor: window.scale_factor(),
        });
        let mut paint = |window: &mut Window| match *paints {
            Some(paints) => paint_all_in(paints, window, |window| self.child.paint(window, cx)),
            None => self.child.paint(window, cx),
        };
        if crate::fast::layers::paint::inside_layer(window) {
            let begins = window.next_frame.scene.len();
            paint(window);
            span.show_in_layer(begins, window);
            return;
        }
        push_mark(window, Some(span));
        paint(window);
        push_mark(window, None);
    }
}

/// Paints more than what is in view. Only what is in view can be hit, as before.
fn paint_all_in(paints: ContentMask<Pixels>, window: &mut Window, paint: impl FnOnce(&mut Window)) {
    let in_view = window.content_mask().bounds;
    let around = window.next_frame.poses.can_be_hit;
    let can_be_hit = around.map_or(in_view, |around| around.intersect(&in_view));
    window.next_frame.poses.can_be_hit = Some(can_be_hit);
    window.content_mask_stack.push(paints);
    paint(window);
    window.content_mask_stack.pop();
    window.next_frame.poses.can_be_hit = around;
}

/// The part of `mask` in which something can be hit.
pub(crate) fn can_be_hit(mask: ContentMask<Pixels>, window: &Window) -> ContentMask<Pixels> {
    match window.next_frame.poses.can_be_hit {
        Some(bounds) => mask.intersect(&ContentMask { bounds }),
        None => mask,
    }
}

/// Notes whether the left mouse button went down on an element and is still held.
fn follow_press(hitbox: HitboxId, is_down: &Rc<Cell<bool>>, window: &mut Window) {
    let (pressed, let_go) = (is_down.clone(), is_down.clone());
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, _| {
        if phase.capture() && event.button == MouseButton::Left && hitbox.hovered_now(window) {
            pressed.set(true);
            crate::fast::retained::draw_next_frame(window);
        }
    });
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, _| {
        if phase.capture() && event.button == MouseButton::Left && let_go.replace(false) {
            crate::fast::retained::draw_next_frame(window);
        }
    });
}

/// Whether the pointer came to something that somebody holds, or left it.
pub(crate) fn follows_pointer(window: &Window) -> bool {
    let marks = window.rendered_frame.poses.marks.iter();
    marks.filter_map(|mark| mark.begins.as_ref()).any(|span| {
        let swells = span.swells.as_ref();
        swells.is_some_and(|swells| {
            swells.is_down.get() && swells.is_pressed(window) != span.going.borrow().is_pressed
        })
    })
}

/// Everything that a posed element painted.
struct Span {
    id: GlobalElementId,
    going: Kept,
    goes: Option<Goes>,
    around: Point<Pixels>,
    at: (Pose, Glide),
    width: Pixels,
    swells: Option<Swells>,
    /// What it is cut to however large it is.
    clip: ContentMask<Pixels>,
    /// More of it was painted, so it also has to be cut to that where it was laid out.
    is_cut_later: bool,
    scale_factor: f32,
}

impl Span {
    /// Has the element get larger when somebody presses it, and smaller when they let go.
    fn answer_press(&self, window: &Window) {
        let Some(swells) = &self.swells else { return };
        let is_pressed = swells.is_pressed(window);
        let going = &mut *self.going.borrow_mut();
        if going.is_leaving || going.is_pressed == is_pressed {
            return;
        }
        going.is_pressed = is_pressed;
        let (at, _) = self.at;
        let share = if is_pressed && self.width > px(0.) {
            1. + swells.by / self.width
        } else {
            1.
        };
        going.send(at.scaled(at.scale * share), swells.glide);
    }

    /// Whether what was painted looks different in this pose.
    fn changes(&self, pose: Pose) -> bool {
        pose != Pose::REST || self.is_cut_later
    }

    /// Shows what was painted since `begins` in its pose. A scroll layer keeps what is painted into it and is moved as a
    /// whole, so there is nothing of it in the frame that could get its pose at the end. What still moves asks for frames
    /// like any other animation. The box is painted without its layer then.
    fn show_in_layer(&self, begins: usize, window: &mut Window) {
        self.answer_press(window);
        let now = window.retained_state.glides_at;
        let (pose, moves) = {
            let mut going = self.going.borrow_mut();
            (going.step(now), going.moves)
        };
        if self.changes(pose) {
            let scene = &mut window.next_frame.scene;
            let painted = begins..scene.len();
            Change::new(self, pose).apply_to_all(scene, painted, |_, _| {});
            // A box can be painted into the frame after all, which has to collect it again.
            scene.fast_rounded_clip.has_moved = true;
        }
        if moves {
            window.request_animation_frame();
        }
    }
}

/// Where a posed element begins among what a frame painted, or ends. They lie inside each other like brackets.
#[derive(Clone)]
pub(crate) struct PoseMark {
    at: At,
    begins: Option<Rc<Span>>,
}

/// A place among what a frame painted.
#[derive(Clone, Copy)]
struct At {
    operations: usize,
    images: usize,
    looks: usize,
    /// How many deferred draws were painted before, so that what leaves stays below what was above it.
    layer: usize,
}

impl At {
    fn now(window: &Window) -> Self {
        let frame = &window.next_frame;
        Self {
            operations: frame.scene.len(),
            images: frame.painted_images.len(),
            looks: frame.looks.marks.len(),
            layer: frame.poses.layer,
        }
    }

    /// The same place in a stretch that began at `from` and is painted again at `to`.
    fn shifted(self, from: Self, to: Self) -> Self {
        Self {
            operations: self.operations - from.operations + to.operations,
            images: self.images - from.images + to.images,
            looks: self.looks - from.looks + to.looks,
            layer: to.layer,
        }
    }
}

/// The posed elements of a frame.
#[derive(Default)]
pub(crate) struct FramePoses {
    /// Counts the frames.
    number: u64,
    pub(crate) marks: Vec<PoseMark>,
    layer: usize,
    /// What isn't there any more, by its marks in the last frame, and what it kept.
    leaving: Vec<(Range<usize>, Vec<(GlobalElementId, TypeId)>)>,
    /// What was in these elements or was one of them is gone at once.
    exchanged: Vec<GlobalElementId>,
    /// While more is painted than what is in view.
    can_be_hit: Option<Bounds<Pixels>>,
}

impl FramePoses {
    /// Begins a frame after this one.
    pub(crate) fn follow(&mut self, last: &Self) {
        self.number = last.number + 1;
    }

    pub(crate) fn clear(&mut self) {
        self.marks.clear();
        self.leaving.clear();
        self.exchanged.clear();
        self.can_be_hit = None;
        self.layer = 0;
    }
}

impl Window {
    /// Says that an element has something else entirely in it now, such as another list, or that it goes at once. Nothing
    /// that was in it leaves in its own way. Call this before anything is painted.
    pub fn exchange_all_in(&mut self, id: &GlobalElementId) {
        self.next_frame.poses.exchanged.push(id.clone());
    }
}

fn push_mark(window: &mut Window, begins: Option<Rc<Span>>) {
    let at = At::now(window);
    window.next_frame.poses.marks.push(PoseMark { at, begins });
}

/// Takes the marks over that last frame has in `range`, right before what was painted there is copied.
pub(crate) fn reuse(window: &mut Window, range: &Range<PaintIndex>) {
    let marks = range.start.fast.pose_marks..range.end.fast.pose_marks;
    if marks.is_empty() {
        return;
    }
    let from = At {
        operations: range.start.scene_index,
        images: range.start.painted_images_index,
        looks: range.start.fast.look_marks,
        layer: 0,
    };
    copy_marks(window, marks, from);
}

fn copy_marks(window: &mut Window, marks: Range<usize>, from: At) {
    let to = At::now(window);
    let marks = window.rendered_frame.poses.marks[marks].iter();
    let moved = marks.map(|mark| PoseMark {
        at: mark.at.shifted(from, to),
        begins: mark.begins.clone(),
    });
    window.next_frame.poses.marks.extend(moved);
}

/// Finds out what was in the last frame and isn't in this one any more, once everything has its place. It leaves in its own
/// way, unless the person prefers less motion.
pub(crate) fn find_leaving(window: &mut Window) {
    if window.retained_state.glides_at.is_none() {
        return;
    }
    let marks = &window.rendered_frame.poses.marks;
    let can_go = |mark: &PoseMark| mark.begins.as_ref().is_some_and(|span| span.goes.is_some());
    if !marks.iter().any(can_go) {
        return;
    }
    let kind = TypeId::of::<Kept>();
    let states = window.next_frame.accessed_element_states.iter();
    let there: FxHashSet<&GlobalElementId> = states
        .filter(|(_, of)| *of == kind)
        .map(|(id, _)| id)
        .collect();
    let begins = marks.iter().filter_map(|mark| mark.begins.as_ref());
    let gone: Vec<_> = begins
        .map(|span| &span.id)
        .filter(|id| !there.contains(id))
        .collect();
    let mut leaving = Vec::new();
    let mut index = 0;
    while let Some(mark) = marks.get(index) {
        let begins = index;
        index += 1;
        let Some(span) = &mark.begins else { continue };
        if there.contains(&span.id) {
            continue;
        }
        // What is in it goes with it.
        let end = end_of(marks, begins);
        index = end;
        let Some(goes) = &span.goes else { continue };
        // What floats above everything isn't painted between the marks of what it belongs to, but its id tells.
        let ids = &span.id.ids;
        let goes_along = gone
            .iter()
            .any(|id| id.ids.len() < ids.len() && ids.starts_with(&id.ids));
        let mut exchanged = window.next_frame.poses.exchanged.iter();
        if goes_along || exchanged.any(|id| ids.starts_with(&id.ids)) {
            continue;
        }
        let going = &mut *span.going.borrow_mut();
        let was_leaving = going.is_leaving;
        if !was_leaving {
            going.is_leaving = true;
            going.send(goes.to, goes.glide);
        }
        let around = &ids[..ids.len() - 1];
        let mut states = window.next_frame.accessed_element_states.iter();
        let may_go = match &goes.when {
            When::Always => true,
            When::IsPart => states.any(|(id, _)| *id.ids == *around),
            // It is on its way since an earlier frame.
            When::Allowed(MayLeave(last)) => {
                was_leaving || last.get() == window.next_frame.poses.number
            }
        };
        if !going.moves || !may_go || span.scale_factor != window.scale_factor() {
            continue;
        }
        let kept = window.rendered_frame.accessed_element_states.iter();
        let kept = kept
            .filter(|(id, _)| id.ids.starts_with(&span.id.ids))
            .cloned();
        leaving.push((begins..end, kept.collect()));
    }
    drop(there);
    window.next_frame.poses.leaving = leaving;
}

/// The end of what begins with this mark.
fn end_of(marks: &[PoseMark], begins: usize) -> usize {
    let mut depth = 0;
    for (index, mark) in marks.iter().enumerate().skip(begins) {
        match mark.begins {
            Some(_) => depth += 1,
            None => depth -= 1,
        }
        if depth == 0 {
            return index + 1;
        }
    }
    marks.len()
}

/// Paints what is leaving and was below the deferred draw that is painted next, or in its place.
pub(crate) fn next_layer(window: &mut Window) {
    let layer = window.next_frame.poses.layer + 1;
    paint_leaving(window, |of| of <= layer);
    window.next_frame.poses.layer = layer;
}

/// Paints the rest of what is leaving.
pub(crate) fn last_layer(window: &mut Window) {
    paint_leaving(window, |_| true);
}

fn paint_leaving(window: &mut Window, is_due: impl Fn(usize) -> bool) {
    if window.next_frame.poses.leaving.is_empty() {
        return;
    }
    let layer_of = |window: &Window, marks: &Range<usize>| {
        window.rendered_frame.poses.marks[marks.start].at.layer
    };
    let leaving = std::mem::take(&mut window.next_frame.poses.leaving);
    let (due, later) = leaving
        .into_iter()
        .partition(|(marks, _)| is_due(layer_of(window, marks)));
    window.next_frame.poses.leaving = later;
    for (marks, kept) in due {
        // Later frames look for it where it was.
        let layer = layer_of(window, &marks);
        let now = std::mem::replace(&mut window.next_frame.poses.layer, layer);
        paint_again(window, marks, kept);
        window.next_frame.poses.layer = now;
    }
}

fn paint_again(window: &mut Window, marks: Range<usize>, kept: Vec<(GlobalElementId, TypeId)>) {
    let last = &window.rendered_frame;
    let (from, to) = (
        last.poses.marks[marks.start].at,
        last.poses.marks[marks.end - 1].at,
    );
    let band = last.scene.fast_popups.operations.band_at(from.operations);
    let before = crate::fast::beyond_window::bands::current(window);
    crate::fast::beyond_window::bands::switch_to(window, band);
    copy_marks(window, marks, from);
    crate::fast::hover_look::keep_as_they_are(window, from.looks..to.looks, from.operations);
    window.next_frame.accessed_element_states.extend(kept);
    window
        .next_frame
        .painted_images
        .extend_from_slice(&window.rendered_frame.painted_images[from.images..to.images]);
    window
        .next_frame
        .scene
        .replay(from.operations..to.operations, &window.rendered_frame.scene);
    crate::fast::beyond_window::bands::switch_to(window, before);
}

/// Shows everything in the pose it has right now, before the frame is finished. `note` gets each paint operation before it
/// is changed. Returns whether anything was.
pub(crate) fn apply(window: &mut Window, mut note: impl FnMut(usize, &PaintOperation)) -> bool {
    let marks = std::mem::take(&mut window.next_frame.poses.marks);
    marks
        .iter()
        .filter_map(|mark| mark.begins.as_ref())
        .for_each(|span| span.answer_press(window));
    let scene = &mut window.next_frame.scene;
    let now = window.retained_state.glides_at;
    let mut open = Vec::new();
    let (mut has_any, mut moves) = (false, false);
    // What is inside comes first, because what is around it moves it along.
    for mark in &marks {
        let Some(span) = &mark.begins else {
            let (begun, span, pose): (usize, &Rc<Span>, Pose) =
                open.pop().expect("poses lie inside each other");
            if !span.changes(pose) {
                continue;
            }
            let painted = begun..mark.at.operations;
            has_any |= !painted.is_empty();
            Change::new(span, pose).apply_to_all(scene, painted, &mut note);
            continue;
        };
        let mut going = span.going.borrow_mut();
        let pose = going.step(now);
        // What is gone is only let go of in the frame after its last picture.
        moves |= going.moves || going.is_leaving;
        open.push((mark.at.operations, span, pose));
    }
    debug_assert!(open.is_empty(), "poses lie inside each other");
    window.next_frame.poses.marks = marks;
    if moves {
        crate::fast::hover_look::go_on(window);
    }
    has_any
}

/// What a pose does to what was painted, in pixels of the screen.
struct Change {
    scale: f32,
    /// Where the upper left corner of the window goes.
    moved: Point<ScaledPixels>,
    opacity: f32,
    clip: Bounds<ScaledPixels>,
}

impl Change {
    fn new(span: &Span, pose: Pose) -> Self {
        let around = span.around.scale(span.scale_factor);
        let moved = pose.moved.scale(span.scale_factor);
        Self {
            scale: pose.scale,
            moved: around * (1. - pose.scale) + moved,
            opacity: pose.opacity,
            clip: span.clip.scale(span.scale_factor).bounds,
        }
    }

    /// Changes a stretch of what was painted. `note` gets each operation before that.
    fn apply_to_all(
        &self,
        scene: &mut Scene,
        painted: Range<usize>,
        mut note: impl FnMut(usize, &PaintOperation),
    ) {
        for index in painted {
            let operation = &mut scene.paint_operations[index];
            note(index, operation);
            self.apply(operation);
            if let PaintOperation::Primitive(Primitive::MonochromeSprite(sprite)) = operation
                && let Some(animation) = scene.animations.get_mut(sprite.animation.index())
            {
                animation.after = self.matrix().compose(animation.after);
                animation.shows *= self.opacity;
            }
        }
    }

    fn apply(&self, operation: &mut PaintOperation) {
        match operation {
            PaintOperation::Primitive(primitive) => {
                self.apply_to(primitive);
                crate::fast::hover_look::fade(primitive, self.opacity);
            }
            PaintOperation::FastRoundedClip(ClipOperation::Begin(shape)) => {
                self.bounds(&mut shape.bounds);
                shape.radii = shape
                    .radii
                    .map(|radius| radius.map(|length| length * self.scale));
            }
            PaintOperation::FastRoundedClip(ClipOperation::End)
            | PaintOperation::StartLayer(_)
            | PaintOperation::EndLayer => {}
        }
    }

    fn apply_to(&self, primitive: &mut Primitive) {
        match primitive {
            Primitive::Shadow(shadow) => {
                self.bounds(&mut shadow.bounds);
                self.bounds(&mut shadow.shape_bounds);
                self.corners(&mut shadow.corner_radii);
                self.corners(&mut shadow.shape_corner_radii);
                shadow.blur_radius.0 *= self.scale;
                self.mask(&mut shadow.content_mask);
            }
            Primitive::Quad(quad) => {
                self.bounds(&mut quad.bounds);
                self.corners(&mut quad.corner_radii);
                self.edges(&mut quad.border_widths);
                self.mask(&mut quad.content_mask);
            }
            Primitive::Path(path) => {
                path.pose(self.scale, self.moved);
                self.mask(&mut path.paint.content_mask);
            }
            Primitive::Underline(line) => {
                self.bounds(&mut line.bounds);
                line.thickness.0 *= self.scale;
                line.wave_thickness.0 *= self.scale;
                self.mask(&mut line.content_mask);
            }
            Primitive::MonochromeSprite(sprite) => {
                sprite.transformation = self.matrix().compose(sprite.transformation);
                self.mask(&mut sprite.content_mask);
            }
            Primitive::SubpixelSprite(sprite) => {
                sprite.transformation = self.matrix().compose(sprite.transformation);
                self.mask(&mut sprite.content_mask);
            }
            Primitive::PolychromeSprite(sprite) => {
                self.bounds(&mut sprite.bounds);
                self.corners(&mut sprite.corner_radii);
                sprite.set_scale(sprite.scale() * self.scale);
                self.mask(&mut sprite.content_mask);
            }
            Primitive::Surface(surface) => {
                self.bounds(&mut surface.bounds);
                self.mask(&mut surface.content_mask);
            }
            Primitive::NativeView(view) => {
                self.bounds(&mut view.bounds);
                self.mask(&mut view.content_mask);
            }
        }
    }

    fn matrix(&self) -> TransformationMatrix {
        TransformationMatrix {
            rotation_scale: [[self.scale, 0.], [0., self.scale]],
            translation: [self.moved.x.0, self.moved.y.0],
        }
    }

    fn bounds(&self, bounds: &mut Bounds<ScaledPixels>) {
        bounds.origin = bounds.origin * self.scale + self.moved;
        bounds.size = bounds.size.map(|length| length * self.scale);
    }

    /// What cuts it goes along, but nothing leaves what is around the element.
    fn mask(&self, mask: &mut ContentMask<ScaledPixels>) {
        self.bounds(&mut mask.bounds);
        mask.bounds = mask.bounds.intersect(&self.clip);
    }

    fn corners(&self, corners: &mut Corners<ScaledPixels>) {
        *corners = corners.map(|radius| *radius * self.scale);
    }

    fn edges(&self, edges: &mut Edges<ScaledPixels>) {
        *edges = edges.map(|width| *width * self.scale);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::size;

    #[test]
    fn it_grows_out_of_the_side_that_faces_it() {
        let at = |x: f32, y: f32, width: f32, height: f32| Bounds {
            origin: point(px(x), px(y)),
            size: size(px(width), px(height)),
        };
        let around = |bounds| Around::Near(at(100., 50., 80., 30.)).point(bounds);
        // Below, above and beside the button, where the tip of its arrow is.
        assert_eq!(around(at(40., 92., 200., 90.)), point(px(140.), px(80.)));
        assert_eq!(around(at(40., -60., 200., 98.)), point(px(140.), px(50.)));
        assert_eq!(around(at(192., 20., 200., 90.)), point(px(180.), px(65.)));
        // Moved aside, because the window has no room, and on top of it.
        assert_eq!(around(at(150., 92., 200., 90.)), point(px(150.), px(80.)));
        assert_eq!(around(at(90., 40., 200., 90.)), point(px(140.), px(65.)));
    }
}
