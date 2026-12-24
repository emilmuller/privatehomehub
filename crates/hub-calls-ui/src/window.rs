//! The window of a call. Whoever is at the other end fills it, and everything else gets out of the way after a moment.

use std::time::{Duration, Instant};

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnimationExt, AnyElement, AnyView, App, Bounds, ClickEvent, Context, Div, ElementId, Entity, FocusHandle,
    FontWeight, Hsla, KeyBinding, KeyDownEvent, KeyUpEvent, MouseMoveEvent, Pixels, Point, SharedString, Size,
    SpringAnimation, Subscription, WeakEntity, Window, WindowBounds, actions, canvas, div, fill, hsla,
    linear_color_stop, linear_gradient, point, px, size,
};
use hub_app::{app_id, plain_frame};
use hub_calls::{CallView, Caller, Ending, Giving, Person, Place, Stage, Trouble, cameras, microphones, speakers};
use hub_ui::{
    ActiveStyle, Avatar, Button, CAN_STAY_ON_TOP, Icon, Picked, Sign, Style, StyledText, TitleBar, app_window_options,
    by_night, colors_of, keep_on_top, motion::GLIDE, open_menu, set_corner, smooth,
};
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

use crate::{
    Calls, Other,
    effects::open_effects,
    grid::{beside_screen, grid},
    picture::{Fit, Moving},
    reactions::{Flight, HAND, choice, hand_sign},
    ringing::{GREEN, RED, round},
    share::open_share,
    time,
};

/// How long the pointer rests before the buttons go away in front of a picture.
const REST: Duration = Duration::from_millis(2600);
/// Whoever comes into a call hears a moment later who else is there.
const MEETING: Duration = Duration::from_millis(1500);
/// How long it says that a call is over.
const GOODBYE: Duration = Duration::from_millis(1500);
/// The window when it is small and stays on top of everything else.
const SMALL: Size<Pixels> = size(px(340.), px(230.));
const LEAST: Size<Pixels> = size(px(280.), px(200.));

/// How round the corners of one's own picture are.
const MIRROR_RADIUS: Pixels = px(12.);

/// What is behind everything.
const BEHIND: Hsla = Hsla { h: 0., s: 0., l: 0.04, a: 1. };

actions!(call, [TurnMicrophone, TurnCamera, RaiseHand]);

const KEYS: &str = "Call";

/// The same keys as in Google Meet.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("secondary-d", TurnMicrophone, Some(KEYS)),
        KeyBinding::new("secondary-e", TurnCamera, Some(KEYS)),
        KeyBinding::new("secondary-alt-h", RaiseHand, Some(KEYS)),
    ]);
}

/// How a shortcut is written on this system.
fn keys(letter: &str) -> String {
    if cfg!(target_os = "macos") { format!("⌘{letter}") } else { format!("Ctrl+{letter}") }
}

/// Opens the window for the call that is going on.
pub fn open(calls: WeakEntity<Calls>, video: bool, cx: &mut App) {
    let wanted = if video { size(px(1100.), px(700.)) } else { size(px(440.), px(600.)) };
    cx.defer(move |cx| {
        let screen = cx.primary_display().map_or_else(Bounds::default, |display| display.visible_bounds());
        let place = WindowBounds::Windowed(Bounds::centered_at(
            screen.center(),
            size(wanted.width.min(screen.size.width), wanted.height.min(screen.size.height)),
        ));
        let options = app_window_options("Call".into(), app_id(), place, LEAST);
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
    /// Who else is in the call, and in a group everybody who may come.
    people: Vec<(Person, Other)>,
    invited: Vec<Other>,
    /// What it says once the call is over.
    goodbye: Option<&'static str>,
    is_small: bool,
    /// How large the window was before it became small.
    before: Option<Size<Pixels>>,
    /// When and where the pointer moved last.
    moved: (Instant, Point<Pixels>),
    is_over_bar: bool,
    /// The emoji that are there to choose from.
    is_reacting: bool,
    flight: Flight,
    /// The device of whoever somebody wants to see large.
    pinned: Option<Uuid>,
    hides_mirror: bool,
    /// The microphone is only on for as long as somebody holds the space bar.
    holds_space: bool,
    here: FocusHandle,
    _follows: [Subscription; 5],
}

struct Seen {
    caller: Caller,
    mine: Entity<Moving>,
    /// Everybody else who is connected.
    others: Vec<Sitting>,
}

#[derive(Clone)]
struct Sitting {
    seat: u16,
    camera: Entity<Moving>,
    screen: Entity<Moving>,
}

/// Follows what comes from one place.
fn moving(caller: &Caller, place: Place, window: &Window, cx: &mut Context<CallWindow>) -> Entity<Moving> {
    let moving = Moving::new(caller, place, window, cx);
    // When a picture comes or goes, everything finds another place.
    cx.observe(&moving, |_, _, cx| cx.notify()).detach();
    moving
}

impl CallWindow {
    fn new(calls: WeakEntity<Calls>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let seen = calls.upgrade().map(|calls| {
            cx.observe_in(&calls, window, |this, calls, window, cx| this.look(&calls, window, cx)).detach();
            let caller = calls.read(cx).caller.clone();
            let mine = moving(&caller, Place::Mine, window, cx);
            let mut reactions = caller.reactions();
            cx.spawn(async move |this, cx| {
                loop {
                    match reactions.recv().await {
                        Ok(reaction) => {
                            let seen = this.update(cx, |this: &mut Self, cx| {
                                this.fly(reaction.emoji, reaction.device);
                                cx.notify();
                            });
                            if seen.is_err() {
                                return;
                            }
                        }
                        Err(RecvError::Lagged(_)) => {}
                        Err(RecvError::Closed) => return,
                    }
                }
            })
            .detach();
            Seen { caller, mine, others: Vec::new() }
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
        // Whoever goes to another window while they hold the space bar lets go of it there.
        cx.observe_window_activation(window, |this, window, _| {
            if !window.is_window_active() {
                this.let_go_of_space();
            }
        })
        .detach();
        let here = cx.focus_handle();
        window.focus(&here, cx);
        let mut this = Self {
            calls: calls.clone(),
            seen,
            call: None,
            other: Other::default(),
            people: Vec::new(),
            invited: Vec::new(),
            goodbye: None,
            is_small: false,
            before: None,
            moved: (Instant::now(), Point::default()),
            is_over_bar: false,
            is_reacting: false,
            flight: Flight::default(),
            pinned: None,
            hides_mirror: false,
            holds_space: false,
            here,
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
        let ending = calls.ending;
        let active = calls.active().filter(|_| self.goodbye.is_none()).map(|call| {
            let people = call.others.iter().map(|person| (person.clone(), calls.member(call, person.account)));
            let invited = if call.group { calls.invited(call) } else { Vec::new() };
            (call.clone(), calls.other(call), people.collect(), invited)
        });
        if let Some((call, other, people, invited)) = active {
            if other != self.other {
                let person = other.person.filter(|_| other.group.is_none());
                window.set_window_title(other.title());
                set_corner(Sign::Face { name: other.title().to_owned().into(), person }, window, cx);
                self.other = other;
            }
            // Whoever raises a hand is seen for a moment, also by those who look at a shared screen.
            let had = |person: &Person| {
                self.people.iter().any(|(before, _)| before.device == person.device && before.giving.hand)
            };
            let raised = call.others.iter().filter(|person| person.giving.hand && !had(person)).map(|it| it.device);
            let raised: Vec<Uuid> = raised.collect();
            (self.people, self.invited) = (people, invited);
            raised.into_iter().for_each(|device| self.fly(HAND.into(), Some(device)));
            if !call.others.iter().any(|person| Some(person.device) == self.pinned) {
                self.pinned = None;
            }
            self.meet(&call.others, window, cx);
            self.call = Some(call);
            return cx.notify();
        }
        let is_mine = self.call.as_ref().is_some_and(|call| call.is_mine);
        let words = match ending.filter(|_| is_mine) {
            Some(Ending::Missed) => "No answer",
            Some(Ending::Declined) => "Not now",
            Some(Ending::NoWay) => "No connection",
            _ if self.is_lost() => "Connection lost",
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

    fn fly(&mut self, emoji: String, device: Option<Uuid>) {
        let sent = self.people.iter().find(|(person, _)| Some(person.device) == device);
        let name = sent.map_or("You", |(_, other)| other.name.split(' ').next().unwrap_or_default());
        self.flight.add(emoji, name.to_owned().into());
    }

    fn caller(&self) -> Option<&Caller> {
        self.seen.as_ref().filter(|_| self.call.is_some() && self.goodbye.is_none()).map(|seen| &seen.caller)
    }

    fn giving(&self) -> Giving {
        self.call.as_ref().map(|call| call.giving).unwrap_or_default()
    }

    /// Lets others hear somebody for as long as they hold the space bar.
    fn hold_space(&mut self) {
        if let Some(caller) = self.caller().filter(|_| !self.giving().voice) {
            caller.speak(true);
            self.holds_space = true;
        }
    }

    fn let_go_of_space(&mut self) {
        if std::mem::take(&mut self.holds_space)
            && let Some(caller) = self.caller()
        {
            caller.speak(false);
        }
    }

    /// Gets ready for the pictures of whoever came, and forgets those who left.
    fn meet(&mut self, people: &[Person], window: &mut Window, cx: &mut Context<Self>) {
        let Some(seen) = &mut self.seen else { return };
        seen.others.retain(|sitting| people.iter().any(|person| person.seat == Some(sitting.seat)));
        for person in people {
            let Some(seat) = person.seat else { continue };
            if let Some(sitting) = seen.others.iter().find(|sitting| sitting.seat == seat) {
                if !person.giving.camera {
                    sitting.camera.update(cx, Moving::stop_now);
                }
                if !person.giving.screen {
                    sitting.screen.update(cx, Moving::stop_now);
                }
                continue;
            }
            let camera = moving(&seen.caller, Place::Camera(seat), window, cx);
            let screen = moving(&seen.caller, Place::Screen(seat), window, cx);
            seen.others.push(Sitting { seat, camera, screen });
        }
    }

    /// Whether the line is gone, on this side or for the only other one. They may come back in a moment.
    fn is_lost(&self) -> bool {
        self.call.as_ref().is_some_and(|call| {
            call.interrupted || !call.group && !call.others.is_empty() && call.others.iter().all(|other| other.lost)
        })
    }

    /// Whoever shares a screen should know it, also when the buttons are out of the way.
    fn sharing(&self, view: Size<Pixels>, cx: &App) -> Option<AnyElement> {
        let caller = self.seen.as_ref()?.caller.clone();
        self.call.as_ref().filter(|call| call.giving.screen && self.goodbye.is_none())?;
        let style = cx.style();
        let stop = div()
            .id("stop-sharing")
            .role(gpui_kit::Role::Button)
            .aria_label("Stop sharing")
            .flex()
            .items_center()
            .h(px(26.))
            .px(px(14.))
            .rounded_full()
            .cursor_pointer()
            .bg(gpui_kit::white())
            .hover(|this| this.bg(hsla(0., 0., 0.88, 1.)))
            .text_color(hsla(0.62, 0.3, 0.16, 1.))
            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
            .on_click(move |_, _, _| caller.share_screen(None))
            .child("Stop");
        let sign = div()
            .occlude()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(34.))
            .pl(px(12.))
            .pr(px(4.))
            .rounded_full()
            // Always the same deep blue, because the accent can be too light for white words.
            .bg(hsla(0.6, 0.75, 0.36, 1.))
            .text_caption(&style)
            .text_color(gpui_kit::white())
            .child(Icon::Named("screen-share").size(px(15.)).plain().text_color(gpui_kit::white()))
            .when(!self.is_small, |this| this.child("You're screen sharing"))
            .child(stop);
        // Beside the title if there is room for both.
        let top = px(if self.is_small || view.width < px(720.) { 44. } else { 6. });
        let place = div().absolute().left_0().right_0().top(top).flex();
        // In the small window, the face is in the middle.
        let place = if self.is_small { place.px(px(8.)) } else { place.justify_center() };
        Some(place.child(sign).into_any_element())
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

    fn share_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(caller) = self.caller().cloned() else { return };
        if self.giving().screen {
            return caller.share_screen(None);
        }
        open_share(caller, own_offer(window), window, cx);
    }

    /// Everything that people need less often.
    fn show_more(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let is_mirrored = self.seen.as_ref().is_some_and(|seen| seen.mine.read(cx).is_there());
        let mut all = vec![
            (More::Effects, Picked::from("Backgrounds and effects").icon(Icon::Named("effects"))),
            (More::Devices, Picked::from("Audio and video settings").icon(Icon::Named("adjust"))),
        ];
        if is_mirrored {
            let (words, icon) =
                if self.hides_mirror { ("Show self view", "eye") } else { ("Hide self view", "eye-off") };
            all.push((More::Mirror, Picked::from(words).icon(Icon::Named(icon))));
        }
        let (words, icon) = match window.is_fullscreen() {
            true => ("Exit full screen", "fullscreen-exit"),
            false => ("Full screen", "fullscreen"),
        };
        all.push((More::FullScreen, Picked::from(words).icon(Icon::Named(icon))));
        let (all, options): (Vec<More>, Vec<Picked>) = all.into_iter().unzip();
        let this = cx.weak_entity();
        let pick = move |index: usize, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| match all[index] {
                More::Effects => open_effects(window, cx),
                More::Devices => this.choose_devices(at, window, cx),
                More::Mirror => {
                    this.hides_mirror = !this.hides_mirror;
                    cx.notify();
                }
                More::FullScreen => window.toggle_fullscreen(),
            });
        };
        open_menu(at, options, pick, window, cx);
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
                        options.push(if turn == 0 { option.heading(part.name()) } else { option });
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
            Some(call) if call.interrupted => "Reconnecting…".into(),
            Some(_) if self.is_lost() => {
                format!("{} lost connection", self.other.name.split(' ').next().unwrap_or_default()).into()
            }
            Some(call) => match call.stage {
                Stage::Talking { since } if call.group && call.others.is_empty() => {
                    if since.elapsed() < MEETING { "Connecting" } else { "No one else is here" }.into()
                }
                Stage::Calling | Stage::Ringing => "Calling…".into(),
                Stage::Connecting => "Connecting".into(),
                Stage::Talking { since } => time(since.elapsed()).into(),
            },
        }
    }

    fn bar(&self, is_tight: bool, cx: &mut Context<Self>) -> Option<Div> {
        let (seen, call) = (self.seen.as_ref()?, self.call.as_ref()?);
        let width = px(if is_tight { 34. } else { 48. });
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
        let mic = toggle("microphone", giving.voice, ("mic-on", "mic-off"), ("Mute", "Unmute"))
            .tooltip(hint(format!("{} ({})", if giving.voice { "Mute" } else { "Unmute" }, keys("D"))))
            .on_click(move |_, _, _| speaks.speak(!giving.voice));
        let words = ("Turn off camera", "Turn on camera");
        let camera = toggle("camera", giving.camera, ("video-call", "video-off"), words)
            .tooltip(hint(format!("{} ({})", if giving.camera { words.0 } else { words.1 }, keys("E"))))
            .on_click(move |_, _, _| films.film(!giving.camera));
        let share_color = if giving.screen { cx.style().colors.accent } else { glass };
        let share_name = if giving.screen { "Stop sharing" } else { "Share screen" };
        let button = |id, icon, name, color| round(id, Icon::Named(icon), name, color, width).tooltip(hint(name));
        let share = button("screen", "screen-share", share_name, share_color)
            .on_click(cx.listener(|this, _, window, cx| this.share_screen(window, cx)));
        let react_color = if self.is_reacting { hsla(0., 0., 1., 0.34) } else { glass };
        let react = button("react", "react", "Reactions", react_color).on_click(cx.listener(|this, _, _, cx| {
            this.is_reacting = !this.is_reacting;
            cx.notify();
        }));
        let (calls, chat) = (self.calls.clone(), call.chat);
        let chat = button("chat", "comment", "Chat", glass).on_click(move |_, _, cx| {
            if let Ok(open_chat) = calls.read_with(cx, |calls, _| calls.open_chat) {
                open_chat(chat, cx);
            }
        });
        let more = button("more", "more", "More options", glass)
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| this.show_more(event.position(), window, cx)));
        // There is no call to say something in until somebody is there.
        let talks = matches!(call.stage, Stage::Talking { .. });
        let hang_up = button("hang-up", "hang-up", "Leave call", RED).on_click(cx.listener(|this, _, window, _| {
            this.hang_up();
            window.remove_window();
        }));
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(if is_tight { 7. } else { 12. }))
                .p(px(if is_tight { 6. } else { 9. }))
                .rounded_full()
                .bg(hsla(0.62, 0.25, 0.09, 0.72))
                .border_1()
                .border_color(hsla(0., 0., 1., 0.1))
                .child(mic)
                .child(camera)
                .when(!self.is_small, |this| {
                    this.child(share).when(talks, |this| this.child(react)).child(chat).child(more)
                })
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

    /// Everybody in a group who may come, as long as nobody is there.
    fn faces(&self, wide: Pixels) -> Div {
        const MOST: usize = 5;
        let each = wide * if self.invited.len() > 2 { 0.6 } else { 0.8 };
        let faces = self.invited.iter().take(MOST).enumerate().map(|(turn, other)| {
            div()
                .flex_none()
                .when(turn > 0, |this| this.ml(each * -0.22))
                .p(px(3.))
                .rounded_full()
                .bg(hsla(0., 0., 0.09, 1.))
                .child(Avatar::new(other.name.clone()).of(other.person).size(each))
        });
        div().flex().items_center().justify_center().children(faces)
    }

    /// Somebody in a group. The last one is the person themselves, as long as their camera is on.
    fn tile(&self, turn: usize, space: Size<Pixels>, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let seen = self.seen.as_ref()?;
        // A small window or tile is for seeing the face. There is no room for words that do not cover it.
        let has_name = !self.is_small && space.width >= px(110.);
        let Some((person, other)) = self.people.get(turn) else {
            let tools = (!self.is_small && !is_tiny(space)).then(|| mirror_tools(cx));
            let picture = seen.mine.read(cx).view(Fit::Fill, radius(space)).map(IntoElement::into_any_element);
            let me = Other { name: "You".into(), ..Other::default() };
            let giving = self.giving();
            let me =
                Sits { who: &me, is_quiet: !giving.voice, hand: giving.hand, speaks: false, lost: false, has_name };
            return Some(tile(turn, me, picture, space).children(tools).into_any_element());
        };
        let sitting = person.seat.and_then(|seat| seen.others.iter().find(|it| it.seat == seat));
        let picture = sitting.filter(|_| person.giving.camera).and_then(|sitting| {
            let camera = sitting.camera.read(cx);
            camera.expect(Some(space), window);
            camera.view(Fit::Fill, radius(space)).map(IntoElement::into_any_element)
        });
        let is_quiet = !person.giving.voice && person.seat.is_some();
        let hand = person.giving.hand;
        let sits = Sits { who: other, is_quiet, hand, speaks: person.speaks, lost: person.lost, has_name };
        let device = person.device;
        let is_pinned = self.pinned == Some(device);
        // With one other person there is nothing to choose.
        let pin = (self.people.len() > 1 && !self.is_small && !is_tiny(space)).then(|| {
            let words = if is_pinned { "Unpin" } else { "Pin" };
            tool("pin", if is_pinned { "unpin" } else { "pin-it" }, words).on_click(cx.listener(
                move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.pinned = (!is_pinned).then_some(device);
                    cx.notify();
                },
            ))
        });
        Some(tile(turn, sits, picture, space).children(pin.map(|pin| tools_at().child(pin))).into_any_element())
    }

    /// Everybody, side by side or next to what is large, and where that is: a screen that somebody shares, or whoever is
    /// `pinned`.
    fn everybody(
        &self,
        has_screen: bool,
        pinned: Option<usize>,
        view: Size<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (Bounds<Pixels>, Vec<AnyElement>) {
        let is_mirrored = self.seen.as_ref().is_some_and(|seen| seen.mine.read(cx).is_there());
        let is_mirrored = is_mirrored && !self.hides_mirror && !self.people.is_empty();
        let everybody = 0..self.people.len() + usize::from(is_mirrored);
        let turns: Vec<usize> = everybody.filter(|turn| Some(*turn) != pinned).collect();
        let count = turns.len();
        let (edge, gap) = if self.is_small { (px(8.), px(5.)) } else { (px(16.), px(10.)) };
        let top = px(if self.is_small { 38. } else { 50. });
        let below = px(if self.is_small { 62. } else { 98. });
        let (screen, places) = if has_screen || pinned.is_some() {
            beside_screen(count, view, (top, below), (edge, gap))
        } else {
            let space = size(view.width - edge * 2., (view.height - top - below).max(px(1.)));
            let mut places = grid(count, space, gap);
            places.iter_mut().for_each(|place| place.origin += point(edge, top));
            (Bounds { origin: Point::default(), size: view }, places)
        };
        for sitting in self.seen.iter().flat_map(|seen| &seen.others) {
            let turn = self.people.iter().position(|(person, _)| person.seat == Some(sitting.seat));
            let is_seen = |turn: usize| pinned == Some(turn) || turns.iter().take(places.len()).any(|it| *it == turn);
            if !turn.is_some_and(is_seen) {
                sitting.camera.read(cx).expect(None, window);
            }
        }
        let (shown, hidden) = (places.len(), count.saturating_sub(places.len()));
        let large = pinned.and_then(|turn| {
            let space = size(screen.size.width - edge, (view.height - top - below).max(px(1.)));
            let tile = self.tile(turn, space, window, cx)?;
            Some(div().absolute().left(edge).top(top).w(space.width).h(space.height).child(tile).into_any_element())
        });
        let tiles = places.into_iter().enumerate().filter_map(|(turn, place)| {
            let tile = self.tile(turns[turn], place.size, window, cx)?;
            let at = place.origin;
            let tile = div().absolute().left(at.x).top(at.y).w(place.size.width).h(place.size.height).child(tile);
            let is_last = hidden > 0 && turn + 1 == shown;
            let tile = tile.when(is_last, |this| this.child(more(hidden)));
            Some(tile.into_any_element())
        });
        (screen, large.into_iter().chain(tiles).collect())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum More {
    Effects,
    Devices,
    Mirror,
    FullScreen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Microphone,
    Speakers,
    Camera,
}

impl Part {
    fn name(self) -> &'static str {
        match self {
            Self::Microphone => "Microphone",
            Self::Speakers => "Speakers",
            Self::Camera => "Camera",
        }
    }

    fn icon(self) -> Icon {
        Icon::Named(match self {
            Self::Microphone => "mic-on",
            Self::Speakers => "volume",
            Self::Camera => "video-call",
        })
    }
}

/// The window of the call itself, as [`hub_calls::offers`] would name it. Whoever shares that sees it in itself, over
/// and over.
fn own_offer(window: &Window) -> Option<String> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(format!("window:{}", handle.hwnd)),
        _ => None,
    }
}

/// What a button does, for whoever rests on it with the pointer.
fn hint(words: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let words = words.into();
    move |window, cx| Tooltip::new(words.clone()).build(window, cx)
}

/// The corner of a tile where the pointer brings up its buttons.
fn tools_at() -> Div {
    div().absolute().top(px(8.)).right(px(8.)).flex().gap(px(6.)).opacity(0.).group_hover(TILE, |this| this.opacity(1.))
}

fn tool(id: &'static str, icon: &'static str, name: &'static str) -> gpui_kit::Stateful<Div> {
    div()
        .id(id)
        .role(gpui_kit::Role::Button)
        .aria_label(name)
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .size(px(30.))
        .rounded_full()
        .cursor_pointer()
        .bg(hsla(0., 0., 0., 0.55))
        .hover(|this| this.bg(hsla(0., 0., 0., 0.8)))
        .tooltip(hint(name))
        .child(Icon::Named(icon).size(px(16.)).plain().text_color(gpui_kit::white()))
}

/// What people can do with the picture of themselves.
fn mirror_tools(cx: &mut Context<CallWindow>) -> Div {
    let hide = cx.listener(|this, _, _, cx| {
        cx.stop_propagation();
        this.hides_mirror = true;
        cx.notify();
    });
    tools_at()
        .child(tool("own-effects", "effects", "Backgrounds and effects").on_click(|_, window, cx| {
            cx.stop_propagation();
            open_effects(window, cx);
        }))
        .child(tool("hide-mirror", "eye-off", "Hide self view").on_click(hide))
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

pub fn trouble_in_words(trouble: Trouble) -> &'static str {
    match trouble {
        Trouble::NoMicrophone => "No microphone found",
        Trouble::MicrophoneNotAllowed => "Windows is blocking the microphone. Allow access in Windows settings",
        Trouble::NoSpeakers => "No speakers found",
        Trouble::NoCamera => "Can't use the camera. Another app may be using it",
        Trouble::CameraNotAllowed => "Windows is blocking the camera. Allow access in Windows settings",
        Trouble::NoScreen => "This screen can't be shared",
        Trouble::NoEffects => {
            "Can't blur or replace your background on this computer. Turn the effect off to use the camera"
        }
    }
}

/// The group of a tile, for what only shows under the pointer.
const TILE: &str = "tile";

/// How somebody in a call is at the moment.
struct Sits<'a> {
    who: &'a Other,
    is_quiet: bool,
    /// Wants to say something.
    hand: bool,
    speaks: bool,
    lost: bool,
    has_name: bool,
}

fn is_tiny(space: Size<Pixels>) -> bool {
    space.height < px(110.)
}

/// How many more there are than those who can be seen.
fn more(hidden: usize) -> Div {
    div()
        .absolute()
        .top(px(6.))
        .right(px(6.))
        .px(px(7.))
        .rounded_full()
        .bg(hsla(0., 0., 0., 0.6))
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(gpui_kit::white())
        .child(format!("+{hidden}"))
}

/// How round the corners of somebody's place are.
fn radius(space: Size<Pixels>) -> Pixels {
    px(if is_tiny(space) { 9. } else { 14. })
}

/// A picture, or a face in front of its colors, and the name.
fn tile(turn: usize, sits: Sits, picture: Option<AnyElement>, space: Size<Pixels>) -> gpui_kit::Stateful<Div> {
    let Sits { who, is_quiet, hand, speaks, lost, has_name } = sits;
    let (is_tiny, round_by) = (is_tiny(space), radius(space));
    let quiet = Icon::Named("mic-off").size(px(14.)).plain().text_color(gpui_kit::white());
    let name = div()
        .absolute()
        .left(px(if is_tiny { 5. } else { 10. }))
        .bottom(px(if is_tiny { 5. } else { 10. }))
        .max_w(space.width - px(16.))
        .flex()
        .items_center()
        .gap(px(5.))
        .px(px(8.))
        .py(px(2.))
        .rounded_full()
        .bg(hsla(0., 0., 0., 0.5))
        .text_size(px(if is_tiny { 11. } else { 13. }))
        .line_height(px(if is_tiny { 16. } else { 20. }))
        .text_color(gpui_kit::white())
        .when(is_quiet, |this| this.child(quiet))
        .when(has_name, |this| this.child(div().min_w_0().truncate().child(who.name.clone())));
    let inside = match picture {
        Some(picture) => div().absolute().inset_0().child(picture),
        None => {
            let face = (space.height * 0.46).clamp(px(30.), px(220.));
            let face = Avatar::new(who.name.clone()).of(who.person).size(face);
            let middle = div().absolute().inset_0().flex().items_center().justify_center().child(face);
            div()
                .absolute()
                .inset_0()
                .overflow_hidden()
                .rounded(round_by)
                .child(backdrop(&who.name, round_by))
                .child(middle)
        }
    };
    let words = if is_tiny { "Lost" } else { "Connection lost" };
    // The last picture stays below, dark, so that nobody takes it for the person sitting still.
    let gone = div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(round_by)
        .bg(hsla(0., 0., 0.04, 0.72))
        .text_size(px(if is_tiny { 11. } else { 14. }))
        .text_color(gpui_kit::white())
        .child(words);
    let hand = hand.then(|| {
        let edge = px(if is_tiny { 5. } else { 10. });
        div().absolute().top(edge).left(edge).child(hand_sign(is_tiny))
    });
    let ring = if speaks && !lost { GREEN } else { hsla(0., 0., 1., 0.05) };
    div()
        .id(("person", turn))
        .group(TILE)
        .relative()
        .size_full()
        .overflow_hidden()
        .rounded(round_by)
        .child(inside)
        .when(lost, |this| this.child(gone))
        .when(has_name || is_quiet, |this| this.child(name))
        .child(div().absolute().inset_0().rounded(round_by).border_3().border_color(ring))
        .children(hand)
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
fn backdrop(name: &str, radius: Pixels) -> impl IntoElement + use<> {
    let (light, deep) = colors_of(name);
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let top = Hsla { l: 0.24, s: light.s * 0.9, ..light };
            let bottom = Hsla { l: 0.07, s: deep.s * 0.8, ..deep };
            let colors = linear_gradient(170., linear_color_stop(top, 0.), linear_color_stop(bottom, 1.));
            window.paint_quad(fill(bounds, colors).corner_radii(radius));
        },
    )
    .absolute()
    .inset_0()
}

impl Render for CallWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = window.viewport_size();
        let is_group = self.call.as_ref().is_some_and(|call| call.group);
        let (screen, camera, mine) = match self.seen.as_ref().filter(|_| self.goodbye.is_none()) {
            Some(seen) => {
                // The first screen that somebody shares is the one to look at.
                let shares = |sitting: &&Sitting| sitting.screen.read(cx).is_there();
                let first = seen.others.iter().find(shares).map(|sitting| sitting.seat);
                for sitting in &seen.others {
                    let is_seen = first.is_none_or(|first| first == sitting.seat);
                    sitting.screen.read(cx).expect(is_seen.then_some(view), window);
                }
                let sitting = seen.others.iter().find(|sitting| first.is_none_or(|first| first == sitting.seat));
                let screen = sitting.and_then(|it| it.screen.read(cx).view(Fit::Whole, px(0.)));
                let screen = screen.map(IntoElement::into_any_element);
                // In a group and beside a screen, everybody has a place of their own, also the person themselves.
                let sits_there = (is_group || screen.is_some()) && !self.people.is_empty();
                let camera = sitting.filter(|_| !sits_there);
                let camera = camera.and_then(|it| it.camera.read(cx).view(Fit::Face, px(0.)));
                let camera = camera.map(IntoElement::into_any_element);
                let mine = seen.mine.read(cx);
                let is_away = sits_there || self.hides_mirror;
                let mine = if is_away { None } else { mine.view(Fit::Fill, MIRROR_RADIUS) };
                let mine = mine.map(IntoElement::into_any_element);
                (screen, camera, mine)
            }
            None => (None, None, None),
        };
        let has_screen = screen.is_some();
        let has_picture = has_screen || camera.is_some();
        let has_places = (is_group || has_screen) && self.goodbye.is_none() && !(has_screen && self.is_small);
        // A screen that somebody shares comes first.
        let pinned = self.pinned.filter(|_| !has_screen && !self.is_small && self.people.len() > 1);
        let pinned = pinned.and_then(|device| self.people.iter().position(|(person, _)| person.device == device));
        let (place, everybody) = if has_places {
            self.everybody(has_screen, pinned, view, window, cx)
        } else {
            (Bounds { origin: Point::default(), size: view }, Vec::new())
        };
        let main = screen.or(camera).map(|picture| {
            let (at, space) = (place.origin, place.size);
            div().absolute().left(at.x).top(at.y).w(space.width).h(space.height).child(picture)
        });
        // Instead of a face in the middle.
        let has_people = has_picture || !everybody.is_empty();
        let unheard = self.goodbye.is_none() && self.call.as_ref().is_some_and(|call| call.unheard);
        let shows = !has_picture
            || self.is_over_bar
            || self.is_reacting
            || unheard
            || self.moved.0.elapsed() < REST
            || self.is_lost();
        let trouble: Vec<Trouble> =
            self.call.iter().flat_map(|call| call.trouble.clone()).filter(|_| self.goodbye.is_none()).collect();
        let is_small = self.is_small;
        let is_tight = is_small || view.width < px(380.);
        // A picture of one's own is a quarter as wide as the window, within reason.
        let tile_size = |ratio: f32| {
            let wide = (view.width * ratio).clamp(px(92.), px(260.));
            size(wide, wide * (9. / 16.))
        };
        let words = self.words();
        // The last picture stays below, dark, so that nobody takes it for somebody who sits still. In a group, each
        // place says so by itself, unless it is this device that lost the others.
        let gone = (has_people && self.goodbye.is_none() && self.is_lost()).then(|| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .px(px(20.))
                .bg(hsla(0., 0., 0.04, 0.68))
                .text_size(px(if is_small { 13. } else { 18. }))
                .text_color(gpui_kit::white())
                .child(words.clone())
        });

        // Once is enough.
        let beside_name = if gone.is_some() { SharedString::default() } else { words.clone() };
        by_night(cx, |cx| {
            let style = cx.style();
            let c = &style.colors;
            let name = SharedString::from(self.other.title().to_owned());
            let change = if is_small { "Expand" } else { "Mini window" };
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
                .child(div().flex().flex_1().min_w_0().items_baseline().gap(px(9.)).when(has_people, |this| {
                    this.child(div().truncate().text_strong(&style).text_color(c.text).child(name.clone()))
                        .child(div().flex_none().text_caption(&style).text_color(c.text_secondary).child(beside_name))
                }))
                .child(tools);
            let middle = (!has_people).then(|| {
                let wide = (view.width.min(view.height) * 0.34).clamp(px(56.), px(168.));
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .pb(px(if is_small { 34. } else { 60. }))
                    .child(if is_group { self.faces(wide) } else { self.face(wide) })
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
                div().id(id).group(TILE).absolute().w(space.width).h(space.height).child(picture).child(
                    div().absolute().inset_0().rounded(MIRROR_RADIUS).border_1().border_color(hsla(0., 0., 1., 0.28)),
                )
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
            let unheard = unheard.then(|| {
                let unmute = cx.listener(|this, _, _, _| {
                    if let Some(caller) = this.caller() {
                        caller.speak(true);
                    }
                });
                let words = div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h(px(40.))
                    .pl(px(14.))
                    .pr(px(5.))
                    .rounded_full()
                    .occlude()
                    .bg(c.flyout)
                    .text_body(&style)
                    .text_color(c.text)
                    .child(Icon::Named("mic-off").size(px(16.)))
                    .child("You're muted")
                    .child(Button::new("unmute", "Unmute").small().primary().on_click(unmute));
                div().pb(px(10.)).flex().justify_center().child(words).into_any_element()
            });
            let reactions = self.caller().filter(|_| self.is_reacting && !is_small).map(|caller| {
                let hand = is_group.then(|| self.giving().hand);
                let row = div()
                    .occlude()
                    .p(px(6.))
                    .rounded_full()
                    .bg(hsla(0.62, 0.25, 0.09, 0.82))
                    .border_1()
                    .border_color(hsla(0., 0., 1., 0.1))
                    .child(choice(caller, hand, cx));
                div().pb(px(10.)).flex().justify_center().child(row).into_any_element()
            });
            let bottom = div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(px(if is_small { 10. } else { 22. }))
                .flex()
                .flex_col()
                .child(smooth("troubles").children(troubles.filter(|_| !is_small)))
                .child(smooth("unheard").children(unheard))
                .child(smooth("reactions").children(reactions))
                .children(self.bar(is_tight, cx).filter(|_| self.goodbye.is_none()).map(|bar| {
                    let over = cx.listener(|this, over: &bool, _, cx| {
                        this.is_over_bar = *over;
                        cx.notify();
                    });
                    div().flex().justify_center().child(div().id("bar").occlude().on_hover(over).child(bar))
                }));
            // Out of the way of the buttons while they are there.
            let mirror = tile_size(if is_small { 0.28 } else { 0.22 });
            let bar = px(if is_tight { 230. } else { 330. });
            let is_beside = !is_small && view.width >= bar + (mirror.width + px(28.)) * 2.;
            let above = px(match (shows, is_beside) {
                (false, _) => 14.,
                (true, true) => 24.,
                (true, false) if is_small => 62.,
                (true, false) => 96.,
            });
            let content = div()
                .id("call")
                .key_context(KEYS)
                .track_focus(&self.here)
                .on_action(cx.listener(|this, _: &TurnMicrophone, _, _| {
                    if let Some(caller) = this.caller() {
                        caller.speak(!this.giving().voice);
                    }
                }))
                .on_action(cx.listener(|this, _: &TurnCamera, _, _| {
                    if let Some(caller) = this.caller() {
                        caller.film(!this.giving().camera);
                    }
                }))
                .on_action(cx.listener(|this, _: &RaiseHand, _, _| {
                    let is_group = this.call.as_ref().is_some_and(|call| call.group);
                    if let Some(caller) = this.caller().filter(|_| is_group) {
                        caller.raise_hand(!this.giving().hand);
                    }
                }))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, _| match event.keystroke.key.as_str() {
                    "space" if !event.is_held && !event.keystroke.modifiers.modified() => this.hold_space(),
                    "escape" if window.is_fullscreen() => window.toggle_fullscreen(),
                    _ => {}
                }))
                .on_key_up(cx.listener(|this, event: &KeyUpEvent, _, _| {
                    if event.keystroke.key == "space" {
                        this.let_go_of_space();
                    }
                }))
                .relative()
                .size_full()
                .overflow_hidden()
                .bg(BEHIND)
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
                .when(!has_people, |this| this.child(backdrop(self.other.title(), px(0.))))
                .children(main)
                .children(everybody)
                .children(middle)
                .children(gone)
                .child(self.flight.view(view, is_small))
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
                )
                // In front of the shade, or the person themselves would get dark with it.
                .children(mine.map(|picture| {
                    let tools = (!is_small).then(|| mirror_tools(cx));
                    framed("mine", picture, mirror)
                        .children(tools)
                        .right(px(if is_small { 10. } else { 16. }))
                        .bottom(above)
                }))
                .children(self.sharing(view, cx));
            plain_frame(content, window, cx)
        })
    }
}
