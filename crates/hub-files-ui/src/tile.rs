use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnimationExt, AnyElement, App, Bounds, ClickEvent, Context, CursorStyle, ElementId, Entity, Hsla, Pixels, Point,
    Role, Size, SpringAnimation, SpringConfig, Window, black, div, linear_color_stop, linear_gradient, px,
    transparent_black, white,
};
use hub_app::seen_by_icon;
use hub_client::protocol::{Audience, WallPhoto};
use hub_ui::{ActiveStyle, Alone, Does, Icon, StyledText, alone, choose_button, motion::mix, ring_inside};

use crate::{cover, pictures::Pictures};

pub const RADIUS: Pixels = px(4.);
/// Quick, and without swinging.
const LIFT: SpringConfig = SpringConfig::new(420., 36., 1.);

/// What a photo on the wall is up to.
#[derive(Clone, Copy, PartialEq, Default)]
pub struct Being {
    pub chosen: bool,
    /// Others are chosen, so a click chooses this one too.
    pub choosing: bool,
    /// It is open at the moment and has left its place.
    pub away: bool,
    /// The keyboard is on it.
    pub at: bool,
}

/// What to do on a click, and whether the round button in the corner was meant.
type OnClick = dyn Fn(bool, &ClickEvent, &mut Window, &mut App);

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
    let on_choose: Rc<OnClick> = Rc::new(on_click);
    let on_click = on_choose.clone();
    let on_click = move |event: &ClickEvent, window: &mut Window, cx: &mut App| on_click(false, event, window, cx);
    let (photo, pictures) = (photo.clone(), pictures.clone());
    Lifted { photo, being, pictures, size: place.size, on_choose: Some(on_choose.into()) }
        .at(place.origin, window, cx)
        .on_click(on_click)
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
    let (photo, pictures) = (photo.clone(), pictures.clone());
    Lifted { photo, being: Being::default(), pictures, size: place.size, on_choose: None }
        .at(place.origin, window, cx)
        .on_click(move |_, window, cx| open(window, cx))
}

/// A photo that comes a little closer under the pointer. It does so on its own, because there are many beside it.
#[derive(PartialEq)]
struct Lifted {
    photo: WallPhoto,
    size: Size<Pixels>,
    being: Being,
    pictures: Entity<Pictures>,
    /// There is a round button in the corner for this.
    on_choose: Option<Does<OnClick>>,
}

impl Lifted {
    fn at(self, origin: Point<Pixels>, window: &mut Window, cx: &mut App) -> gpui_kit::Stateful<gpui_kit::Div> {
        let id = ElementId::from(self.photo.id);
        div()
            .id(id.clone())
            .role(Role::Button)
            .aria_label(format!("Photo of {}", hub_app::words::ago(self.photo.taken_at)))
            .absolute()
            .left(origin.x)
            .top(origin.y)
            .w(self.size.width)
            .h(self.size.height)
            .cursor(CursorStyle::PointingHand)
            .when(self.being.away, |this| this.opacity(0.))
            .child(alone((id, "lifted"), self, window, cx, Self::draw))
    }

    fn draw(this: &mut Alone<Self>, window: &mut Window, cx: &mut Context<Alone<Self>>) -> AnyElement {
        let Self { photo, size, being, pictures, on_choose } = &this.given;
        let (accent, being) = (cx.style().colors.accent, *being);
        let hovered = window.use_keyed_state("hovered", cx, |_, _: &mut Context<bool>| false);
        let is_hovered = *hovered.read(cx);
        let (moves, id, shown_by) = (photo.moves, photo.id, pictures.clone());
        let longest = size.width.max(size.height).as_f32();
        let choose = on_choose.is_some().then(|| {
            let colors = (Hsla { a: 0.9, ..white() }, Hsla { a: 0.15, ..black() });
            let is_shown = being.chosen || being.choosing || is_hovered;
            let this = cx.weak_entity();
            let on_click = move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
                cx.stop_propagation();
                let on_choose = this.read_with(cx, |this, _| this.given.on_choose.clone());
                if let Ok(Some(on_choose)) = on_choose {
                    on_choose(true, event, window, cx);
                }
            };
            choose_button(id.into(), being.chosen, is_shown, colors, on_click, cx)
        });
        let (photo, pictures) = (photo.clone(), pictures.clone());
        div()
            .id("lifted")
            .relative()
            .size_full()
            .on_hover(move |over, window, cx| {
                if moves && !cx.reduce_motion() {
                    shown_by.update(cx, |pictures, cx| match over {
                        true => pictures.play(id, (longest * window.scale_factor()) as u32, false, cx),
                        false => pictures.rest(id, cx),
                    });
                }
                hovered.update(cx, |hovered, cx| {
                    *hovered = *over;
                    cx.notify();
                })
            })
            .child(div().absolute().inset_0().with_spring(
                "chosen",
                SpringAnimation::new(LIFT).to(f32::from(being.chosen)),
                move |this, chosen| {
                    let inset = px(10. * chosen.clamp(0., 1.));
                    this.when(chosen > 0.01, |this| {
                        this.rounded(RADIUS).bg(Hsla { a: 0.22 * chosen.min(1.), ..accent })
                    })
                    .child(div().absolute().inset(inset).with_spring(
                        "lift",
                        SpringAnimation::new(LIFT).to(f32::from(is_hovered)),
                        move |this, lift| this.child(Inside { photo, pictures, lift }),
                    ))
                },
            ))
            .when(being.at, |this| this.child(ring_inside(RADIUS, cx)))
            .children(choose)
            .into_any_element()
    }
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
