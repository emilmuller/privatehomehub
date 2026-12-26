use gpui_kit::prelude::*;
use gpui_kit::{
    AnimationExt, App, Bounds, ClickEvent, Context, CursorStyle, ElementId, Entity, Hsla, Pixels, Role,
    SpringAnimation, SpringConfig, Window, black, div, linear_color_stop, linear_gradient, px, transparent_black,
    white,
};
use hub_app::seen_by_icon;
use hub_client::protocol::{Audience, WallPhoto};
use hub_ui::{ActiveStyle, Icon, StyledText, choose_button, motion::mix, ring_inside};

use crate::{cover, pictures::Pictures};

pub const RADIUS: Pixels = px(4.);
/// Quick, and without swinging.
const LIFT: SpringConfig = SpringConfig::new(420., 36., 1.);

/// What a photo on the wall is up to.
#[derive(Clone, Copy, Default)]
pub struct Being {
    pub chosen: bool,
    /// Others are chosen, so a click chooses this one too.
    pub choosing: bool,
    /// It is open at the moment and has left its place.
    pub away: bool,
    /// The keyboard is on it.
    pub at: bool,
}

/// A photo on the wall. `on_click` also says whether the round button in the corner was meant.
pub fn tile(
    photo: &WallPhoto,
    place: Bounds<Pixels>,
    being: Being,
    pictures: &Entity<Pictures>,
    on_click: impl Fn(bool, &ClickEvent, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let on_click = std::rc::Rc::new(on_click);
    let on_choose = on_click.clone();
    let open = move |event: &ClickEvent, window: &mut Window, cx: &mut App| on_click(false, event, window, cx);
    let (tile, is_hovered) = lifted(photo, place, being, pictures, open, window, cx);
    tile.child(choose_button(
        photo.id.into(),
        being.chosen,
        being.chosen || being.choosing || is_hovered,
        (Hsla { a: 0.9, ..white() }, Hsla { a: 0.15, ..black() }),
        move |event, window, cx| {
            cx.stop_propagation();
            on_choose(true, event, window, cx);
        },
        cx,
    ))
}

/// The same where photos are only looked at.
pub fn plain_tile(
    photo: &WallPhoto,
    place: Bounds<Pixels>,
    pictures: &Entity<Pictures>,
    open: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let open = move |_: &ClickEvent, window: &mut Window, cx: &mut App| open(window, cx);
    lifted(photo, place, Being::default(), pictures, open, window, cx).0
}

/// A photo that comes a little closer under the pointer, and whether that is there.
fn lifted(
    photo: &WallPhoto,
    place: Bounds<Pixels>,
    being: Being,
    pictures: &Entity<Pictures>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> (gpui_kit::Stateful<gpui_kit::Div>, bool) {
    let accent = cx.style().colors.accent;
    let id = ElementId::from(photo.id);
    let hovered = window.use_keyed_state((id.clone(), "hovered"), cx, |_, _: &mut Context<bool>| false);
    let is_hovered = *hovered.read(cx);
    let (moves, id_of_photo, shown_by) = (photo.moves, photo.id, pictures.clone());
    let longest = place.size.width.max(place.size.height).as_f32();
    let (photo, pictures) = (photo.clone(), pictures.clone());

    let tile = div()
        .id(id.clone())
        .role(Role::Button)
        .aria_label(format!("Photo of {}", hub_app::words::ago(photo.taken_at)))
        .absolute()
        .left(place.origin.x)
        .top(place.origin.y)
        .w(place.size.width)
        .h(place.size.height)
        .cursor(CursorStyle::PointingHand)
        .on_hover(move |over, window, cx| {
            if moves && !cx.reduce_motion() {
                shown_by.update(cx, |pictures, cx| match over {
                    true => pictures.play(id_of_photo, (longest * window.scale_factor()) as u32, false, cx),
                    false => pictures.rest(id_of_photo, cx),
                });
            }
            hovered.update(cx, |hovered, cx| {
                *hovered = *over;
                cx.notify();
            })
        })
        .on_click(on_click)
        .when(being.away, |this| this.opacity(0.))
        // The spring adds what it holds last, so it gets a layer of its own below the button.
        .child(div().absolute().inset_0().with_spring(
            (id.clone(), "chosen"),
            SpringAnimation::new(LIFT).to(f32::from(being.chosen)),
            {
                let id = id.clone();
                move |this, chosen| {
                    let inset = px(10. * chosen.clamp(0., 1.));
                    this.when(chosen > 0.01, |this| {
                        this.rounded(RADIUS).bg(Hsla { a: 0.22 * chosen.min(1.), ..accent })
                    })
                    .child(div().absolute().inset(inset).with_spring(
                        (id.clone(), "lift"),
                        SpringAnimation::new(LIFT).to(f32::from(is_hovered)),
                        move |this, lift| this.child(Inside { photo, pictures, lift }),
                    ))
                }
            },
        ))
        .when(being.at, |this| this.child(ring_inside(RADIUS, cx)));
    (tile, is_hovered)
}

/// Drawn last, so that it can use the value of the spring.
#[derive(IntoElement)]
struct Inside {
    photo: WallPhoto,
    pictures: Entity<Pictures>,
    lift: f32,
}

impl RenderOnce for Inside {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let badge = |icon: Icon| {
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(24.))
                .rounded_full()
                .bg(Hsla { a: 0.62, ..black() })
                .child(icon.size(px(12.)).plain().text_color(white()))
        };
        let style = cx.style();
        let with_words = |icon: Icon, words: String| {
            badge(icon).w_auto().pl(px(7.)).pr(px(9.)).gap(px(4.)).child(
                div().text_fine(&style).font_weight(gpui_kit::FontWeight::SEMIBOLD).text_color(white()).child(words),
            )
        };
        div()
            .size_full()
            .child(cover::photo(&self.photo, false, RADIUS, mix(1., 1.045, self.lift), &self.pictures, window, cx))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(64.))
                    .rounded_t(RADIUS)
                    .opacity(self.lift.clamp(0., 1.))
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(Hsla { a: 0.42, ..black() }, 0.),
                        linear_color_stop(transparent_black(), 1.),
                    )),
            )
            .child(
                div()
                    .absolute()
                    .right(px(8.))
                    .bottom(px(8.))
                    .flex()
                    .gap(px(4.))
                    .when(self.photo.moves, |this| this.child(badge(Icon::Named("live-photo"))))
                    .when(self.photo.alike > 0, |this| {
                        this.child(with_words(Icon::Named("copy"), (self.photo.alike + 1).to_string()))
                    })
                    .when(self.photo.video, |this| {
                        let length = self.photo.seconds.map(hub_app::words::length);
                        this.child(match length {
                            Some(length) => with_words(Icon::Play, length.to_string()),
                            None => badge(Icon::Play),
                        })
                    })
                    .when(self.photo.space != Audience::Home, |this| this.child(badge(seen_by_icon(self.photo.space)))),
            )
    }
}
