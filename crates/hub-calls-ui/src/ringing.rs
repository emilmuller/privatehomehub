//! The small window that says who calls, in the corner of the screen. It takes nothing away from whoever is typing: no
//! keys and no focus.

use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, Bounds, Context, Div, FontWeight, Hsla, Pixels, Role, SharedString, Subscription,
    WeakEntity, Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, div, hsla, point, px,
    size,
};
use hub_app::{Reveals, reveals};
use hub_calls::{CallView, Stage};
use hub_ui::{
    ActiveStyle, Avatar, FLOATING_SHADOW, Icon, Style, StyledText, floating_sheet, keep_on_top, pt,
    remove_system_shadow, see_through, window_options,
};

use crate::{Calls, Other, window::waves};

const WIDTH: Pixels = px(400.);
const HEIGHT: Pixels = px(104.);
/// From the edges of the screen.
const AWAY: Pixels = px(8.);

pub const GREEN: Hsla = Hsla { h: 0.41, s: 0.62, l: 0.40, a: 1. };
pub const RED: Hsla = Hsla { h: 0.99, s: 0.68, l: 0.50, a: 1. };

/// Opens a small window in the corner of the screen, above as many others as there are. `keep` hears of it once it is
/// there, and says whether it is still wanted.
pub fn open_in_corner<V: Render>(
    above: usize,
    make: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
    keep: impl FnOnce(AnyWindowHandle, &mut App) -> bool + 'static,
    cx: &mut App,
) {
    let display = cx.primary_display();
    let screen = display.as_ref().map_or_else(Bounds::default, |display| display.visible_bounds());
    let whole = size(WIDTH + FLOATING_SHADOW * 2., HEIGHT + FLOATING_SHADOW * 2.);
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
        ..window_options()
    };
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        remove_system_shadow(window);
        see_through(window, cx);
        keep_on_top(true, window);
        cx.new(|cx| make(window, cx))
    });
    cx.spawn(async move |cx| match opening.await {
        Ok((window, _)) => cx.update(|cx| {
            if !keep(window, cx) {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
        }),
        Err(error) => tracing::error!(%error, "nobody sees who is there"),
    })
    .detach();
}

pub fn open(calls: WeakEntity<Calls>, call: CallView, cx: &mut App) {
    cx.defer(move |cx| {
        let Ok((above, other)) = calls.read_with(cx, |calls, _| (calls.in_corner(), calls.other(&call))) else {
            return;
        };
        let (id, rings) = (call.id, calls.clone());
        let keep = move |window: AnyWindowHandle, cx: &mut App| {
            let still = rings.update(cx, |calls, _| {
                let still = calls.call(id).is_some_and(|call| call.stage == Stage::Ringing);
                if still {
                    calls.ringing.push((id, window));
                }
                still
            });
            still.unwrap_or(false)
        };
        let make = |window: &mut Window, cx: &mut Context<Ringing>| Ringing {
            calls,
            call,
            other,
            _follows: Style::follow_system(window, cx),
        };
        open_in_corner(above, make, keep, cx);
    });
}

/// What is in such a window: a face, who that is, and what to do.
pub fn in_corner(face: impl IntoElement, name: String, words: impl IntoElement, buttons: AnyElement, cx: &App) -> Div {
    let style = cx.style();
    let c = &style.colors;
    let name = div()
        .truncate()
        .text_body(&style)
        .text_size(pt(16.))
        .line_height(pt(24.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c.text)
        .child(name);
    let content = div()
        .relative()
        .flex()
        .size_full()
        .items_center()
        .gap(px(14.))
        .pl(px(22.))
        .pr(px(18.))
        .child(face)
        .child(div().flex_1().min_w_0().child(name).child(words))
        .child(buttons);
    let sheet = div().relative().size_full().child(floating_sheet(px(20.))).child(content);
    div().size_full().p(FLOATING_SHADOW).font_family(style.text_font.clone()).child(sheet)
}

/// Instead of a face, while the screen may not say who it is.
pub fn nobody(icon: Icon, width: Pixels) -> Div {
    let icon = icon.size(width * 0.46).plain().text_color(gpui_kit::white());
    div().flex().flex_none().items_center().justify_center().size(width).rounded_full().bg(GREEN).child(icon)
}

struct Ringing {
    calls: WeakEntity<Calls>,
    call: CallView,
    other: Other,
    _follows: [Subscription; 6],
}

impl Render for Ringing {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = cx.style();
        let c = &style.colors;
        let other = self.other.clone();
        let kind = if self.call.video { "Video call" } else { "Voice call" };
        // In a group, the name matters more. What kind of call it is, the picture in front says.
        let mut words = other.group.clone().map_or_else(|| kind.to_owned(), |(_, title)| title);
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
        let picture = match hides {
            true => nobody(Icon::Named("call"), px(56.)).into_any_element(),
            false => Avatar::new(other.name).of(other.person).size(px(56.)).into_any_element(),
        };
        let face = div()
            .relative()
            .flex_none()
            .size(px(56.))
            .child(waves(px(56.), GREEN, Duration::from_millis(2600)))
            .child(div().relative().child(picture));
        let words = div()
            .flex()
            .gap(px(5.))
            .text_caption(&style)
            .text_color(c.text_secondary)
            .child(sign.text_color(c.text_secondary))
            .child(div().min_w_0().line_clamp(2).child(words));
        let with_video = self.call.video.then(|| {
            round("video", Icon::Named("video-call"), "Answer with video", GREEN, px(42.)).on_click(answer(true))
        });
        let buttons = div()
            .flex()
            .flex_none()
            .gap(px(14.))
            .child(round("no", Icon::Named("hang-up"), "Decline", RED, px(42.)).on_click(decline))
            .children(with_video)
            .child(round("yes", Icon::Named("call"), "Answer", GREEN, px(42.)).on_click(answer(false)));
        in_corner(face, name, words, buttons.into_any_element(), cx)
    }
}

/// A round button in one color.
pub fn round(
    id: &'static str,
    icon: Icon,
    name: impl Into<SharedString>,
    color: Hsla,
    width: Pixels,
) -> gpui_kit::Stateful<Div> {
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
        .bg(color)
        .hover(|this| this.bg(lighter))
        .active(|this| this.bg(darker))
        .child(icon.size(width * 0.5).plain().text_color(white))
}
