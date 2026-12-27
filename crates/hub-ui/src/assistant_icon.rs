//! What stands for the assistant: a big sparkle and two small ones, the sign that people know for AI. They are liquid
//! glass and show what it does. They melt together and ripple while it listens, circle while it thinks, and stretch and
//! throw sparks while it speaks. In the end they spring back to what they were, with a glint.
//!
//! `hub_glass::spark` moves and draws them. The page around them is not built again for that, so the icon runs smoothly
//! next to a long chat and doesn't slow it down, and at rest it costs nothing.

use std::sync::LazyLock;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnimationExt, AnyElement, App, Bounds, DevicePixels, DynamicTexture, ElementId, Entity, ObjectFit, Pixels, Rgba,
    SpringAnimation, Window, canvas, div, img, point, px, size, svg,
};
use hub_glass::spark::{self, Look, Mood, PICTURE, REACH, Spark};
use hub_icons::Layer;
use uuid::Uuid;
use web_time::Instant;

use crate::{
    ActiveStyle, Colors,
    faces::face,
    icon,
    in_front::foremost,
    motion::{USUAL_SPRING, mix, moves_in_lists},
};

const NAME: &str = "assistant";

/// The icon of the assistant.
///
/// ```ignore
/// AssistantIcon::new("light", px(16.)).working(is_thinking)
/// AssistantIcon::new("light", px(26.)).mood(Mood::Speaking).letters(answer.len())
/// ```
#[derive(IntoElement)]
pub struct AssistantIcon {
    id: ElementId,
    size: Pixels,
    person: Option<Uuid>,
    mood: Mood,
    letters: usize,
    shared: Option<AssistantLight>,
}

/// One light that stands in several places of a window, one after the other. It glides from one to the next, and goes on
/// with what it does on the way.
#[derive(Clone)]
pub struct AssistantLight(Entity<Light>);

impl AssistantLight {
    pub fn new(cx: &mut App) -> Self {
        Self(cx.new(|_| Light::default()))
    }

    /// Where it belongs now: in the [`AssistantIcon`] with this `id`, or nowhere. The others leave their place empty.
    /// A page says so while it is drawn, and isn't drawn again for what the light does there.
    pub fn stand_at(&self, place: Option<ElementId>, cx: &mut App) {
        self.0.aside(cx, |light, _| light.stand_at(place));
    }
}

impl AssistantIcon {
    pub fn new(id: impl Into<ElementId>, size: Pixels) -> Self {
        Self { id: id.into(), size, person: None, mood: Mood::Resting, letters: 0, shared: None }
    }

    /// The icon, or the picture of `person` if there is one, with as much room as an [`Avatar`](crate::Avatar) takes. The
    /// picture takes the place of the big sparkle, and the small ones come out from behind it when there is something to do.
    pub fn in_place_of(id: impl Into<ElementId>, person: Uuid, size: Pixels) -> Self {
        Self { person: Some(person), ..Self::new(id, size) }
    }

    /// Whether it thinks or rests, for work that has nothing to read or to hear.
    pub fn working(self, is_working: bool) -> Self {
        self.mood(if is_working { Mood::Thinking } else { Mood::Resting })
    }

    /// What it does.
    pub fn mood(mut self, mood: Mood) -> Self {
        self.mood = mood;
        self
    }

    /// How many letters there are so far, of what somebody writes to it while it listens, or of its answer while it speaks.
    /// It moves with every new one.
    pub fn letters(mut self, letters: usize) -> Self {
        self.letters = letters;
        self
    }

    /// Shows a light that also stands in other places, instead of one of its own.
    pub fn of(mut self, light: &AssistantLight) -> Self {
        self.shared = Some(light.clone());
        self
    }
}

impl RenderOnce for AssistantIcon {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { id, size, person, mood, letters, shared } = self;
        let place = div().id(id.clone()).relative().flex_none().size(size);
        let is_shared = shared.is_some();
        let light = match shared {
            Some(AssistantLight(light)) => light,
            None => window.use_keyed_state((id.clone(), "light"), cx, |_, _| Light::default()),
        };
        if is_shared && light.read(cx).place.as_ref() != Some(&id) {
            return place;
        }

        let picture = person.and_then(|person| face(person, size.as_f32() * window.scale_factor(), cx));
        let c = &cx.style().colors;
        let look = Look {
            colors: if c.are_on_selected() { on_selected(c) } else { *COLORS },
            is_dark: if c.are_on_selected() { c.text.l > 0.5 } else { cx.style().dark },
            has_picture: picture.is_some(),
            is_still: cx.reduce_motion(),
        };
        // Nobody has to draw anything again for this. The renderer looks at it when it draws the next frame.
        let (shown, flies) = light.update(cx, |light, _| {
            let shown = light.follow(look, mood, letters, window);
            (shown, light.flight.is_some())
        });

        let is_busy = mood != Mood::Resting;
        let whole = move |size: Pixels, window: &Window| -> AnyElement {
            let picture = picture.map(|picture| {
                let picture = img(picture).rounded_full().object_fit(ObjectFit::Cover).absolute().inset_0().m_auto();
                let large = if is_busy { PICTURE } else { 1. };
                let grows = SpringAnimation::new(USUAL_SPRING).to(large);
                picture.with_spring("picture", grows, move |this, large| this.size(size * large))
            });
            // Beside pictures of people it is as large as they look.
            let drawn = if person.is_some() && picture.is_none() { size * 0.86 } else { size };
            let place = div().relative().size(size).flex().items_center().justify_center().children(picture);
            match shown {
                Some(Shown { texture, .. }) => {
                    let paint = move |bounds, (), window: &mut Window, _: &mut App| paint(texture, bounds, window);
                    place.child(canvas(|_, _, _| {}, paint).size(drawn))
                }
                None if look.has_picture => place,
                None => place.child(drawing(drawn, window.scale_factor())),
            }
            .into_any_element()
        };
        // What rests may be in the picture that a list keeps of itself while somebody scrolls.
        let place = place.when(shown.is_some_and(|shown| shown.is_moving), |this| this.child(moves_in_lists()));
        if flies {
            window.request_animation_frame();
            // Over everything, because the page that it comes from goes, and the one that it is on has only begun to come.
            let flies = canvas(
                move |to, window, cx| {
                    let at = light.update(cx, |light, _| light.fly(to));
                    let mut whole = whole(at.size.width, window);
                    whole.prepaint_as_root(at.origin, at.size.map(Into::into), window, cx);
                    whole
                },
                |_, mut whole, window, cx| whole.paint(window, cx),
            );
            return place.child(foremost(flies.absolute().inset_0(), 0));
        }
        let whole = whole(size, window);
        if !is_shared {
            return place.child(whole);
        }
        // For the way to the next place.
        let here = canvas(move |here, _, cx| light.update(cx, |light, _| light.bounds = Some(here)), |_, _, _, _| {});
        place.child(here.absolute().inset_0()).child(whole)
    }
}

/// The three lights, for as long as they are there.
#[derive(Default)]
struct Light {
    /// `None` where the renderer can't draw them, and before that is known.
    texture: Option<DynamicTexture>,
    has_tried: bool,
    mood: Mood,
    letters: usize,
    /// The icon that shows them if there are several, and where that was drawn last.
    place: Option<ElementId>,
    bounds: Option<Bounds<Pixels>>,
    flight: Option<Flight>,
}

/// The way from one place to another.
struct Flight {
    from: Bounds<Pixels>,
    left: Instant,
    /// `None` before it is seen for the first time.
    began: Option<Instant>,
}

#[derive(Clone, Copy)]
struct Shown {
    texture: DynamicTexture,
    is_moving: bool,
}

impl Light {
    fn texture(&mut self, look: Look) -> Option<DynamicTexture> {
        if hub_glass::IS_THERE && !std::mem::replace(&mut self.has_tried, true) {
            let one = size(DevicePixels(1), DevicePixels(1));
            let texture = DynamicTexture::new_live(one, |texture| spark::wants(texture.atlas_texture_id().index));
            let texture = texture.inspect_err(|error| tracing::warn!(%error, "the assistant's icon can't move"));
            self.texture = texture.ok();
            if let Some(texture) = self.texture {
                spark::put(number(texture), Spark::new(look));
            }
        }
        self.texture
    }

    fn follow(&mut self, look: Look, mood: Mood, letters: usize, window: &mut Window) -> Option<Shown> {
        if look.is_still {
            self.flight = None;
        }
        let texture = self.texture(look)?;
        // What was there before it began is nothing new.
        let before = if self.mood == mood { std::mem::replace(&mut self.letters, letters) } else { letters };
        self.mood = mood;
        self.letters = letters;
        let (is_new, is_moving) = spark::with(number(texture), |spark| {
            let is_new = spark.look(look) | spark.turn_to(mood);
            let new = match mood {
                // Taking something back is writing, too.
                Mood::Listening => letters.abs_diff(before),
                _ => letters.saturating_sub(before),
            };
            if new > 0 {
                spark.hear_letters(new);
            }
            (is_new, spark.is_moving())
        })
        .unwrap_or_default();
        if is_new && let Err(error) = window.refresh_dynamic_texture(texture) {
            tracing::warn!(%error, "the assistant's icon could not be drawn again");
        }
        Some(Shown { texture, is_moving })
    }

    fn stand_at(&mut self, place: Option<ElementId>) {
        if self.place != place {
            let from = self.bounds.take().filter(|_| place.is_some());
            self.flight = from.map(|from| Flight { from, left: Instant::now(), began: None });
            self.place = place;
        }
    }

    /// Where it is now on its way to a place.
    fn fly(&mut self, to: Bounds<Pixels>) -> Bounds<Pixels> {
        let Some(Flight { from, left, began }) = &mut self.flight else { return to };
        // Drawing a page for the first time takes a moment. Whoever scrolls to its place much later has not seen it leave.
        let is_late = began.is_none() && left.elapsed().as_secs_f32() > FLIES;
        let gone = began.get_or_insert_with(Instant::now).elapsed().as_secs_f32();
        let at = if is_late { to } else { on_the_way(*from, to, gone) };
        self.bounds = Some(at);
        if is_late || gone >= FLIES {
            self.flight = None;
        }
        at
    }
}

/// In seconds, until nobody can see that it still moves.
const FLIES: f32 = 0.8;

/// It gets there across a little earlier than up or down, so it comes in a curve.
fn on_the_way(from: Bounds<Pixels>, to: Bounds<Pixels>, gone: f32) -> Bounds<Pixels> {
    // How much of the way there is left, for a spring that swings `quick` radians in a second and hardly beyond its end.
    let left = |quick: f32| {
        const DAMPED: f32 = 0.82;
        let swings = quick * (1. - DAMPED * DAMPED).sqrt();
        let (sin, cos) = (swings * gone).sin_cos();
        (-DAMPED * quick * gone).exp() * (cos + DAMPED * quick / swings * sin)
    };
    let [across, down] = [left(14.), left(11.5)];
    let between = |to: Pixels, from: Pixels, left: f32| px(mix(to.as_f32(), from.as_f32(), left));
    let [middle, before] = [to.center(), from.center()];
    let middle = point(between(middle.x, before.x, across), between(middle.y, before.y, down));
    let large = between(to.size.width, from.size.width, across).max(px(1.));
    Bounds::centered_at(middle, size(large, large))
}

impl Drop for Light {
    fn drop(&mut self) {
        if let Some(texture) = self.texture {
            spark::take(number(texture));
            texture.remove();
        }
    }
}

/// What `hub_glass` knows the texture by.
fn number(texture: DynamicTexture) -> u32 {
    texture.id().atlas_texture_id().index
}

fn paint(texture: DynamicTexture, bounds: Bounds<Pixels>, window: &mut Window) {
    // It glows beyond its own room.
    let glow = bounds.size.width * ((REACH - 1.) / 2.);
    if let Err(error) = window.paint_dynamic_texture(bounds.dilate(glow), texture) {
        tracing::warn!(%error, "the assistant's icon could not be painted");
    }
}

/// The colors of the lights in the drawing of the icon, each at the upper left and at the lower right.
static COLORS: LazyLock<[[[f32; 3]; 2]; 3]> = LazyLock::new(|| {
    let parts = hub_icons::parts(NAME);
    std::array::from_fn(|part| parts[part].colors.each_ref().map(|color| read(color)))
});

/// How it looks where gpui doesn't draw it.
#[cfg_attr(not(target_os = "windows"), expect(dead_code, reason = "only Windows has such a place"))]
pub(crate) fn look(is_dark: bool, is_still: bool) -> Look {
    Look { colors: *COLORS, is_dark, has_picture: false, is_still }
}

/// In the selected row of a list, the big light has the color of the words there. That is how it is on the tile of the app.
fn on_selected(c: &Colors) -> [[[f32; 3]; 2]; 3] {
    let [ink, ground] = [c.text, c.on_accent].map(|color| {
        let Rgba { r, g, b, .. } = color.into();
        [r, g, b]
    });
    let [_, rose, sky] = *COLORS;
    [[ink, std::array::from_fn(|part| mix(ink[part], ground[part], 0.16))], rose, sky]
}

/// The colors of the drawings are written like `#439cf0`.
fn read(color: &str) -> [f32; 3] {
    let Rgba { r, g, b, .. } = Rgba::try_from(color).unwrap_or_default();
    [r, g, b]
}

/// The icon as it is drawn, where the renderer can't move it.
fn drawing(size: Pixels, scale: f32) -> impl IntoElement {
    let pixels = (size.as_f32() * scale).round().max(1.);
    let parts = hub_icons::parts(NAME).into_iter().enumerate().flat_map(move |(number, part)| {
        // Whole pixels, so that it stays sharp.
        let [x, y] = part.place.map(|place| px((place * pixels).round() / scale));
        let [from, to] = part.colors.each_ref().map(|color| Rgba::try_from(color.as_str()).unwrap_or_default());
        [(Layer::Part(number), to), (Layer::PartLight(number), from)].map(|(layer, color)| {
            let drawn = svg().path(icon::path(NAME, pixels as u32, layer)).size(px(pixels / scale)).text_color(color);
            drawn.absolute().inset_0().left(x).right(-x).top(y).bottom(-y).m_auto()
        })
    });
    div().relative().size(size).children(parts)
}

#[cfg(test)]
mod tests {
    use gpui_kit::bounds;
    use hub_glass::spark::AT_REST;

    use super::*;

    #[test]
    fn rests_where_the_parts_of_the_drawing_are() {
        let parts = hub_icons::parts(NAME);
        assert_eq!(parts.len(), AT_REST.len());
        for (part, ([x, y], _)) in parts.into_iter().zip(AT_REST) {
            // The lights are counted in halves of the icon, and up is more than 0.
            let [across, down] = part.place.map(|place| place * 2.);
            assert!((across - x).abs() < 0.01 && (down + y).abs() < 0.01, "{:?} is not {x}, {y}", part.place);
            assert!(part.colors.iter().all(|color| Rgba::try_from(color.as_str()).is_ok()));
        }
    }

    #[test]
    fn flies_from_one_place_to_the_other() {
        let from = bounds(point(px(400.), px(300.)), size(px(72.), px(72.)));
        let to = bounds(point(px(40.), px(80.)), size(px(30.), px(30.)));
        let is_near = |a: Bounds<Pixels>, b: Bounds<Pixels>| {
            let far = [a.origin.x - b.origin.x, a.origin.y - b.origin.y, a.size.width - b.size.width];
            far.into_iter().all(|far| far.abs() < px(0.5))
        };
        assert!(is_near(on_the_way(from, to, 0.), from));
        assert!(is_near(on_the_way(from, to, FLIES), to));
        assert!(on_the_way(from, to, 0.25).size.width < from.size.width);
    }
}
