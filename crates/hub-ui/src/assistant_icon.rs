//! What stands for the assistant: a big sparkle and two small ones, the sign that people know for AI. They are liquid
//! glass and show what it does. They melt together and ripple while it listens, circle while it thinks, and stretch and
//! throw sparks while it speaks. In the end they spring back to what they were, with a glint.
//!
//! `hub_glass::spark` moves and draws them. The page around them is not built again for that, so the icon runs smoothly
//! next to a long chat and doesn't slow it down, and at rest it costs nothing.

use std::sync::LazyLock;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnimationExt, App, Bounds, DevicePixels, DynamicTexture, ElementId, ObjectFit, Pixels, Rgba, SpringAnimation, Window,
    canvas, div, img, px, size, svg,
};
use hub_glass::spark::{self, Look, Mood, PICTURE, REACH, Spark};
use hub_icons::Layer;
use uuid::Uuid;

use crate::{ActiveStyle, faces::face, icon, motion::GLIDE, motion::moves_in_lists};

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
}

impl AssistantIcon {
    pub fn new(id: impl Into<ElementId>, size: Pixels) -> Self {
        Self { id: id.into(), size, person: None, mood: Mood::Resting, letters: 0 }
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
}

impl RenderOnce for AssistantIcon {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { id, size, person, mood, letters } = self;
        let scale = window.scale_factor();
        let picture = person.and_then(|person| face(person, size.as_f32() * scale, cx));
        // Beside pictures of people it is as large as they look.
        let drawn = if person.is_some() && picture.is_none() { size * 0.86 } else { size };

        let look = Look {
            colors: *COLORS,
            is_dark: cx.style().dark,
            has_picture: picture.is_some(),
            is_still: cx.reduce_motion(),
        };
        let light = window.use_keyed_state((id.clone(), "light"), cx, |_, _| Light::new(look));
        // Nobody has to draw anything again for this. The renderer looks at it when it draws the next frame.
        let light = light.update(cx, |light, _| light.as_mut().map(|light| light.follow(look, mood, letters, window)));

        let is_busy = mood != Mood::Resting;
        let picture = picture.map(|picture| {
            let picture = img(picture).rounded_full().object_fit(ObjectFit::Cover).absolute().inset_0().m_auto();
            let large = if is_busy { PICTURE } else { 1. };
            picture.with_spring("picture", SpringAnimation::new(GLIDE).to(large), move |this, large| this.size(size * large))
        });
        let place = div().id(id).relative().flex_none().size(size);
        let place = place.flex().items_center().justify_center().children(picture);
        match light {
            Some(Shown { texture, is_moving }) => place
                .child(canvas(|_, _, _| {}, move |bounds, (), window, _| paint(texture, bounds, window)).size(drawn))
                // What rests may be in the picture that a list keeps of itself while somebody scrolls.
                .when(is_moving, |this| this.child(moves_in_lists())),
            None if look.has_picture => place,
            None => place.child(drawing(drawn, scale)),
        }
    }
}

/// The three lights in one place, for as long as they are there.
struct Light {
    texture: DynamicTexture,
    mood: Mood,
    letters: usize,
}

struct Shown {
    texture: DynamicTexture,
    is_moving: bool,
}

impl Light {
    fn new(look: Look) -> Option<Self> {
        if !hub_glass::IS_THERE {
            return None;
        }
        let one = size(DevicePixels(1), DevicePixels(1));
        let texture = DynamicTexture::new_live(one, |texture| spark::wants(texture.atlas_texture_id().index));
        let texture = texture.inspect_err(|error| tracing::warn!(%error, "the assistant's icon can't move")).ok()?;
        spark::put(number(texture), Spark::new(look));
        Some(Self { texture, mood: Mood::Resting, letters: 0 })
    }

    fn follow(&mut self, look: Look, mood: Mood, letters: usize, window: &mut Window) -> Shown {
        let texture = self.texture;
        // What was there before it began is nothing new.
        let before = if self.mood == mood { std::mem::replace(&mut self.letters, letters) } else { letters };
        self.mood = mood;
        self.letters = letters;
        let (is_new, is_moving) = spark::with(number(texture), |spark| {
            let is_new = spark.look(look) | spark.turn_to(mood);
            if letters != before {
                // Taking something back is writing, too.
                spark.hear_letters(letters.abs_diff(before));
            }
            (is_new, spark.is_moving())
        })
        .unwrap_or_default();
        if is_new && let Err(error) = window.refresh_dynamic_texture(texture) {
            tracing::warn!(%error, "the assistant's icon could not be drawn again");
        }
        Shown { texture, is_moving }
    }
}

impl Drop for Light {
    fn drop(&mut self) {
        spark::take(number(self.texture));
        self.texture.remove();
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
}
