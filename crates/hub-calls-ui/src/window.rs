//! The window of a call. Whoever is at the other end fills it, and everything else gets out of the way after a moment.

use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnimationExt, AnyElement, App, Bounds, ClickEvent, Context, Div, ElementId, Entity, FontWeight, Hsla,
    MouseMoveEvent, Pixels, Point, SharedString, Size, SpringAnimation, TimedTransformation, Transformation,
    WeakEntity, Window, WindowBounds, canvas, div, fill, hsla, linear_color_stop, linear_gradient, point, px, size,
    svg,
};
use hub_app::{For, app_id, awaited, go_to, on_awaited, plain_frame};
use hub_call_in::Waiting;
use hub_calls::{CallView, Caller, Devices, Ending, Person, Place, Stage, Trouble};
use hub_ui::{
    ActiveStyle, Avatar, Button, CAN_STAY_ON_TOP, Faces, Follows, GROUP, Icon, Link, Picked, Sign, Style, StyledText,
    TitleBar, app_window_options, by_night, colors_of, high, keep_on_top, motion::GLIDE, open_menu, pt, set_corner,
    set_title, smooth,
};

use crate::{
    Calls, Other,
    devices::{Connected, Part, system_settings, trouble_in_words},
    effects::open_effects,
    grid::{beside_screen, grid},
    guests::{copy_link, has_link, turn_off_link, who_wants_to_join},
    picture::{Fit, Moving},
    ringing::{GREEN, RED, round},
    settings::CALL_SETTINGS,
    share::{SOUND, open_share},
    time,
};

/// How long the pointer rests before the buttons go away in front of a picture.
const REST: Duration = Duration::from_millis(2600);
/// Whoever comes into a call hears a moment later who else is there.
const MEETING: Duration = Duration::from_millis(1500);
/// How long it says that a call is over.
const GOODBYE: Duration = Duration::from_millis(1500);
/// How long it says that something was done.
const SAYS: Duration = Duration::from_secs(5);
/// So many guests are asked about one by one.
const ONE_BY_ONE: usize = 3;
/// The window when it is small and stays on top of everything else.
const SMALL: Size<Pixels> = size(px(340.), px(230.));
const LEAST: Size<Pixels> = size(px(280.), px(200.));

/// How round the corners of one's own picture are.
const MIRROR_RADIUS: Pixels = px(12.);

/// What is behind everything.
const BEHIND: Hsla = Hsla { h: 0., s: 0., l: 0.04, a: 1. };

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
    /// Guests who want to join.
    waiting: Vec<Waiting>,
    /// What became of the last thing somebody did, such as copying the link, and when that was.
    said: Option<(SharedString, Instant)>,
    is_copying: bool,
    /// What it says once the call is over.
    goodbye: Option<&'static str>,
    is_small: bool,
    /// How large the window was before it became small.
    before: Option<Size<Pixels>>,
    /// When and where the pointer moved last.
    moved: (Instant, Point<Pixels>),
    is_over_bar: bool,
    _follows: Follows,
}

/// How large the row of buttons is. In a narrow window it is smaller, so that it never touches the edges.
#[derive(Clone, Copy)]
struct Row {
    button: Pixels,
    gap: Pixels,
    edge: Pixels,
    size: Size<Pixels>,
}

impl Row {
    fn new(is_small: bool, room: Pixels) -> Self {
        let (buttons, button, gap, edge) = if is_small { (3., 34., 7., 6.) } else { (7., 48., 12., 9.) };
        const LINE: f32 = 1.;
        let wide = button * buttons + gap * (buttons - 1.) + (edge + LINE) * 2.;
        let part = ((room - px(24.)) / px(wide)).min(1.);
        let of = |length: f32| px(length * part);
        Self { button: of(button), gap: of(gap), edge: of(edge), size: size(of(wide), of(button + (edge + LINE) * 2.)) }
    }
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
        on_awaited(cx);
        let seen = calls.upgrade().map(|calls| {
            cx.observe_in(&calls, window, |this, calls, window, cx| this.look(&calls, window, cx)).detach();
            let caller = calls.read(cx).caller.clone();
            let mine = moving(&caller, Place::Mine, window, cx);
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
        cx.observe_window_activation(window, |this, _, cx| {
            // Who wants to join is said in the corner of the screen while nobody looks at this window.
            let _ = this.calls.update(cx, |_, cx| cx.notify());
        })
        .detach();
        let mut this = Self {
            calls: calls.clone(),
            seen,
            call: None,
            other: Other::default(),
            people: Vec::new(),
            invited: Vec::new(),
            waiting: Vec::new(),
            said: None,
            is_copying: false,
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
        let ending = calls.ending;
        let active = calls.active().filter(|_| self.goodbye.is_none()).map(|call| {
            let people = call.others.iter().map(|person| (person.clone(), calls.member(call, person)));
            let invited = if call.group { calls.invited(call) } else { Vec::new() };
            (call.clone(), calls.other(call), people.collect(), invited, calls.waiting(call.chat))
        });
        if let Some((call, other, people, invited, waiting)) = active {
            if other != self.other {
                set_title(other.title(), window);
                set_corner(Sign::Face { name: other.title().to_owned().into(), person: other.face() }, window, cx);
                self.other = other;
            }
            (self.people, self.invited, self.waiting) = (people, invited, waiting);
            self.meet(&call.others, window, cx);
            self.call = Some(call);
            return cx.notify();
        }
        self.waiting.clear();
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

    /// Whoever shares something should know it, also when the buttons are out of the way.
    fn sharing(&self, view: Size<Pixels>, cx: &App) -> Option<AnyElement> {
        let caller = self.seen.as_ref()?.caller.clone();
        let shared = self.call.as_ref().filter(|_| self.goodbye.is_none())?.sharing.as_ref()?;
        let words = if shared.is_window { "You're sharing a window" } else { "You're sharing your screen" };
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
            .bg(gpui_kit::white())
            .hover(|this| this.bg(hsla(0., 0., 0.88, 1.)))
            .text_color(hsla(0.62, 0.3, 0.16, 1.))
            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
            .on_click(move |_, _, _| caller.share(None))
            .child("Stop");
        let sign = div()
            .occlude()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(high(34.))
            .pl(px(12.))
            .pr(px(4.))
            .rounded_full()
            // Always the same deep blue, because the accent can be too light for white words.
            .bg(hsla(0.6, 0.75, 0.36, 1.))
            .text_caption(&style)
            .text_color(gpui_kit::white())
            .child(Icon::Named("screen-share").size(px(15.)).plain().text_color(gpui_kit::white()))
            .when(!self.is_small, |this| this.child(words))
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

    /// Asks which screen or window others should see, or stops sharing.
    fn share(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(calls), Some(call)) = (self.calls.upgrade(), &self.call) else { return };
        if call.giving.screen {
            return calls.read(cx).caller.share(None);
        }
        open_share(calls, window, cx);
    }

    /// Lets somebody choose the microphone, the speakers and the camera.
    fn choose_devices(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let connected = cx.background_executor().spawn(async { Connected::now() });
        let calls = self.calls.clone();
        cx.spawn_in(window, async move |_, cx| {
            let connected = connected.await;
            let _ = cx.update(|window, cx| {
                let Ok(used) = calls.read_with(cx, |calls, _| calls.devices.clone()) else { return };
                let mut options = Vec::new();
                let mut choices = Vec::new();
                for part in Part::ALL {
                    let offer = connected.offer(part, &used);
                    for (turn, (option, id)) in offer.options.into_iter().zip(offer.ids).enumerate() {
                        let option = option.icon(part.icon()).chosen(offer.chosen == Some(turn));
                        options.push(if turn == 0 { option.heading(part.name()) } else { option });
                        choices.push((part, id));
                    }
                }
                let sound = Picked::from(SOUND).icon(Icon::Named("screen-share"));
                options.push(sound.chosen(!used.mute_screen).heading("Screen sharing"));
                options.push(Picked::from("Call settings").icon(Icon::Settings).divided());
                let pick = move |index: usize, _: &mut Window, cx: &mut App| {
                    if index > choices.len() {
                        return go_to(CALL_SETTINGS.id, cx);
                    }
                    let change = |devices: &mut Devices| match choices.get(index).cloned() {
                        Some((part, id)) => part.choose(id, devices),
                        None => devices.mute_screen = !devices.mute_screen,
                    };
                    let _ = calls.update(cx, |calls, cx| calls.use_devices(change, cx));
                };
                open_menu(at, options, pick, window, cx);
            });
        })
        .detach();
    }

    fn say(&mut self, words: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.said = Some((words.into(), Instant::now()));
        cx.notify();
    }

    /// Copies the link with which people without an account join.
    fn copy_link(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = self.call.as_ref().map(|call| call.chat).filter(|_| !self.is_copying) else { return };
        self.is_copying = true;
        let copied = copy_link(chat, false, cx);
        cx.spawn(async move |this, cx| {
            let copied = copied.await;
            this.update(cx, |this, cx| {
                this.is_copying = false;
                this.say(copied.map_or_else(|error| error, |()| "Meeting link copied".into()), cx);
            })
        })
        .detach();
        cx.notify();
    }

    /// Everything about people who are not in the chat.
    fn invite(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.call.as_ref().map(|call| call.chat) else { return };
        let has_link =
            self.calls.read_with(cx, |calls, _| calls.chat(chat).is_some_and(|chat| has_link(&chat))).unwrap_or(false);
        let guests = self.people.iter().filter_map(|(person, _)| Some((person.account, person.guest.clone()?)));
        let guests: Vec<_> = guests.collect();
        if !has_link && guests.is_empty() {
            return self.copy_link(cx);
        }
        let mut options = vec![Picked::from("Copy meeting link").icon(Icon::Link)];
        if has_link {
            options.push(Picked::from("Turn off meeting link").icon(Icon::Close));
        }
        let before = options.len();
        for (turn, (_, name)) in guests.iter().enumerate() {
            let option = Picked::from(format!("Remove {name}")).icon(Icon::Named("sign-out"));
            options.push(if turn == 0 { option.heading("Guests") } else { option });
        }
        let this = cx.weak_entity();
        let pick = move |index: usize, _: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| match index.checked_sub(before) {
                Some(guest) => {
                    if let (Some(seen), Some((guest, _))) = (&this.seen, guests.get(guest)) {
                        seen.caller.remove(*guest);
                    }
                }
                None if index == 0 => this.copy_link(cx),
                None => {
                    let done = turn_off_link(chat, cx);
                    cx.spawn(async move |this, cx| {
                        let done = done.await;
                        let words = done.map_or_else(|error| error, |()| "Meeting link turned off".into());
                        this.update(cx, |this, cx| this.say(words, cx))
                    })
                    .detach();
                }
            });
        };
        open_menu(at, options, pick, window, cx);
    }

    /// Asks about those who want to join: one by one, or about all of them together if there are many.
    fn asks(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let groups: Vec<&[Waiting]> = match self.waiting.len() {
            0 => Vec::new(),
            1..=ONE_BY_ONE if !self.is_small => self.waiting.chunks(1).collect(),
            _ => vec![&self.waiting],
        };
        let style = cx.style();
        let c = &style.colors;
        let is_small = self.is_small;
        let ask = |group: &[Waiting]| {
            let id = group[0].guest;
            let decide = |is_in: bool| {
                let guests: Vec<_> = group.iter().map(|it| it.guest).collect();
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let _ = this.calls.update(cx, |calls, _| calls.decide(&guests, is_in));
                    this.waiting.retain(|it| !guests.contains(&it.guest));
                    cx.notify();
                })
            };
            let admit = if group.len() > 1 { "Admit all" } else { "Admit" };
            let deny = if group.len() > 1 { "Deny all" } else { "Deny" };
            let buttons = div()
                .flex()
                .flex_none()
                .gap(px(6.))
                .child(Button::new((ElementId::Uuid(id), "deny"), deny).small().on_click(decide(false)))
                .child(Button::new((ElementId::Uuid(id), "admit"), admit).small().primary().on_click(decide(true)));
            let card = div()
                .occlude()
                .flex()
                .items_center()
                .gap(px(10.))
                .min_w_0()
                .pl(px(10.))
                .pr(px(8.))
                .py(px(7.))
                .rounded(px(14.))
                .bg(c.flyout)
                .border_1()
                .border_color(hsla(0., 0., 1., 0.1))
                .when(!is_small, |this| this.child(Avatar::new(group[0].name.clone()).size(px(30.))))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .pr(px(10.))
                        .text_body(&style)
                        .text_color(c.text)
                        .child(who_wants_to_join(group)),
                )
                .child(buttons);
            div()
                .flex()
                .justify_center()
                .px(px(if is_small { 8. } else { 16. }))
                .pb(px(if is_small { 6. } else { 10. }))
                .child(card)
                .into_any_element()
        };
        groups.into_iter().map(ask).collect()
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

    fn bar(&self, row: Row, cx: &mut Context<Self>) -> Option<Div> {
        let (seen, call) = (self.seen.as_ref()?, self.call.as_ref()?);
        let width = row.button;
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
        let share_name = if giving.screen { "Stop sharing" } else { "Share screen" };
        let share = round("screen", Icon::Named("screen-share"), share_name, share_color, width)
            .on_click(cx.listener(|this, _, window, cx| this.share(window, cx)));
        let devices = round("devices", Icon::Named("adjust"), "Audio and video settings", glass, width).on_click(
            cx.listener(|this, event: &ClickEvent, window, cx| this.choose_devices(event.position(), window, cx)),
        );
        let effects = round("effects", Icon::Named("effects"), "Backgrounds and effects", glass, width)
            .on_click(|_, window, cx| open_effects(window, cx));
        let invite = round("invite", Icon::PersonAdd, "Invite with a link", glass, width)
            .when(self.is_copying, |this| this.opacity(0.6))
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| this.invite(event.position(), window, cx)));
        let hang_up = round("hang-up", Icon::Named("hang-up"), "Leave call", RED, width).on_click(cx.listener(
            |this, _, window, _| {
                this.hang_up();
                window.remove_window();
            },
        ));
        Some(
            div()
                .flex()
                .items_center()
                .gap(row.gap)
                .p(row.edge)
                .rounded_full()
                .bg(hsla(0.62, 0.25, 0.09, 0.72))
                .border_1()
                .border_color(hsla(0., 0., 1., 0.1))
                .child(mic)
                .child(camera)
                .when(!self.is_small, |this| this.child(effects).child(share).child(invite).child(devices))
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
            .when(calling, |this| this.child(waves(wide, gpui_kit::white(), Duration::from_millis(3200))))
            .child(div().relative().child(Avatar::new(self.other.name.clone()).of(self.other.person).size(wide)))
    }

    /// The photo of a group or everybody who may come, as long as nobody is there.
    fn faces(&self, wide: Pixels, cx: &App) -> Div {
        const MOST: usize = 5;
        let group = Avatar::new(self.other.title().to_owned());
        if let Some(chat) = self.other.face().filter(|chat| Faces::knows(*chat, cx)) {
            return div().child(group.of(chat).size(wide).round(GROUP));
        }
        if self.invited.is_empty() {
            return div().child(group.size(wide * 0.8));
        }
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
            let picture = seen.mine.read(cx).view(Fit::Fill, radius(space)).map(IntoElement::into_any_element);
            let me = Other { name: "You".into(), ..Other::default() };
            let is_quiet = self.call.as_ref().is_some_and(|call| !call.giving.voice);
            let me = Sits { who: &me, is_quiet, speaks: false, lost: false, has_name };
            return Some(tile(turn, me, picture, space, &cx.style()).into_any_element());
        };
        let sitting = person.seat.and_then(|seat| seen.others.iter().find(|it| it.seat == seat));
        let picture = sitting.filter(|_| person.giving.camera).and_then(|sitting| {
            let camera = sitting.camera.read(cx);
            camera.expect(Some(space), window);
            camera.view(Fit::Fill, radius(space)).map(IntoElement::into_any_element)
        });
        let is_quiet = !person.giving.voice && person.seat.is_some();
        let sits = Sits { who: other, is_quiet, speaks: person.speaks, lost: person.lost, has_name };
        Some(tile(turn, sits, picture, space, &cx.style()).into_any_element())
    }

    /// Everybody, side by side or next to a screen that somebody shares, and where that screen is.
    fn everybody(
        &self,
        has_screen: bool,
        view: Size<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (Bounds<Pixels>, Vec<AnyElement>) {
        let is_mirrored = self.seen.as_ref().is_some_and(|seen| seen.mine.read(cx).is_there());
        let count = self.people.len() + usize::from(is_mirrored && !self.people.is_empty());
        let (edge, gap) = if self.is_small { (px(8.), px(5.)) } else { (px(16.), px(10.)) };
        let top = px(if self.is_small { 38. } else { 50. });
        let below = px(if self.is_small { 62. } else { 98. });
        let (screen, places) = if has_screen {
            beside_screen(count, view, (top, below), (edge, gap))
        } else {
            let space = size(view.width - edge * 2., (view.height - top - below).max(px(1.)));
            let mut places = grid(count, space, gap);
            places.iter_mut().for_each(|place| place.origin += point(edge, top));
            (Bounds { origin: Point::default(), size: view }, places)
        };
        for sitting in self.seen.iter().flat_map(|seen| &seen.others) {
            let turn = self.people.iter().position(|(person, _)| person.seat == Some(sitting.seat));
            if turn.is_none_or(|turn| turn >= places.len()) {
                sitting.camera.read(cx).expect(None, window);
            }
        }
        let (shown, hidden) = (places.len(), count.saturating_sub(places.len()));
        let tiles = places.into_iter().enumerate().filter_map(|(turn, place)| {
            let tile = self.tile(turn, place.size, window, cx)?;
            let at = place.origin;
            let tile = div().absolute().left(at.x).top(at.y).w(place.size.width).h(place.size.height).child(tile);
            let is_last = hidden > 0 && turn + 1 == shown;
            let tile = tile.when(is_last, |this| this.child(more(hidden, &cx.style())));
            Some(tile.into_any_element())
        });
        (screen, tiles.collect())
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
        .bg(color)
        .hover(|this| this.bg(gpui_kit::white()))
        .child(inside)
}

/// How somebody in a call is at the moment.
struct Sits<'a> {
    who: &'a Other,
    is_quiet: bool,
    speaks: bool,
    lost: bool,
    has_name: bool,
}

fn is_tiny(space: Size<Pixels>) -> bool {
    space.height < px(110.)
}

/// How many more there are than those who can be seen.
fn more(hidden: usize, style: &Style) -> Div {
    div()
        .absolute()
        .top(px(6.))
        .right(px(6.))
        .px(px(7.))
        .rounded_full()
        .bg(hsla(0., 0., 0., 0.6))
        .text_fine(style)
        .text_color(gpui_kit::white())
        .child(format!("+{hidden}"))
}

/// How round the corners of somebody's place are.
fn radius(space: Size<Pixels>) -> Pixels {
    px(if is_tiny(space) { 9. } else { 14. })
}

/// A picture, or a face in front of its colors, and the name.
fn tile(
    turn: usize,
    sits: Sits,
    picture: Option<AnyElement>,
    space: Size<Pixels>,
    style: &Style,
) -> impl IntoElement + use<> {
    let Sits { who, is_quiet, speaks, lost, has_name } = sits;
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
        .letters(if is_tiny { style.metrics.fine } else { style.metrics.caption })
        .text_color(gpui_kit::white())
        .when(is_quiet, |this| this.child(quiet))
        .when(has_name, |this| this.child(div().min_w_0().truncate().child(who.label())));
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
        .letters(if is_tiny { style.metrics.fine } else { style.metrics.body })
        .text_color(gpui_kit::white())
        .child(words);
    let ring = if speaks && !lost { GREEN } else { hsla(0., 0., 1., 0.05) };
    div()
        .id(("person", turn))
        .relative()
        .size_full()
        .overflow_hidden()
        .rounded(round_by)
        .child(inside)
        .when(lost, |this| this.child(gone))
        .when(has_name || is_quiet, |this| this.child(name))
        .child(div().absolute().inset_0().rounded(round_by).border_3().border_color(ring))
}

/// Rings that go out from a face. The graphics card moves them, so nothing around them is drawn again.
pub fn waves(wide: Pixels, color: Hsla, each: Duration) -> impl IntoElement {
    const RING: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><circle cx="12" cy="12" r="12"/></svg>"##;
    /// How large one is in the end, next to the face.
    const GROWN: f32 = 1.62;
    let largest = wide * GROWN;
    // `turn` is how far it is on its way.
    let pose = |turn: f32| {
        let grown = (1. + (GROWN - 1.) * turn) / GROWN;
        Transformation::scale(size(grown, grown)).with_alpha(0.26 * (1. - turn).powi(2))
    };
    // The second one goes on where the first one starts anew, so that they look like many.
    let rings = [(0., 0.5), (0.5, 1.)].map(|(from, to)| {
        let goes = TimedTransformation::new(each / 2).from(pose(from)).to(pose(to));
        svg()
            .data(RING)
            .absolute()
            .left((wide - largest) / 2.)
            .top((wide - largest) / 2.)
            .size(largest)
            .text_color(color)
            .with_timed_transformation(goes)
    });
    div().absolute().inset_0().children(rings)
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
                let mine = if sits_there { None } else { mine.view(Fit::Fill, MIRROR_RADIUS) };
                let mine = mine.map(IntoElement::into_any_element);
                (screen, camera, mine)
            }
            None => (None, None, None),
        };
        let has_screen = screen.is_some();
        let has_picture = has_screen || camera.is_some();
        let has_places = (is_group || has_screen) && self.goodbye.is_none() && !(has_screen && self.is_small);
        let (place, everybody) = if has_places {
            self.everybody(has_screen, view, window, cx)
        } else {
            (Bounds { origin: Point::default(), size: view }, Vec::new())
        };
        let main = screen.or(camera).map(|picture| {
            let (at, space) = (place.origin, place.size);
            div().absolute().left(at.x).top(at.y).w(space.width).h(space.height).child(picture)
        });
        // Instead of a face in the middle.
        let has_people = has_picture || !everybody.is_empty();
        let said = self.said.as_ref().filter(|(_, since)| since.elapsed() < SAYS && self.goodbye.is_none());
        let said = said.map(|(words, _)| words.clone());
        let is_asked = !self.waiting.is_empty() || said.is_some();
        let shows = !has_picture || self.is_over_bar || self.moved.0.elapsed() < REST || self.is_lost() || is_asked;
        let trouble: Vec<Trouble> =
            self.call.iter().flat_map(|call| call.trouble.clone()).filter(|_| self.goodbye.is_none()).collect();
        let is_small = self.is_small;
        let style = cx.style();
        let row = Row::new(is_small, view.width);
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
                .letters(if is_small { style.metrics.caption } else { style.metrics.subtitle })
                .text_color(gpui_kit::white())
                .child(words.clone())
        });

        // Once is enough.
        let beside_name = if gone.is_some() { SharedString::default() } else { words.clone() };
        by_night(cx, |cx| {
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
            let is_alone = self.goodbye.is_none()
                && self.call.as_ref().is_some_and(|call| {
                    call.group && call.others.is_empty() && matches!(call.stage, Stage::Talking { .. })
                });
            // In a low window it would cover the name. The link is behind a button of the row as well.
            let has_room = !is_small && view.height >= px(360.);
            let copy_link = (is_alone && has_room).then(|| {
                let copy = Button::new("copy-link", "Copy meeting link").icon(Icon::Link).busy(self.is_copying);
                div().occlude().mt(px(18.)).child(copy.on_click(cx.listener(|this, _, _, cx| this.copy_link(cx))))
            });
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
                    .child(if is_group { self.faces(wide, cx) } else { self.face(wide) })
                    .child(
                        div()
                            .mt(px(if is_small { 8. } else { 26. }))
                            .max_w_full()
                            .px(px(20.))
                            .truncate()
                            .map(|this| match is_small {
                                true => this.letters(style.metrics.body),
                                false => this.text_as_large_as(pt(26.)),
                            })
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.text)
                            .child(name),
                    )
                    .child(div().text_body(&style).text_color(c.text_secondary).child(words))
                    .children(copy_link)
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
                div().id(id).absolute().w(space.width).h(space.height).child(picture).child(
                    div().absolute().inset_0().rounded(MIRROR_RADIUS).border_1().border_color(hsla(0., 0., 1., 0.28)),
                )
            };
            let trouble = trouble.into_iter().map(|trouble| {
                let link = system_settings(trouble).map(|url| {
                    Link::new(("allow", trouble as usize), "Open Windows settings", move |_, _, cx| cx.open_url(url))
                });
                (SharedString::from(trouble_in_words(trouble)), link)
            });
            let coming = awaited(For::Calls, cx).map(|awaited| awaited.words);
            let notes =
                trouble.chain(said.into_iter().chain(coming).map(|words| (words, None))).map(|(words, link)| {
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
                                .flex()
                                .items_center()
                                .gap(px(12.))
                                .child(words)
                                .children(link),
                        )
                        .into_any_element()
                });
            let below = px(if is_small { 10. } else { 22. });
            let bottom = div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(below)
                .flex()
                .flex_col()
                .child(smooth("notes").children(notes.filter(|_| !is_small)))
                .child(smooth("asks").children(self.asks(cx)))
                .children(self.bar(row, cx).filter(|_| self.goodbye.is_none()).map(|bar| {
                    let over = cx.listener(|this, over: &bool, _, cx| {
                        this.is_over_bar = *over;
                        cx.notify();
                    });
                    div().flex().justify_center().child(div().id("bar").occlude().on_hover(over).child(bar))
                }));
            // Out of the way of the buttons while they are there.
            let mirror = tile_size(if is_small { 0.28 } else { 0.22 });
            let is_beside = !is_small && view.width >= row.size.width + (mirror.width + px(28.)) * 2.;
            let above = match (shows, is_beside) {
                (false, _) => px(14.),
                (true, true) => px(24.),
                (true, false) => below + row.size.height + px(6.),
            };
            let content = div()
                .id("call")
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
                    framed("mine", picture, mirror).right(px(if is_small { 10. } else { 16. })).bottom(above)
                }))
                .children(self.sharing(view, cx));
            plain_frame(content, window, cx)
        })
    }
}
