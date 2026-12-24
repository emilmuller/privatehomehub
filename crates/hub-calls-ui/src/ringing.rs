//! The small window that says who calls. It takes nothing away from whoever is typing: no keys and no focus.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{
    App, Bounds, Context, FontWeight, Hsla, Pixels, Role, SharedString, Subscription, WeakEntity, Window,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, hsla, point, px, size,
};
use hub_app::{Reveals, reveals};
use hub_calls::{CallView, Stage};
use hub_ui::{
    ActiveStyle, Avatar, FLOATING_SHADOW, Icon, Style, StyledText, floating_sheet, keep_on_top, remove_system_shadow,
    see_through,
};

use crate::{Calls, Other, window::waves};

const WIDTH: Pixels = px(400.);
const HEIGHT: Pixels = px(104.);
/// From the edges of the screen.
const AWAY: Pixels = px(8.);

pub const GREEN: Hsla = Hsla { h: 0.41, s: 0.62, l: 0.40, a: 1. };
pub const RED: Hsla = Hsla { h: 0.99, s: 0.68, l: 0.50, a: 1. };

pub fn open(calls: WeakEntity<Calls>, call: CallView, cx: &mut App) {
    cx.defer(move |cx| {
        let Ok((above, other)) = calls.read_with(cx, |calls, _| (calls.ringing.len(), calls.other(&call))) else {
            return;
        };
        let display = cx.primary_display();
        let screen = display.as_ref().map_or_else(Bounds::default, |display| display.visible_bounds());
        let whole = size(WIDTH + FLOATING_SHADOW * 2., HEIGHT + FLOATING_SHADOW * 2.);
        // A second one goes above the first.
        let height = whole.height * (above + 1) as f32;
        let origin = point(screen.right() - whole.width - AWAY, screen.bottom() - height - AWAY);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds { origin, size: whole })),
            titlebar: None,
            focus: false,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            display_id: display.map(|display| display.id()),
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let id = call.id;
        let opening = gpui_kit::open_window(options, cx, {
            let calls = calls.clone();
            move |window, cx| {
                remove_system_shadow(window);
                see_through(window, cx);
                keep_on_top(true, window);
                cx.new(|cx| Ringing { calls, call, other, _follows: Style::follow_system(window, cx) })
            }
        });
        cx.spawn(async move |cx| match opening.await {
            Ok((window, _)) => cx.update(|cx| {
                let rings = calls.update(cx, |calls, _| {
                    let rings = calls.call(id).is_some_and(|call| call.stage == Stage::Ringing);
                    if rings {
                        calls.ringing.push((id, window));
                    }
                    rings
                });
                if !rings.unwrap_or(false) {
                    let _ = window.update(cx, |_, window, _| window.remove_window());
                }
            }),
            Err(error) => tracing::error!(%error, "nobody sees that somebody calls"),
        })
        .detach();
    });
}

struct Ringing {
    calls: WeakEntity<Calls>,
    call: CallView,
    other: Other,
    _follows: [Subscription; 5],
}

impl Render for Ringing {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let other = self.other.clone();
        let kind = if self.call.video { "Video call" } else { "Voice call" };
        // In a group, the name matters more. What kind of call it is, the picture in front says.
        let mut words = other.group.clone().unwrap_or_else(|| kind.to_owned());
        let mut name = other.name.clone();
        let hides = reveals(cx) == Reveals::Nothing;
        if hides {
            (name, words) = ("Incoming call".into(), kind.to_owned());
        }
        let sign = Icon::Named(if self.call.video { "video-call" } else { "call" }).size(px(14.)).plain();
        let id = self.call.id;
        let answer = |video: bool| {
            cx.listener(move |this, _: &gpui_kit::ClickEvent, _, cx| {
                let _ = this.calls.update(cx, |calls, _| calls.caller.answer(id, video));
            })
        };
        let decline = cx.listener(move |this, _: &gpui_kit::ClickEvent, _, cx| {
            let _ = this.calls.update(cx, |calls, _| calls.caller.hang_up(id));
        });
        let radius = px(20.);
        let face = div()
            .relative()
            .flex_none()
            .size(px(56.))
            .child(waves("who-calls", px(56.), GREEN, Duration::from_millis(2600)))
            .child(div().relative().map(|this| {
                match hides {
                    true => this
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(56.))
                        .rounded_full()
                        .bg(GREEN)
                        .child(Icon::Named("call").size(px(26.)).plain().text_color(gpui_kit::white())),
                    false => this.child(Avatar::new(other.name).of(other.person).size(px(56.))),
                }
            }));
        div().size_full().p(FLOATING_SHADOW).font_family(style.text_font.clone()).child(
            div().relative().size_full().child(floating_sheet(radius)).child(
                div()
                    .relative()
                    .flex()
                    .size_full()
                    .items_center()
                    .gap(px(14.))
                    .pl(px(22.))
                    .pr(px(18.))
                    .child(face)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .text_body(&style)
                                    .text_size(px(16.))
                                    .line_height(px(24.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(c.text)
                                    .child(name),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(5.))
                                    .text_caption(&style)
                                    .text_color(c.text_secondary)
                                    .child(sign.text_color(c.text_secondary))
                                    .child(div().min_w_0().line_clamp(2).child(words)),
                            ),
                    )
                    .child(round("no", Icon::Named("hang-up"), "Decline", RED, px(42.)).on_click(decline))
                    .when(self.call.video, |this| {
                        let answer = answer(true);
                        this.child(
                            round("video", Icon::Named("video-call"), "Answer with video", GREEN, px(42.))
                                .on_click(answer),
                        )
                    })
                    .child({
                        let answer = answer(false);
                        round("yes", Icon::Named("call"), "Answer", GREEN, px(42.)).on_click(answer)
                    }),
            ),
        )
    }
}

/// A round button in one color.
pub fn round(
    id: &'static str,
    icon: Icon,
    name: impl Into<SharedString>,
    color: Hsla,
    width: Pixels,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let lighter = Hsla { l: color.l + 0.06, ..color };
    let darker = Hsla { l: color.l - 0.06, ..color };
    let white = hsla(0., 0., 1., 1.);
    let name = name.into();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(name.clone())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(width)
        .rounded_full()
        .cursor_pointer()
        .bg(color)
        .hover(|this| this.bg(lighter))
        .active(|this| this.bg(darker))
        .child(icon.size(width * 0.5).plain().text_color(white))
}
