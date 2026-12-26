// Added for Private Home Hub.
//! Elements that only change their colors while the pointer is over them, as the rows of a list do.
//!
//! Upstream builds the view around an element again when the pointer comes to it or leaves it, for the element to be painted
//! in its hover style. A view can be a whole page, so moving the pointer across a page builds all of it many times a second.
//!
//! Most hover styles only give an element another background or border. Such an element is painted once with the colors it
//! has either way, and the frame keeps both. When the pointer comes or leaves, no view is built: the frame is drawn again
//! from the last one, and the quads of the element get their other colors on the way.
//!
//! With [`InteractiveElement::hover_glides`](crate::InteractiveElement::hover_glides), the colors go softly from one to the
//! other. That takes a few frames, and none of them builds a view either.

use crate::{
    App, Background, BackgroundTag, Bounds, Corners, Edges, ElementHoverState, Fill, HitboxId,
    Hsla, InteractiveElementState, Interactivity, PaintQuad, Pixels, Quad, Rgba, SpringConfig,
    SpringState, Style, StyleRefinement, Window, quad,
    scene::{PaintOperation, Primitive, Scene},
};
use gpui_scheduler::Instant;
use std::{cell::RefCell, mem, ops::Range, rc::Rc, time::Duration};

/// What begins to glide is this far already in its first frame, so that it answers at once.
const HEAD_START: Duration = Duration::from_millis(8);

/// Quads that a frame painted, and their colors without and with the pointer over an element.
#[derive(Clone)]
pub(crate) struct HoverLook {
    hovered: Hovered,
    /// Where they are among the paint operations of the frame.
    operations: Range<usize>,
    is_border: bool,
    colors: [Colors; 2],
    /// Between which of the colors they are, from 0 to 1.
    light: f32,
}

/// How much an element is lit up by the pointer.
#[derive(Clone)]
struct Hovered {
    hitbox: HitboxId,
    /// What the element remembers for its style when its view is built.
    state: Option<Rc<RefCell<ElementHoverState>>>,
    glide: Option<(SpringConfig, Rc<RefCell<Light>>)>,
}

/// Where something is that glides from one look to the other.
#[derive(Clone, Copy, Default)]
pub(crate) struct Light {
    spring: SpringState,
    target: f32,
    /// When it was there. Nothing if it doesn't move.
    at: Option<Instant>,
}

/// What the element that is painted next looks like without the pointer over it. Its style is the one with the pointer.
pub(crate) struct NextLook {
    hovered: Hovered,
    background: Option<Fill>,
    border_color: Option<Hsla>,
}

#[derive(Clone, Copy, PartialEq)]
struct Colors {
    background: Background,
    border: Hsla,
}

impl Colors {
    fn of(quad: &PaintQuad, opacity: f32) -> Self {
        Self {
            background: quad.background.opacity(opacity),
            border: quad.border_color.opacity(opacity),
        }
    }

    /// What is `light` of the way from one to the other.
    fn between([plain, hovered]: &[Self; 2], light: f32) -> Self {
        if light <= 0. {
            return *plain;
        }
        if light >= 1. {
            return *hovered;
        }
        let border = blend(plain.border, hovered.border, light);
        let is_solid = |colors: &Self| colors.background.tag == BackgroundTag::Solid;
        let background = if is_solid(plain) && is_solid(hovered) {
            blend(plain.background.solid, hovered.background.solid, light).into()
        } else if plain.background.is_transparent() {
            hovered.background.opacity(light)
        } else if hovered.background.is_transparent() {
            plain.background.opacity(1. - light)
        } else if light < 0.5 {
            plain.background
        } else {
            hovered.background
        };
        Self { background, border }
    }

    /// Gives them to one of the pieces that the window splits a quad into.
    fn give(&self, piece: &mut Quad, is_border: bool) {
        // A border around square corners is made of plain rectangles in its color.
        let is_plain = is_border && piece.border_widths == Edges::default();
        piece.background = match is_plain {
            true => self.border.into(),
            false => self.background,
        };
        piece.border_color = self.border;
    }
}

/// Between two colors. The more see-through one is, the less it counts.
fn blend(from: Hsla, to: Hsla, share: f32) -> Hsla {
    let (from, to) = (Rgba::from(from), Rgba::from(to));
    let a = from.a + (to.a - from.a) * share;
    if a <= 0. {
        return Hsla::default();
    }
    let mix = |x: f32, y: f32| (x * from.a * (1. - share) + y * to.a * share) / a;
    let (r, g, b) = (mix(from.r, to.r), mix(from.g, to.g), mix(from.b, to.b));
    Rgba { r, g, b, a }.into()
}

impl Light {
    fn still(is_hovered: bool) -> Self {
        let target = if is_hovered { 1. } else { 0. };
        Self { spring: SpringState { position: target, velocity: 0. }, target, at: None }
    }
}

impl Hovered {
    /// How much the element is lit up in this frame, without the view that is painted depending on the answer.
    fn light(&self, window: &mut Window) -> f32 {
        let is_hovered = is_hovered(self.hitbox, window);
        if let Some(state) = &self.state {
            state.borrow_mut().element = is_hovered;
        }
        let target = if is_hovered { 1. } else { 0. };
        let (Some((spring, light)), Some(now)) = (&self.glide, window.retained_state.glides_at)
        else {
            return target;
        };
        let light = &mut *light.borrow_mut();
        if light.target != target {
            light.target = target;
            light.at.get_or_insert(now - HEAD_START);
        }
        let Some(at) = light.at else {
            return target;
        };
        let since = now.saturating_duration_since(at).as_secs_f32();
        light.spring = spring.step(light.spring, target, since);
        let SpringState { position, velocity } = light.spring;
        if (position - target).abs() < 0.005 && velocity.abs() < 0.1 {
            light.spring = SpringState { position: target, velocity: 0. };
            light.at = None;
            return target;
        }
        light.at = Some(now);
        if !mem::replace(&mut window.retained_state.looks_glide, true) {
            window.on_next_frame(|window, _| crate::fast::retained::draw_next_frame(window));
        }
        position.clamp(0., 1.)
    }
}

/// Whether nothing of `quad` can be seen. It keeps its place among the paint operations, but isn't drawn.
#[inline]
pub(crate) fn is_invisible(quad: &Quad) -> bool {
    quad.background.is_transparent() && quad.border_color.is_transparent()
}

/// Computes the style to paint `element` with. If the pointer only changes its colors, that is the style with the pointer
/// over it, and [`take_next`] has the rest.
pub(crate) fn compute_style(
    element: &mut Interactivity,
    hitbox: Option<&crate::Hitbox>,
    mut state: Option<&mut InteractiveElementState>,
    window: &mut Window,
    cx: &mut App,
) -> Style {
    element.hover_is_look = false;
    let hitbox = match hitbox {
        Some(hitbox) if can_look(element, window, cx) => hitbox,
        _ => return element.compute_style_internal(hitbox, state, window, cx),
    };
    element.hover_is_look = true;
    let mut assuming = |is_hovered| {
        window.retained_state.assumed_hover = Some(is_hovered);
        let style =
            element.compute_style_internal(Some(hitbox), state.as_deref_mut(), window, cx);
        window.retained_state.assumed_hover = None;
        style
    };
    let plain = assuming(false);
    let style = assuming(true);
    let mut hovered = Hovered { hitbox: hitbox.id, state: None, glide: None };
    if let Some(state) = state {
        hovered.state = state.hover_state.clone();
        hovered.glide = element.hover_glide.map(|spring| {
            let is_lit = || Rc::new(RefCell::new(Light::still(is_hovered(hitbox.id, window))));
            (spring, state.hover_light.get_or_insert_with(is_lit).clone())
        });
    }
    window.retained_state.next_look = Some(NextLook {
        hovered,
        background: plain.background,
        border_color: plain.border_color,
    });
    style
}

fn can_look(element: &mut Interactivity, window: &Window, cx: &App) -> bool {
    #[cfg(test)]
    if window.retained_state.without_looks {
        return false;
    }
    // A scroll layer paints its content into tiles, which are painted again as a whole.
    !cx.has_active_drag()
        && element.scroll_offset.is_none()
        && !crate::fast::layers::paint::inside_layer(window)
        && window.next_frame.scene.fast_purpose == crate::fast::scene::ScenePurpose::Draw
        && changes_only_colors(element)
}

/// Whether the hover style sets nothing but colors that aren't inherited. The cursor only shows over the element anyway.
fn changes_only_colors(element: &mut Interactivity) -> bool {
    let Some(hover) = element.hover_style.as_mut() else {
        return false;
    };
    let background = hover.background.take();
    let border_color = hover.border_color.take();
    let cursor = hover.mouse_cursor.take();
    let text_color = hover.text.color.take();
    let is_all = **hover == StyleRefinement::default()
        && (text_color.is_none() || text_color == element.base_style.text.color);
    hover.background = background;
    hover.border_color = border_color;
    hover.mouse_cursor = cursor;
    hover.text.color = text_color;
    is_all
}

/// Takes what [`compute_style`] left for the element that is painted now.
#[inline(always)]
pub(crate) fn take_next(window: &mut Window) -> Option<NextLook> {
    window.retained_state.next_look.take()
}

impl NextLook {
    pub(crate) fn paint_background(
        &self,
        style: &Style,
        bounds: Bounds<Pixels>,
        corners: Corners<Pixels>,
        window: &mut Window,
    ) {
        let quads = [&self.background, &style.background].map(|fill| {
            let color = fill.as_ref().and_then(Fill::color).unwrap_or_default();
            // The same as in `Style::paint`.
            let mut border_color = match color.tag {
                BackgroundTag::Solid | BackgroundTag::PatternSlash | BackgroundTag::Checkerboard => {
                    color.solid
                }
                BackgroundTag::LinearGradient => color.colors[0].color,
            };
            border_color.a = 0.;
            quad(
                bounds,
                corners,
                color,
                Edges::default(),
                border_color,
                style.border_style,
            )
        });
        self.paint(quads, false, window);
    }

    pub(crate) fn paint_border(
        &self,
        style: &Style,
        bounds: Bounds<Pixels>,
        corners: Corners<Pixels>,
        window: &mut Window,
    ) {
        if !style.border_widths.any(|length| !length.is_zero()) {
            return;
        }
        let widths = style.border_widths.to_pixels(window.rem_size());
        let quads = [self.border_color, style.border_color].map(|color| {
            let color = color.unwrap_or_default();
            quad(
                bounds,
                corners,
                Hsla { a: 0., ..color },
                widths,
                color,
                style.border_style,
            )
        });
        self.paint(quads, true, window);
    }

    /// Paints a quad that looks like the first of `quads` if the pointer isn't over the element, and like the second if it is.
    fn paint(&self, quads: [PaintQuad; 2], is_border: bool, window: &mut Window) {
        let light = self.hovered.light(window);
        let opacity = window.element_opacity();
        let colors = quads.each_ref().map(|quad| Colors::of(quad, opacity));
        let can_be_seen = colors.map(|colors| match is_border {
            true => !colors.border.is_transparent(),
            false => !colors.background.is_transparent(),
        });
        // Quads that can't be seen are left out of a scene. This one gets its place from the look that can be.
        let stand_in = match can_be_seen {
            [false, false] => return,
            [false, true] => 1,
            [true, false] => 0,
            [true, true] => usize::from(light >= 0.5),
        };
        let start = window.next_frame.scene.len();
        let [plain, hovered] = quads;
        window.paint_quad(if stand_in == 1 { hovered } else { plain });
        let operations = start..window.next_frame.scene.len();
        if operations.is_empty() || colors[0] == colors[1] {
            return;
        }
        let look = HoverLook {
            hovered: self.hovered.clone(),
            operations,
            is_border,
            colors,
            light,
        };
        if light != stand_in as f32 {
            look.recolor_painted(&mut window.next_frame.scene);
        }
        window.next_frame.hover_looks.push(look);
    }
}

impl HoverLook {
    /// Gives the paint operations the colors for how much the element is lit up.
    fn recolor(&self, scene: &mut Scene) {
        let colors = Colors::between(&self.colors, self.light);
        for operation in &mut scene.paint_operations[self.operations.clone()] {
            if let PaintOperation::Primitive(Primitive::Quad(piece)) = operation {
                colors.give(piece, self.is_border);
            }
        }
    }

    /// The same for what was painted last, which is in the scene already.
    fn recolor_painted(&self, scene: &mut Scene) {
        self.recolor(scene);
        let colors = Colors::between(&self.colors, self.light);
        let first = scene.quads.len() - self.operations.len();
        for piece in &mut scene.quads[first..] {
            colors.give(piece, self.is_border);
        }
        if scene.quads[first..].iter().all(is_invisible) {
            scene.quads.truncate(first);
        }
    }
}

/// Whether the element of `hitbox` shows its hover style, without the view that is painted depending on the answer.
fn is_hovered(hitbox: HitboxId, window: &Window) -> bool {
    !window.last_input_was_touch()
        && window.retained_state.dragged.is_none()
        && hitbox.hovered_now(window)
}

/// Gives what last frame painted at `range` its colors for this frame, right before it is copied. `scene_start` is where the
/// copy begins.
pub(crate) fn reuse(window: &mut Window, range: &Range<crate::window::PaintIndex>) {
    let range_of_looks = range.start.fast.hover_looks..range.end.fast.hover_looks;
    if range_of_looks.is_empty() {
        return;
    }
    let mut looks = mem::take(&mut window.rendered_frame.hover_looks);
    let start = window.next_frame.scene.len();
    for look in &mut looks[range_of_looks] {
        let light = look.hovered.light(window);
        if look.light != light {
            look.light = light;
            look.recolor(&mut window.rendered_frame.scene);
        }
        let mut copy = look.clone();
        let from = range.start.scene_index;
        copy.operations = look.operations.start - from + start..look.operations.end - from + start;
        window.next_frame.hover_looks.push(copy);
    }
    window.rendered_frame.hover_looks = looks;
}

/// Asks for a frame if the pointer has come to an element that gets other colors then, or has left it.
pub(crate) fn follow_pointer(window: &mut Window) {
    let mut looks = window.rendered_frame.hover_looks.iter();
    let is_other = |look: &HoverLook| match is_hovered(look.hovered.hitbox, window) {
        true => look.light < 1.,
        false => look.light > 0.,
    };
    if looks.any(is_other) {
        crate::fast::retained::draw_next_frame(window);
    }
}
