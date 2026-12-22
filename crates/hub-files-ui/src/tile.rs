use gpui_kit::prelude::*;
use gpui_kit::{
    AnimationExt, App, Bounds, ClickEvent, Context, CursorStyle, Div, ElementId, Entity, Hsla, Pixels, Role,
    SpringAnimation, SpringConfig, Window, black, div, linear_color_stop, linear_gradient, px, transparent_black,
    white,
};
use hub_client::protocol::{Space, WallPhoto};
use hub_ui::{ActiveStyle, Icon};

use crate::{cover, motion::mix, pictures::Pictures};

pub const RADIUS: Pixels = px(10.);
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
) -> impl IntoElement {
    let style = cx.style();
    let (accent, on_accent) = (style.colors.accent, style.colors.on_accent);
    let id = ElementId::from(photo.id);
    let hovered = window.use_keyed_state((id.clone(), "hovered"), cx, |_, _: &mut Context<bool>| false);
    let is_hovered = *hovered.read(cx);
    let on_click = std::rc::Rc::new(on_click);
    let on_choose = on_click.clone();
    let (photo, pictures) = (photo.clone(), pictures.clone());

    div()
        .id(id.clone())
        .role(Role::Button)
        .aria_label(format!("Photo of {}", hub_app::words::ago(photo.taken_at)))
        .absolute()
        .left(place.origin.x)
        .top(place.origin.y)
        .w(place.size.width)
        .h(place.size.height)
        .cursor(CursorStyle::PointingHand)
        .on_hover(move |over, _, cx| {
            hovered.update(cx, |hovered, cx| {
                *hovered = *over;
                cx.notify();
            })
        })
        .on_click(move |event, window, cx| on_click(false, event, window, cx))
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
        .child(choose_button(id, being, is_hovered, (accent, on_accent), move |event, window, cx| {
            cx.stop_propagation();
            on_choose(true, event, window, cx);
        }))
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
                .child(icon.size(px(12.)).text_color(white()))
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
                    .when(self.photo.video, |this| {
                        let length = self.photo.seconds.map(length);
                        this.child(badge(Icon::Play).when_some(length, |this, length| {
                            this.w_auto().pl(px(7.)).pr(px(9.)).gap(px(4.)).child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(white())
                                    .child(length),
                            )
                        }))
                    })
                    .when(self.photo.space == Space::Private, |this| this.child(badge(Icon::Lock))),
            )
    }
}

/// How long a video is, the way players write it.
pub fn length(seconds: f32) -> String {
    let whole = seconds.round().max(1.) as u64;
    let (hours, minutes, seconds) = (whole / 3600, whole / 60 % 60, whole % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

fn choose_button(
    id: ElementId,
    being: Being,
    hovered: bool,
    (accent, on_accent): (Hsla, Hsla),
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let visible = being.chosen || being.choosing || hovered;
    let round: Div = div().flex().items_center().justify_center().size(px(22.)).rounded_full().border_2();
    div()
        .id((id, "choose"))
        .role(Role::CheckBox)
        .aria_label("Choose")
        .aria_selected(being.chosen)
        .absolute()
        .top_0()
        .left_0()
        .p(px(9.))
        .opacity(if visible { 1. } else { 0. })
        .on_click(on_click)
        .child(if being.chosen {
            round.bg(accent).border_color(white()).child(Icon::Check.size(px(12.)).text_color(on_accent))
        } else {
            round.border_color(Hsla { a: 0.9, ..white() }).bg(Hsla { a: 0.15, ..black() })
        })
}

#[cfg(test)]
mod tests {
    #[test]
    fn lengths_look_like_in_a_player() {
        assert_eq!([0.2, 34.4, 95., 3725.].map(super::length), ["0:01", "0:34", "1:35", "1:02:05"]);
    }
}
