//! The window of a call. Whoever is at the other end fills it, and everything else gets out of the way after a moment.

use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnimationExt, AnyElement, App, Bounds, ClickEvent, Context, Div, ElementId, Entity, FontWeight, Hsla,
    MouseMoveEvent, Pixels, Point, SharedString, Size, SpringAnimation, Subscription, WeakEntity, Window, WindowBounds,
    canvas, div, fill, hsla, linear_color_stop, linear_gradient, px, size,
};
use hub_app::{APP_ID, frame};
use hub_calls::{CallView, Caller, Ending, Place, Stage, Trouble, cameras, microphones, screens, speakers};
use hub_ui::{
    ActiveStyle, Avatar, CAN_STAY_ON_TOP, Icon, Picked, Sign, Style, StyledText, TitleBar, app_window_options,
    by_night, colors_of, keep_on_top, motion::GLIDE, open_menu, set_corner, smooth,
};

use crate::{
    Calls, Other,
    picture::{Fit, Moving},
    ringing::{RED, round},
    time,
};

/// How long the pointer rests before the buttons go away in front of a picture.
const REST: Duration = Duration::from_millis(2600);
/// How long it says that a call is over.
const GOODBYE: Duration = Duration::from_millis(1500);
/// The window when it is small and stays on top of everything else.
const SMALL: Size<Pixels> = size(px(340.), px(230.));
const LEAST: Size<Pixels> = size(px(280.), px(200.));

/// Opens the window for the call that is going on.
pub fn open(calls: WeakEntity<Calls>, video: bool, cx: &mut App) {
    let wanted = if video { size(px(1100.), px(700.)) } else { size(px(440.), px(600.)) };
    cx.defer(move |cx| {
        let screen = cx.primary_display().map_or_else(Bounds::default, |display| display.visible_bounds());
        let place = WindowBounds::Windowed(Bounds::centered_at(
            screen.center(),
            size(wanted.width.min(screen.size.width), wanted.height.min(screen.size.height)),
        ));
        let options = app_window_options("Call".into(), APP_ID, place, LEAST);
        let opening = gpui_kit::open_window(options, cx, {
            let calls = calls.clone();
            move |window, cx| cx.new(|cx| CallWindow::new(calls, window, cx))
        });
        cx.spawn(async move |cx| {
            let opened = opening.await;
            cx.update(|cx| {
                let still_needed = calls.update(cx, |calls, _| {
                    calls.is_opening = false;
                    calls.window = opened.as_ref().ok().map(|(window, _)| *window).filter(|_| calls.active().is_some());
                });
                match opened {
                    Ok((window, _)) => {
                        let _ = window.update(cx, |_, window, _| match still_needed {
                            Ok(()) => window.activate_window(),
                            Err(_) => window.remove_window(),
                        });
                    }
                    Err(error) => tracing::error!(%error, "a call has no window"),
                }
            });
        })
        .detach();
    });
}

struct CallWindow {
    calls: WeakEntity<Calls>,
    /// `None` only if somebody signed out while the window opened.
    seen: Option<Seen>,
    call: Option<CallView>,
    other: Other,
    /// What it says once the call is over.
    goodbye: Option<&'static str>,
    is_small: bool,
    /// How large the window was before it became small.
    before: Option<Size<Pixels>>,
    /// When and where the pointer moved last.
    moved: (Instant, Point<Pixels>),
    is_over_bar: bool,
    _follows: [Subscription; 5],
}

struct Seen {
    caller: Caller,
    mine: Entity<Moving>,
    camera: Entity<Moving>,
    screen: Entity<Moving>,
}

impl CallWindow {
    fn new(calls: WeakEntity<Calls>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let seen = calls.upgrade().map(|calls| {
            cx.observe_in(&calls, window, |this, calls, window, cx| this.look(&calls, window, cx)).detach();
            let caller = calls.read(cx).caller.clone();
            let moving = |place, window: &Window, cx: &mut Context<Self>| {
                let moving = Moving::new(&caller, place, window, cx);
                // When a picture comes or goes, everything finds another place.
                cx.observe(&moving, |_, _, cx| cx.notify()).detach();
                moving
            };
            let mine = moving(Place::Mine, window, cx);
            let camera = moving(Place::Camera, window, cx);
            let screen = moving(Place::Screen, window, cx);
            Seen { caller, mine, camera, screen }
        });
        cx.spawn(async move |this, cx| {
            // The time goes on, and the buttons go away.
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        })
        .detach();
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            let _ = this.update(cx, |this, _| this.hang_up());
            true
        });
        let mut this = Self {
            calls: calls.clone(),
            seen,
            call: None,
            other: Other::default(),
            goodbye: None,
            is_small: false,
            before: None,
            moved: (Instant::now(), Point::default()),
            is_over_bar: false,
            _follows: Style::follow_system(window, cx),
        };
        match calls.upgrade() {
            Some(calls) => this.look(&calls, window, cx),
            None => window.defer(cx, |window, _| window.remove_window()),
        }
        this
    }

    /// Takes over what is going on now.
    fn look(&mut self, calls: &Entity<Calls>, window: &mut Window, cx: &mut Context<Self>) {
        let calls = calls.read(cx);
        if let Some(call) = calls.active().filter(|_| self.goodbye.is_none()) {
            let (call, other) = (call.clone(), calls.other(call));
            if other != self.other {
                window.set_window_title(&other.name);
                set_corner(Sign::Face { name: other.name.clone().into(), person: other.person }, window, cx);
                self.other = other;
            }
            self.call = Some(call);
            return cx.notify();
        }
        let ending = calls.ending;
        let is_mine = self.call.as_ref().is_some_and(|call| call.is_mine);
        let words = match ending.filter(|_| is_mine) {
            Some(Ending::Missed) => "No answer",
            Some(Ending::Declined) => "Not now",
            Some(Ending::NoWay) => "No connection",
            _ => "Call ended",
        };
        if self.goodbye.replace(words).is_none() {
            cx.spawn_in(window, async move |_, cx| {
                cx.background_executor().timer(GOODBYE).await;
                let _ = cx.update(|window, _| window.remove_window());
            })
            .detach();
        }
        cx.notify();
    }

    fn hang_up(&mut self) {
        if let (Some(seen), Some(call)) = (&self.seen, &self.call) {
            seen.caller.hang_up(call.id);
        }
    }

    /// Small and on top of everything else, to do something else during a call, or as it was before.
    fn change_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.is_small = !self.is_small;
        if self.is_small {
            if window.is_fullscreen() {
                window.toggle_fullscreen();
            }
            self.before = Some(window.viewport_size());
            window.resize(SMALL);
        } else if let Some(before) = self.before.take() {
            window.resize(before);
        }
        keep_on_top(self.is_small, window);
        cx.notify();
    }

    fn share_screen(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(seen), Some(call)) = (&self.seen, &self.call) else { return };
        let caller = seen.caller.clone();
        if call.giving.screen {
            return caller.share_screen(None);
        }
        let all = cx.background_executor().spawn(async { screens() });
        cx.spawn_in(window, async move |_, cx| {
            let all = all.await;
            let _ = cx.update(|window, cx| match all.as_slice() {
                [only] => caller.share_screen(Some(only.id.clone())),
                _ => {
                    let options =
                        all.iter().map(|screen| Picked::from(screen.name.clone()).icon(Icon::Named("screen-share")));
                    let options = options.collect();
                    let pick = move |index: usize, _: &mut Window, _: &mut App| {
                        caller.share_screen(all.get(index).map(|screen| screen.id.clone()));
                    };
                    open_menu(at, options, pick, window, cx);
                }
            });
        })
        .detach();
    }

    /// Lets somebody choose the microphone, the speakers and the camera.
    fn choose_devices(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        // Only their names are asked for, which turns nothing on. It can take a moment.
        let all = cx.background_executor().spawn(async {
            let sound = |choice: hub_calls::Choice| (choice.id, choice.name, choice.is_usual);
            let microphones: Vec<_> = microphones().into_iter().map(sound).collect();
            let speakers: Vec<_> = speakers().into_iter().map(sound).collect();
            let cameras: Vec<_> = cameras().into_iter().map(|camera| (camera.id, camera.name, false)).collect();
            [(Part::Microphone, microphones), (Part::Speakers, speakers), (Part::Camera, cameras)]
        });
        let calls = self.calls.clone();
        cx.spawn_in(window, async move |_, cx| {
            let all = all.await;
            let _ = cx.update(|window, cx| {
                let Ok(used) = calls.read_with(cx, |calls, _| calls.devices.clone()) else { return };
                let mut options = Vec::new();
                let mut choices = Vec::new();
                for (part, devices) in all {
                    let used = match part {
                        Part::Microphone => &used.microphone,
                        Part::Speakers => &used.speakers,
                        Part::Camera => &used.camera,
                    };
                    for (turn, (id, name, is_usual)) in devices.into_iter().enumerate() {
                        let is_first = turn == 0 && part == Part::Camera;
                        let chosen = used.as_ref().map_or(is_usual || is_first, |used| *used == id);
                        let option = Picked::from(name).icon(part.icon()).chosen(chosen);
                        options.push(if turn == 0 && !choices.is_empty() { option.divided() } else { option });
                        choices.push((part, id));
                    }
                }
                let pick = move |index: usize, _: &mut Window, cx: &mut App| {
                    let Some((part, id)) = choices.get(index).cloned() else { return };
                    let _ = calls.update(cx, |calls, _| {
                        calls.use_devices(|devices| match part {
                            Part::Microphone => devices.microphone = Some(id),
                            Part::Speakers => devices.speakers = Some(id),
                            Part::Camera => devices.camera = Some(id),
                        });
                    });
                };
                open_menu(at, options, pick, window, cx);
            });
        })
        .detach();
    }

    fn words(&self) -> SharedString {
        if let Some(goodbye) = self.goodbye {
            return goodbye.into();
        }
        match self.call.as_ref() {
            None => "".into(),
            Some(call) if call.interrupted => "Looking for a better connection".into(),
            Some(call) => match call.stage {
                Stage::Calling | Stage::Ringing => "Calling".into(),
                Stage::Connecting => "Connecting".into(),
                Stage::Talking { since } => time(since.elapsed()).into(),
            },
        }
    }

    fn bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (seen, call) = (self.seen.as_ref()?, self.call.as_ref()?);
        let width = px(if self.is_small { 34. } else { 48. });
        let giving = call.giving;
        let glass = hsla(0., 0., 1., 0.16);
        // What is off is white, so that nobody talks for long without being heard.
        let toggle = |id, on: bool, icons: (&'static str, &'static str), names: (&'static str, &'static str)| {
            let (icon, name) = if on { (icons.0, names.0) } else { (icons.1, names.1) };
            match on {
                true => round(id, Icon::Named(icon), name, glass, width),
                false => {
                    let dark = Icon::Named(icon).size(width * 0.5).plain().text_color(hsla(0.62, 0.3, 0.16, 1.));
                    round_with(id, dark, name, hsla(0., 0., 0.94, 1.), width)
                }
            }
        };
        let (speaks, films) = (seen.caller.clone(), seen.caller.clone());
        let mic = toggle(
            "microphone",
            giving.voice,
            ("mic-on", "mic-off"),
            ("Turn the microphone off", "Turn the microphone on"),
        )
        .on_click(move |_, _, _| speaks.speak(!giving.voice));
        let camera =
            toggle("camera", giving.camera, ("video-call", "video-off"), ("Turn the camera off", "Turn the camera on"))
                .on_click(move |_, _, _| films.film(!giving.camera));
        let share_color = if giving.screen { cx.style().colors.accent } else { glass };
        let share_name = if giving.screen { "Stop sharing the screen" } else { "Share the screen" };
        let share = round("screen", Icon::Named("screen-share"), share_name, share_color, width).on_click(
            cx.listener(|this, event: &ClickEvent, window, cx| this.share_screen(event.position(), window, cx)),
        );
        let devices = round("devices", Icon::Named("properties"), "Microphone, speakers and camera", glass, width)
            .on_click(
                cx.listener(|this, event: &ClickEvent, window, cx| this.choose_devices(event.position(), window, cx)),
            );
        let hang_up = round("hang-up", Icon::Named("hang-up"), "Hang up", RED, width).on_click(cx.listener(
            |this, _, window, _| {
                this.hang_up();
                window.remove_window();
            },
        ));
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(if self.is_small { 7. } else { 12. }))
                .p(px(if self.is_small { 6. } else { 9. }))
                .rounded_full()
                .bg(hsla(0.62, 0.25, 0.09, 0.72))
                .border_1()
                .border_color(hsla(0., 0., 1., 0.1))
                .child(mic)
                .child(camera)
                .when(!self.is_small, |this| this.child(share).child(devices))
                .child(hang_up),
        )
    }

    /// Whoever cannot be seen: their face, large, and rings around it while it rings.
    fn face(&self, wide: Pixels) -> Div {
        let calling = self.goodbye.is_none()
            && self.call.as_ref().is_some_and(|call| !matches!(call.stage, Stage::Talking { .. }));
        div()
            .relative()
            .flex_none()
            .size(wide)
            .when(calling, |this| this.child(waves("calling", wide, gpui_kit::white(), Duration::from_millis(3200))))
            .child(div().relative().child(Avatar::new(self.other.name.clone()).of(self.other.person).size(wide)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Microphone,
    Speakers,
    Camera,
}

impl Part {
    fn icon(self) -> Icon {
        Icon::Named(match self {
            Self::Microphone => "mic-on",
            Self::Speakers => "volume",
            Self::Camera => "video-call",
        })
    }
}

fn round_with(
    id: &'static str,
    inside: impl IntoElement,
    name: &'static str,
    color: Hsla,
    width: Pixels,
) -> gpui_kit::Stateful<Div> {
    div()
        .id(id)
        .role(gpui_kit::Role::Button)
        .aria_label(name)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(width)
        .rounded_full()
        .cursor_pointer()
        .bg(color)
        .hover(|this| this.bg(gpui_kit::white()))
        .child(inside)
}

fn trouble_in_words(trouble: Trouble) -> &'static str {
    match trouble {
        Trouble::NoMicrophone => "There is no microphone, so nobody hears you",
        Trouble::MicrophoneNotAllowed => "Windows keeps this app from using the microphone. Allow it in its settings",
        Trouble::NoSpeakers => "There are no speakers, so you hear nothing",
        Trouble::NoCamera => "The camera cannot be used. Maybe another app has it",
        Trouble::CameraNotAllowed => "Windows keeps this app from using the camera. Allow it in its settings",
        Trouble::NoScreen => "This screen cannot be shared",
    }
}

/// Rings that go out from a face.
pub fn waves(id: &'static str, wide: Pixels, color: Hsla, each: Duration) -> impl IntoElement {
    use gpui_kit::Animation;
    let ring = move |turn: f32| {
        let grown = wide * (1. + 0.62 * turn);
        div()
            .absolute()
            .left((wide - grown) / 2.)
            .top((wide - grown) / 2.)
            .size(grown)
            .rounded_full()
            .bg(color.opacity(0.26 * (1. - turn).powi(2)))
    };
    div().absolute().inset_0().with_animation(ElementId::from(id), Animation::new(each).repeat(), move |this, t| {
        this.child(ring(t)).child(ring((t + 0.5).fract()))
    })
}

/// Colors that suit a face, as if a light behind it had them.
fn backdrop(name: &str) -> impl IntoElement + use<> {
    let (light, deep) = colors_of(name);
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let top = Hsla { l: 0.24, s: light.s * 0.9, ..light };
            let bottom = Hsla { l: 0.07, s: deep.s * 0.8, ..deep };
            let colors = linear_gradient(170., linear_color_stop(top, 0.), linear_color_stop(bottom, 1.));
            window.paint_quad(fill(bounds, colors));
        },
    )
    .absolute()
    .inset_0()
}

impl Render for CallWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = window.viewport_size();
        let (screen, camera, mine) = match self.seen.as_ref().filter(|_| self.goodbye.is_none()) {
            Some(seen) => {
                let screen = seen.screen.read(cx).view(Fit::Whole).map(IntoElement::into_any_element);
                let camera = seen.camera.read(cx).view(Fit::Fill).map(IntoElement::into_any_element);
                let mine = seen.mine.read(cx).view(Fit::Fill).map(IntoElement::into_any_element);
                (screen, camera, mine)
            }
            None => (None, None, None),
        };
        let (main, beside): (Option<AnyElement>, _) = if screen.is_some() { (screen, camera) } else { (camera, None) };
        let has_picture = main.is_some();
        let shows = !has_picture
            || self.is_over_bar
            || self.moved.0.elapsed() < REST
            || self.call.as_ref().is_some_and(|call| call.interrupted);
        let trouble: Vec<Trouble> =
            self.call.iter().flat_map(|call| call.trouble.clone()).filter(|_| self.goodbye.is_none()).collect();
        let is_small = self.is_small;
        // A picture of one's own is a quarter as wide as the window, within reason.
        let tile = |ratio: f32| {
            let wide = (view.width * ratio).clamp(px(92.), px(260.));
            size(wide, wide * (9. / 16.))
        };
        let words = self.words();

        by_night(cx, |cx| {
            let style = cx.style();
            let c = &style.colors;
            let name = SharedString::from(self.other.name.clone());
            let change = if is_small { "Back to the large window" } else { "Small, on top of everything else" };
            let tools = div().relative().occlude().flex().flex_none().pr(px(6.)).when(CAN_STAY_ON_TOP, |this| {
                let icon = Icon::Named(if is_small { "screen-large" } else { "screen-small" }).size(px(16.)).plain();
                this.child(
                    div()
                        .id("size")
                        .role(gpui_kit::Role::Button)
                        .aria_label(change)
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(32.))
                        .rounded(px(7.))
                        .hover(|this| this.bg(hsla(0., 0., 1., 0.14)))
                        .on_click(cx.listener(|this, _, window, cx| this.change_size(window, cx)))
                        .child(icon.text_color(gpui_kit::white())),
                )
            });
            let title = div()
                .flex()
                .size_full()
                .items_center()
                .gap(px(9.))
                .pl(px(14.))
                .child(div().flex().flex_1().min_w_0().items_baseline().gap(px(9.)).when(has_picture, |this| {
                    this.child(div().truncate().text_strong(&style).text_color(c.text).child(name.clone()))
                        .child(div().flex_none().text_caption(&style).text_color(c.text_secondary).child(words.clone()))
                }))
                .child(tools);
            let middle = (!has_picture).then(|| {
                let wide = (view.width.min(view.height) * 0.34).clamp(px(56.), px(168.));
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .pb(px(if is_small { 34. } else { 60. }))
                    .child(self.face(wide))
                    .child(
                        div()
                            .mt(px(if is_small { 8. } else { 26. }))
                            .max_w_full()
                            .px(px(20.))
                            .truncate()
                            .text_size(px(if is_small { 15. } else { 26. }))
                            .line_height(px(if is_small { 20. } else { 34. }))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.text)
                            .child(name),
                    )
                    .child(div().text_body(&style).text_color(c.text_secondary).child(words))
            });
            let shade = |up: bool| {
                let dark = linear_gradient(
                    if up { 0. } else { 180. },
                    linear_color_stop(hsla(0., 0., 0., 0.62), 0.),
                    linear_color_stop(gpui_kit::transparent_black(), 1.),
                );
                let shade = div().absolute().left_0().right_0().bg(dark);
                if up { shade.bottom_0().h(px(130.)) } else { shade.top_0().h(px(84.)) }
            };
            let framed = |id: &'static str, picture: AnyElement, space: Size<Pixels>| {
                div()
                    .id(id)
                    .absolute()
                    .w(space.width)
                    .h(space.height)
                    .bg(hsla(0., 0., 0.08, 1.))
                    .child(picture)
                    .child(div().absolute().inset_0().border_1().border_color(hsla(0., 0., 1., 0.28)))
            };
            let troubles = trouble.into_iter().map(|trouble| {
                div()
                    .pb(px(10.))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .px(px(14.))
                            .py(px(8.))
                            .rounded(px(10.))
                            .bg(c.flyout)
                            .text_body(&style)
                            .text_color(c.text)
                            .child(trouble_in_words(trouble)),
                    )
                    .into_any_element()
            });
            let bottom = div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(px(if is_small { 10. } else { 22. }))
                .flex()
                .flex_col()
                .child(smooth("troubles").children(troubles.filter(|_| !is_small)))
                .children(self.bar(cx).filter(|_| self.goodbye.is_none()).map(|bar| {
                    let over = cx.listener(|this, over: &bool, _, cx| {
                        this.is_over_bar = *over;
                        cx.notify();
                    });
                    div().flex().justify_center().child(div().id("bar").occlude().on_hover(over).child(bar))
                }));
            // Out of the way of the buttons while they are there.
            let above = px(if !shows {
                14.
            } else if is_small {
                62.
            } else {
                24.
            });
            let content = div()
                .id("call")
                .relative()
                .size_full()
                .overflow_hidden()
                .bg(hsla(0., 0., 0.04, 1.))
                .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                    // Windows also says so when something under a pointer that rests has changed.
                    if event.position != this.moved.1 {
                        let was_away = this.moved.0.elapsed() >= REST;
                        this.moved = (Instant::now(), event.position);
                        if was_away {
                            cx.notify();
                        }
                    }
                }))
                .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                    if event.click_count() == 2 {
                        if this.is_small { this.change_size(window, cx) } else { window.toggle_fullscreen() }
                    }
                }))
                .when(!has_picture, |this| this.child(backdrop(&self.other.name)))
                .children(main)
                .children(middle)
                .children(beside.filter(|_| !is_small).map(|picture| {
                    let space = tile(0.2);
                    framed("beside", picture, space).right(px(16.)).top(px(if shows { 58. } else { 16. }))
                }))
                .children(mine.map(|picture| {
                    let space = tile(if is_small { 0.28 } else { 0.22 });
                    framed("mine", picture, space).right(px(if is_small { 10. } else { 16. })).bottom(above)
                }))
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .when(has_picture, |this| this.child(shade(false)).child(shade(true)))
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .right_0()
                                .child(TitleBar::new().in_the_dark().child(title)),
                        )
                        .child(bottom)
                        .with_spring(
                            "tools",
                            SpringAnimation::new(GLIDE).to(if shows { 1.0_f32 } else { 0. }),
                            |this, t| this.opacity(t.clamp(0., 1.)),
                        ),
                );
            frame(content, window, cx)
        })
    }
}
